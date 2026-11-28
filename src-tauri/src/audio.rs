//! Microphone (and optional system-audio loopback) capture, delivered as 16 kHz mono f32.
//!
//! The cpal streams live on one dedicated thread: they are created, pumped and dropped
//! there, and the rest of the app only holds a stop flag, a shared buffer and a join handle.

use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use parking_lot::Mutex;

pub const TARGET_RATE: u32 = 16_000;

/// Streaming windowed-sinc resampler (Hann window, 16 zero crossings a side).
///
/// Speech models want 16 kHz; microphones give 44.1/48 kHz. Dropping two samples out of
/// three would fold everything above 8 kHz back into the speech band, so each output
/// sample is a low-passed weighted sum of its neighbours instead.
pub struct Resampler {
    /// Input samples advanced per output sample.
    step: f64,
    /// Cutoff as a fraction of the input Nyquist frequency.
    cutoff: f64,
    /// Kernel half-width, in input samples.
    half: f64,
    /// Position of the next output sample, in input samples from the start of `buf`.
    pos: f64,
    buf: Vec<f32>,
    passthrough: bool,
}

impl Resampler {
    pub fn new(from_rate: u32, to_rate: u32) -> Self {
        let step = from_rate as f64 / to_rate as f64;
        let cutoff = (1.0 / step).min(1.0) * 0.95;
        Self {
            step,
            cutoff,
            half: 16.0 / cutoff,
            pos: 0.0,
            buf: Vec::new(),
            passthrough: from_rate == to_rate,
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.passthrough {
            out.extend_from_slice(input);
            return;
        }
        self.buf.extend_from_slice(input);
        let len = self.buf.len() as isize;
        loop {
            let hi = (self.pos + self.half).floor() as isize;
            if hi >= len {
                break; // the kernel would read samples that have not arrived yet
            }
            let lo = ((self.pos - self.half).ceil() as isize).max(0);
            let (mut acc, mut norm) = (0.0f64, 0.0f64);
            for k in lo..=hi {
                let d = k as f64 - self.pos;
                let x = PI * d * self.cutoff;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                let hann = 0.5 * (1.0 + (PI * d / self.half).cos());
                let w = sinc * hann;
                acc += self.buf[k as usize] as f64 * w;
                norm += w;
            }
            out.push(if norm.abs() > 1e-9 { (acc / norm) as f32 } else { 0.0 });
            self.pos += self.step;
        }
        // Forget input the kernel can no longer reach.
        let consumed = ((self.pos - self.half).floor() as isize).max(0) as usize;
        if consumed > 0 {
            self.buf.drain(..consumed.min(self.buf.len()));
            self.pos -= consumed as f64;
        }
    }
}

/// One cpal stream plus the raw mono samples its callback has produced so far.
struct Source {
    _stream: Stream,
    raw: Arc<Mutex<Vec<f32>>>,
    resampler: Resampler,
    /// Resampled audio not yet mixed into the output.
    pending: Vec<f32>,
}

impl Source {
    fn drain(&mut self) {
        let raw = std::mem::take(&mut *self.raw.lock());
        if !raw.is_empty() {
            self.resampler.process(&raw, &mut self.pending);
        }
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    raw: Arc<Mutex<Vec<f32>>>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels.max(1) as usize;
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            // Downmix to mono right here so the buffer stays small.
            let mut buf = raw.lock();
            buf.reserve(data.len() / channels);
            for frame in data.chunks_exact(channels) {
                let sum: f32 = frame.iter().map(|s| f32::from_sample(*s)).sum();
                buf.push(sum / channels as f32);
            }
        },
        |err| log::warn!("audio stream: {err}"),
        None,
    )
}

