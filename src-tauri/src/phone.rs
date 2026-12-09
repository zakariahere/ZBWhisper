//! Dictation for the phone app, served over Tailscale.
//!
//! The phone records, sends the audio here as a WAV, and gets the text back. The same
//! model, dictionary and settings as a dictation on this PC do the work, and the result
//! lands in the history marked `phone`.
//!
//! Two checks guard every request: the caller must be on the Tailscale network (or this
//! PC itself), and it must send the key shown in Settings.

use std::io::{Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tiny_http::{Header, Method, Request, Response};

use crate::audio::{Resampler, TARGET_RATE};
use crate::dictation;
use crate::state::AppState;

/// About 13 minutes of 16 kHz mono 16-bit audio. A dictation is far shorter.
const MAX_BODY: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    /// `missing`, `loading`, `ready` or `error`, as for the desktop.
    pub state: String,
    pub model_id: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// Empty when the recording held no speech.
    pub text: String,
    pub audio_ms: u64,
    pub transcribe_ms: u64,
    pub model_id: String,
}

pub enum Failure {
    /// The model is not loaded (yet). The phone can retry.
    NotReady(String),
    Failed(String),
}

/// What the server asks of the rest of the app. A trait so the tests can serve a fake.
pub trait Backend: Send + Sync + 'static {
    fn health(&self) -> Health;
    fn transcribe(&self, samples: Vec<f32>) -> Result<Reply, Failure>;
}

/// A running server. Dropping it stops it.
pub struct Server {
    http: Arc<tiny_http::Server>,
    thread: Option<JoinHandle<()>>,
    pub port: u16,
    pub key: String,
}

impl Server {
    pub fn start(bind: SocketAddr, key: String, backend: impl Backend) -> Result<Self> {
        let http = tiny_http::Server::http(bind).map_err(|e| anyhow!("cannot listen on {bind}: {e}"))?;
        let port = http.server_addr().to_ip().map_or(bind.port(), |a| a.port());
        let http = Arc::new(http);
        let (server, served_key) = (http.clone(), key.clone());
        // One request at a time: the model can only run one transcription anyway.
        let thread = thread::Builder::new()
            .name("zb-phone".into())
            .spawn(move || {
                for request in server.incoming_requests() {
                    handle(request, &served_key, &backend);
                }
            })
            .context("phone server thread")?;
        log::info!("phone server listening on {bind}");
        Ok(Self { http, thread: Some(thread), port, key })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.http.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn handle(mut request: Request, key: &str, backend: &dyn Backend) {
    let peer = request.remote_addr().map(|a| a.ip());
    let response = if !peer.is_some_and(allowed_peer) {
        error(403, "only devices on your Tailscale network can use this")
    } else if !authorized(&request, key) {
        error(401, "wrong or missing key")
    } else {
        let path = request.url().split('?').next().unwrap_or_default().to_string();
        match (request.method(), path.as_str()) {
            (Method::Get, "/health") => json(200, &backend.health()),
            (Method::Post, "/transcribe") => transcribe(&mut request, backend),
            _ => error(404, "no such endpoint"),
        }
    };
    if let Err(e) = request.respond(response) {
        log::warn!("phone reply not sent: {e}");
    }
}

fn transcribe(request: &mut Request, backend: &dyn Backend) -> Response<Cursor<Vec<u8>>> {
    if request.body_length().is_some_and(|n| n > MAX_BODY) {
        return error(413, "recording too long");
    }
    let mut body = Vec::new();
    if let Err(e) = request.as_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut body) {
        return error(400, &format!("could not read the recording: {e}"));
    }
    if body.len() > MAX_BODY {
        return error(413, "recording too long");
    }
    let samples = match decode_wav(&body) {
        Ok(samples) => samples,
        Err(e) => return error(400, &format!("{e:#}")),
    };
    match backend.transcribe(samples) {
        Ok(reply) => json(200, &reply),
        Err(Failure::NotReady(why)) => error(503, &why),
        Err(Failure::Failed(why)) => error(500, &why),
    }
}

/// Loopback, or a Tailscale address: 100.64.0.0/10 or fd7a:115c:a1e0::/48.
pub fn allowed_peer(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || is_tailscale_v4(v4),
        IpAddr::V6(v6) => v6.is_loopback() || v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

fn is_tailscale_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (b & 0xc0) == 64
}

/// `Authorization: Bearer <key>`, compared in constant time.
fn authorized(request: &Request, key: &str) -> bool {
    let sent = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))
        .and_then(|h| h.value.as_str().strip_prefix("Bearer "))
        .unwrap_or_default();
    !key.is_empty()
        && sent.len() == key.len()
        && sent.bytes().zip(key.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Any PCM or float WAV, as 16 kHz mono. The phone app sends 16 kHz mono already.
pub fn decode_wav(bytes: &[u8]) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes)).context("the body is not a WAV file")?;
    let spec = reader.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|s| s.map(|v| v as f32 / scale)).collect::<Result<_, _>>()?
        }
    };
    let channels = spec.channels.max(1) as usize;
    let mono: Vec<f32> =
        interleaved.chunks(channels).map(|frame| frame.iter().sum::<f32>() / frame.len() as f32).collect();
    if spec.sample_rate == TARGET_RATE {
        return Ok(mono);
    }
    // The resampler holds back the last few samples until more arrive: flush with silence.
    let expected = (mono.len() as u64 * TARGET_RATE as u64 / spec.sample_rate as u64) as usize;
    let mut out = Vec::with_capacity(expected + 16);
    let mut resampler = Resampler::new(spec.sample_rate, TARGET_RATE);
    resampler.process(&mono, &mut out);
    resampler.process(&vec![0.0; spec.sample_rate as usize / 10], &mut out);
    out.truncate(expected);
    Ok(out)
}