fn open_source(device: &cpal::Device, loopback: bool) -> Result<Source> {
    // Asking an *output* device for an input stream is how WASAPI loopback is requested.
    let supported = if loopback {
        device.default_output_config()
    } else {
        device.default_input_config()
    }
    .map_err(|e| anyhow!("no usable audio format on {device}: {e}"))?;

    let rate = supported.sample_rate();
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let raw = Arc::new(Mutex::new(Vec::<f32>::new()));

    let stream = match format {
        SampleFormat::F32 => build_stream::<f32>(device, config, raw.clone()),
        SampleFormat::I16 => build_stream::<i16>(device, config, raw.clone()),
        SampleFormat::U16 => build_stream::<u16>(device, config, raw.clone()),
        SampleFormat::I32 => build_stream::<i32>(device, config, raw.clone()),
        SampleFormat::I8 => build_stream::<i8>(device, config, raw.clone()),
        other => return Err(anyhow!("unsupported sample format {other}")),
    }
    .map_err(|e| anyhow!("could not open {device}: {e}"))?;
    stream.play().map_err(|e| anyhow!("could not start {device}: {e}"))?;

    Ok(Source {
        _stream: stream,
        raw,
        resampler: Resampler::new(rate, TARGET_RATE),
        pending: Vec::new(),
    })
}

fn find_input(host: &cpal::Host, name: Option<&str>) -> Result<cpal::Device> {
    if let Some(name) = name {
        if let Ok(devices) = host.input_devices() {
            for d in devices {
                if d.to_string() == name {
                    return Ok(d);
                }
            }
        }
        log::warn!("input device '{name}' not found, using the default");
    }
    host.default_input_device()
        .context("no microphone found — plug one in or check Windows sound settings")
}

pub fn list_inputs() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|it| it.map(|d| d.to_string()).collect())
        .unwrap_or_default()
}

/// Root-mean-square level of a block, 0..1.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// A running capture. Audio accumulates in `buffer()` until `stop()`.
pub struct Capture {
    stop: Arc<AtomicBool>,
    buffer: Arc<Mutex<Vec<f32>>>,
    join: Option<JoinHandle<()>>,
}

impl Capture {
    /// Start capturing. `on_level` is called ~25×/s with the current RMS level.
    pub fn start(
        input_device: Option<String>,
        with_system_audio: bool,
        on_level: impl Fn(f32) + Send + 'static,
    ) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let buffer = Arc::new(Mutex::new(Vec::<f32>::new()));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();

        let (stop_t, buffer_t) = (stop.clone(), buffer.clone());
        let join = thread::Builder::new()
            .name("zb-capture".into())
            .spawn(move || {
                let host = cpal::default_host();
                let opened = (|| -> Result<(Source, Option<Source>)> {
                    let mic = open_source(&find_input(&host, input_device.as_deref())?, false)?;
                    let system = if with_system_audio {
                        match host.default_output_device() {
                            Some(out) => match open_source(&out, true) {
                                Ok(s) => Some(s),
                                Err(e) => {
                                    // A meeting without system audio beats no meeting.
                                    log::warn!("system audio capture unavailable: {e}");
                                    None
                                }
                            },
                            None => None,
                        }
                    } else {
                        None
                    };
                    Ok((mic, system))
                })();

                let (mut mic, mut system) = match opened {
                    Ok(pair) => {
                        let _ = ready_tx.send(Ok(()));
                        pair
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };

                loop {
                    let stopping = stop_t.load(Ordering::Relaxed);
                    if !stopping {
                        thread::sleep(Duration::from_millis(40));
                    }
                    mic.drain();
                    let mut block = std::mem::take(&mut mic.pending);
                    if let Some(sys) = system.as_mut() {
                        sys.drain();
                        // The mic is the master clock: loopback sends nothing while the
                        // speakers are silent, so whatever is missing is treated as silence.
                        let n = block.len().min(sys.pending.len());
                        for (b, s) in block.iter_mut().zip(sys.pending.drain(..n)) {
                            *b = (*b + s).clamp(-1.0, 1.0);
                        }
                        // Never let a backlog build up if the loopback clock runs fast.
                        if sys.pending.len() > TARGET_RATE as usize {
                            sys.pending.clear();
                        }
                    }
                    if !block.is_empty() {
                        on_level(rms(&block));
                        buffer_t.lock().extend_from_slice(&block);
                    }
                    if stopping {
                        break;
                    }
                }
            })?;

        match ready_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(())) => Ok(Self { stop, buffer, join: Some(join) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(anyhow!("the audio device took too long to open")),
        }
    }