/// This PC's Tailscale address, if Tailscale is up. Asking the OS which local address it
/// would use to reach Tailscale's own DNS server sends no packet.
pub fn tailscale_ip() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(100, 100, 100, 100), 53)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if is_tailscale_v4(ip) => Some(ip),
        _ => None,
    }
}

pub fn new_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn json<T: Serialize>(status: u16, body: &T) -> Response<Cursor<Vec<u8>>> {
    let header = Header::from_bytes("Content-Type", "application/json; charset=utf-8").expect("valid header");
    Response::from_data(serde_json::to_vec(body).unwrap_or_default()).with_status_code(status).with_header(header)
}

fn error(status: u16, message: &str) -> Response<Cursor<Vec<u8>>> {
    json(status, &serde_json::json!({ "error": message }))
}

/// The real backend: the app's loaded model, dictionary and history.
struct AppBackend(AppHandle);

impl Backend for AppBackend {
    fn health(&self) -> Health {
        let status = self.0.state::<AppState>().engine_status.lock().clone();
        Health { state: status.state, model_id: status.model_id }
    }

    fn transcribe(&self, samples: Vec<f32>) -> Result<Reply, Failure> {
        let status = self.0.state::<AppState>().engine_status.lock().clone();
        if status.state != "ready" {
            return Err(Failure::NotReady(format!("the speech model is {}", status.state)));
        }
        let audio_ms = samples.len() as u64 * 1000 / TARGET_RATE as u64;
        match dictation::transcribe(&self.0, &samples) {
            Ok(Some(done)) => {
                let entry = dictation::record(&self.0, done, &samples, "phone");
                Ok(Reply { text: entry.text, audio_ms, transcribe_ms: entry.transcribe_ms, model_id: entry.model_id })
            }
            Ok(None) => Ok(Reply { text: String::new(), audio_ms, transcribe_ms: 0, model_id: status.model_id }),
            Err(e) => Err(Failure::Failed(format!("{e:#}"))),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub running: bool,
    /// What to type in the phone app, e.g. `http://100.101.102.103:8765`.
    pub address: Option<String>,
    /// Tailscale is not up on this PC: the phone cannot reach it.
    pub tailscale: bool,
    pub error: Option<String>,
}

pub fn status(app: &AppHandle) -> Status {
    let state = app.state::<AppState>();
    let port = state.phone.lock().as_ref().map(|s| s.port);
    let error = state.phone_error.lock().clone();
    let ip = tailscale_ip();
    Status {
        running: port.is_some(),
        address: port.zip(ip).map(|(port, ip)| format!("http://{ip}:{port}")),
        tailscale: ip.is_some(),
        error,
    }
}

/// Start, stop or restart the server to match the settings.
pub fn apply(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().clone();
    let wanted = settings.phone_access.then(|| (settings.phone_port, settings.phone_key.clone()));
    let mut slot = state.phone.lock();
    if wanted == slot.as_ref().map(|s| (s.port, s.key.clone())) {
        return;
    }
    // Stop the old server before the new one takes the port.
    *slot = None;
    *state.phone_error.lock() = None;
    if let Some((port, key)) = wanted {
        // Every interface, so it keeps working when Tailscale starts after the app;
        // `allowed_peer` turns away everyone who is not on the Tailscale network.
        let bind = SocketAddr::from((Ipv4Addr::UNSPECIFIED, port));
        match Server::start(bind, key, AppBackend(app.clone())) {
            Ok(server) => *slot = Some(server),
            Err(e) => {
                log::warn!("phone server not started: {e:#}");
                *state.phone_error.lock() = Some(format!("{e:#}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpStream;

    struct Fake;

    impl Backend for Fake {
        fn health(&self) -> Health {
            Health { state: "ready".into(), model_id: "fake".into() }
        }
        fn transcribe(&self, samples: Vec<f32>) -> Result<Reply, Failure> {
            Ok(Reply { text: format!("{} samples", samples.len()), audio_ms: 0, transcribe_ms: 0, model_id: "fake".into() })
        }
    }

    fn wav(rate: u32, channels: u16, frames: usize) -> Vec<u8> {
        let spec = hound::WavSpec { channels, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut out = Cursor::new(Vec::new());
        let mut writer = hound::WavWriter::new(&mut out, spec).unwrap();
        for i in 0..frames * channels as usize {
            writer.write_sample(((i % 100) as i16 - 50) * 100).unwrap();
        }
        writer.finalize().unwrap();
        out.into_inner()
    }

    /// One raw HTTP/1.0 exchange; returns the status code and the body.
    fn send(port: u16, head: &str, body: &[u8]) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
        stream.write_all(body).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        let status = reply[9..12].parse().unwrap();
        let body = reply.split("\r\n\r\n").nth(1).unwrap_or_default().to_string();
        (status, body)
    }

    #[test]
    fn tailscale_and_loopback_only() {
        assert!(allowed_peer("127.0.0.1".parse().unwrap()));
        assert!(allowed_peer("100.64.0.1".parse().unwrap()));
        assert!(allowed_peer("100.127.255.254".parse().unwrap()));
        assert!(allowed_peer("::ffff:100.100.1.2".parse().unwrap()));
        assert!(allowed_peer("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(!allowed_peer("100.128.0.1".parse().unwrap()));
        assert!(!allowed_peer("192.168.1.20".parse().unwrap()));
        assert!(!allowed_peer("fd7a:115c:a1e1::1".parse().unwrap()));
    }

    #[test]
    fn wav_becomes_16k_mono() {
        assert_eq!(decode_wav(&wav(16_000, 1, 16_000)).unwrap().len(), 16_000);
        assert_eq!(decode_wav(&wav(48_000, 2, 48_000)).unwrap().len(), 16_000);
        assert_eq!(decode_wav(&wav(44_100, 1, 44_100)).unwrap().len(), 16_000);
        assert!(decode_wav(b"not a wav").is_err());
    }

    #[test]
    fn serves_only_with_the_key() {
        let server = Server::start("127.0.0.1:0".parse().unwrap(), "secret".into(), Fake).unwrap();
        let port = server.port;
        let audio = wav(16_000, 1, 8_000);

        let (status, _) = send(port, "POST /transcribe HTTP/1.0", &audio);
        assert_eq!(status, 401);
        let (status, _) = send(port, "POST /transcribe HTTP/1.0\r\nAuthorization: Bearer wrong!", &audio);
        assert_eq!(status, 401);

        let (status, body) = send(port, "POST /transcribe HTTP/1.0\r\nAuthorization: Bearer secret", &audio);
        assert_eq!(status, 200);
        assert!(body.contains("\"text\":\"8000 samples\""), "{body}");

        let (status, body) = send(port, "GET /health HTTP/1.0\r\nAuthorization: Bearer secret", b"");
        assert_eq!((status, body.contains("\"state\":\"ready\"")), (200, true));
        let (status, _) = send(port, "POST /transcribe HTTP/1.0\r\nAuthorization: Bearer secret", b"junk");
        assert_eq!(status, 400);
        let (status, _) = send(port, "GET /nope HTTP/1.0\r\nAuthorization: Bearer secret", b"");
        assert_eq!(status, 404);
        drop(server); // stops cleanly
    }

    /// The real model behind the real server, fed real recordings over HTTP:
    ///
    ///   ZB_MODELS=<models dir> ZB_WAVS="a.wav;b.wav" cargo test phone_smoke -- --ignored --nocapture
    #[test]
    #[ignore]
    fn phone_smoke() {
        struct Real(parking_lot::Mutex<crate::engine::Engine>);
        impl Backend for Real {
            fn health(&self) -> Health {
                Health { state: "ready".into(), model_id: self.0.lock().model_id.clone() }
            }
            fn transcribe(&self, samples: Vec<f32>) -> Result<Reply, Failure> {
                let started = std::time::Instant::now();
                let mut engine = self.0.lock();
                let text = engine.transcribe(&samples, "auto", false).map_err(|e| Failure::Failed(format!("{e:#}")))?;
                Ok(Reply {
                    text,
                    audio_ms: samples.len() as u64 * 1000 / TARGET_RATE as u64,
                    transcribe_ms: started.elapsed().as_millis() as u64,
                    model_id: engine.model_id.clone(),
                })
            }
        }

        let root = std::path::PathBuf::from(std::env::var("ZB_MODELS").expect("set ZB_MODELS"));
        let spec = crate::models::spec("cohere-transcribe-2").unwrap();
        let engine = crate::engine::Engine::load(spec, &root).expect("model loads");
        let server = Server::start("127.0.0.1:0".parse().unwrap(), "k".into(), Real(parking_lot::Mutex::new(engine))).unwrap();
        for wav in std::env::var("ZB_WAVS").expect("set ZB_WAVS").split(';') {
            let audio = std::fs::read(wav).expect("readable wav");
            let started = std::time::Instant::now();
            let (status, body) = send(server.port, "POST /transcribe HTTP/1.0\r\nAuthorization: Bearer k", &audio);
            println!("\n{wav}\n  HTTP {status} in {:.2?}\n  {body}", started.elapsed());
            assert_eq!(status, 200);
        }
    }

    #[test]
    fn empty_key_never_matches() {
        let server = Server::start("127.0.0.1:0".parse().unwrap(), String::new(), Fake).unwrap();
        let (status, _) = send(server.port, "GET /health HTTP/1.0\r\nAuthorization: Bearer ", b"");
        assert_eq!(status, 401);
    }
}