    /// Shared 16 kHz buffer, for consumers that read while recording continues.
    pub fn buffer(&self) -> Arc<Mutex<Vec<f32>>> {
        self.buffer.clone()
    }

    /// Stop the streams and return everything captured.
    pub fn stop(mut self) -> Vec<f32> {
        self.halt();
        std::mem::take(&mut *self.buffer.lock())
    }

    /// Stop the streams but leave the audio in the shared buffer.
    pub fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.halt();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Diagnostic, not a check: record a few seconds from every microphone and print the
    /// level over time. `cargo test mic_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn mic_probe() {
        let host = cpal::default_host();
        println!("default input: {:?}", host.default_input_device().map(|d| d.to_string()));
        let mut names: Vec<Option<String>> = vec![None];
        names.extend(list_inputs().into_iter().map(Some));
        for name in names {
            let label = name.clone().unwrap_or_else(|| "(Windows default)".into());
            let started = std::time::Instant::now();
            match Capture::start(name, false, |_| {}) {
                Err(e) => println!("{label}: FAILED to open: {e:#}"),
                Ok(capture) => {
                    let opened_ms = started.elapsed().as_millis();
                    thread::sleep(Duration::from_secs(4));
                    let audio = capture.stop();
                    let window = TARGET_RATE as usize / 4;
                    let levels: Vec<String> = audio.chunks(window).map(|w| format!("{:.4}", rms(w))).collect();
                    let zeros = audio.iter().filter(|s| **s == 0.0).count();
                    println!(
                        "{label}: opened in {opened_ms} ms, {} samples ({:.1} s), {} exactly zero, overall rms {:.5}",
                        audio.len(),
                        audio.len() as f32 / TARGET_RATE as f32,
                        zeros,
                        rms(&audio)
                    );
                    println!("    per 250 ms: {}", levels.join(" "));
                }
            }
        }
    }

    fn tone(freq: f32, rate: u32, secs: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * 0.5)
            .collect()
    }

    #[test]
    fn resamples_to_the_expected_length() {
        let input = tone(440.0, 48_000, 1.0);
        let mut r = Resampler::new(48_000, 16_000);
        let mut out = Vec::new();
        for chunk in input.chunks(1_920) {
            r.process(chunk, &mut out);
        }
        // One second in, one second out, minus the kernel's look-ahead.
        assert!((15_900..=16_000).contains(&out.len()), "got {}", out.len());
    }

    #[test]
    fn keeps_speech_band_and_removes_aliasing() {
        let mut out_low = Vec::new();
        Resampler::new(48_000, 16_000).process(&tone(1_000.0, 48_000, 0.5), &mut out_low);
        // A 1 kHz tone is well inside the passband: level is preserved (0.5 peak → ~0.354 RMS).
        assert!((rms(&out_low[200..]) - 0.3535).abs() < 0.01, "low {}", rms(&out_low[200..]));

        let mut out_high = Vec::new();
        Resampler::new(48_000, 16_000).process(&tone(12_000.0, 48_000, 0.5), &mut out_high);
        // 12 kHz cannot exist at 16 kHz; it must be filtered out, not folded down to 4 kHz.
        assert!(rms(&out_high[200..]) < 0.01, "high {}", rms(&out_high[200..]));
    }

    #[test]
    fn chunking_does_not_change_the_output() {
        let input = tone(700.0, 44_100, 0.4);
        let mut whole = Vec::new();
        Resampler::new(44_100, 16_000).process(&input, &mut whole);
        let mut pieces = Vec::new();
        let mut r = Resampler::new(44_100, 16_000);
        for chunk in input.chunks(333) {
            r.process(chunk, &mut pieces);
        }
        assert_eq!(whole.len(), pieces.len());
        for (a, b) in whole.iter().zip(&pieces) {
            assert!((a - b).abs() < 1e-4);
        }
    }
}
