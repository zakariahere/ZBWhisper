//! Meeting mode: record for as long as it takes, transcribe in the background as the
//! audio arrives, then hand the transcript to a local language model for notes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::audio::{rms, Capture, TARGET_RATE};
use crate::state::AppState;
use crate::dictionary;
use crate::store::{self, Meeting, Segment};

const RATE: usize = TARGET_RATE as usize;
/// Transcribe once this much audio is waiting…
const CHUNK_MAX: usize = 28 * RATE;
/// …cutting at the quietest moment after this point, so words are not sliced in half.
const CHUNK_MIN: usize = 16 * RATE;
const FRAME: usize = 480; // 30 ms

pub struct ActiveMeeting {
    pub id: String,
    stop: Arc<AtomicBool>,
    capture: Capture,
    _worker: JoinHandle<()>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SegmentEvent {
    meeting_id: String,
    segment: Segment,
}

/// Index of the quietest 30 ms frame in `[CHUNK_MIN, len)`.
fn quietest_cut(audio: &[f32]) -> usize {
    let mut best = (audio.len(), f32::MAX);
    let mut i = CHUNK_MIN.min(audio.len());
    while i + FRAME <= audio.len() {
        let level = rms(&audio[i..i + FRAME]);
        if level < best.1 {
            best = (i + FRAME / 2, level);
        }
        i += FRAME;
    }
    best.0
}

pub fn start(app: &AppHandle, title: Option<String>) -> Result<Meeting> {
    let state = app.state::<AppState>();
    if state.meeting.lock().is_some() {
        return Err(anyhow!("a meeting is already being recorded"));
    }
    if state.engine_status.lock().state != "ready" {
        return Err(anyhow!("the speech model is not ready yet"));
    }
    let settings = state.settings.lock().clone();
    let now = chrono::Local::now();
    let meeting = Meeting {
        id: uuid::Uuid::new_v4().to_string(),
        title: title
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| format!("Meeting · {}", now.format("%d %b %Y, %H:%M"))),
        started_at: now.to_rfc3339(),
        model_id: settings.model_id.clone(),
        state: "recording".into(),
        ..Default::default()
    };
    store::write_json(&state.paths.meeting(&meeting.id), &meeting)?;

    let level_app = app.clone();
    let capture = Capture::start(settings.input_device, settings.meeting_capture_system, move |l| {
        let _ = level_app.emit("level", l);
    })?;

    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let (app, stop, buffer, meeting) = (app.clone(), stop.clone(), capture.buffer(), meeting.clone());
        thread::Builder::new()
            .name("zb-meeting".into())
            .spawn(move || transcribe_loop(app, stop, buffer, meeting, settings.language, settings.drop_fillers))?
    };

    *state.meeting.lock() = Some(ActiveMeeting { id: meeting.id.clone(), stop, capture, _worker: worker });
    Ok(meeting)
}

/// Stop recording. The remaining audio is transcribed in the background; a
/// `meeting-updated` event carries the finished meeting.
pub fn stop(app: &AppHandle) -> Result<String> {
    let state = app.state::<AppState>();
    let mut active = state.meeting.lock().take().ok_or_else(|| anyhow!("no meeting is being recorded"))?;
    // Stop the streams first so the buffer is final, then let the worker drain it.
    active.capture.halt();
    active.stop.store(true, Ordering::Relaxed);
    Ok(active.id)
}

fn transcribe_loop(
    app: AppHandle,
    stop: Arc<AtomicBool>,
    buffer: Arc<Mutex<Vec<f32>>>,
    mut meeting: Meeting,
    language: String,
    drop_fillers: bool,
) {
    let state = app.state::<AppState>();
    let started = Instant::now();
    // Samples already handed to the model (and removed from the buffer).
    let mut consumed: usize = 0;
    let mut announced_stop = false;

    loop {
        let stopping = stop.load(Ordering::Relaxed);
        if stopping && !announced_stop {
            announced_stop = true;
            meeting.duration_secs = started.elapsed().as_secs();
            meeting.state = "transcribing".into();
            save_and_emit(&app, &meeting);
        }

        let chunk: Option<Vec<f32>> = {
            let mut buf = buffer.lock();
            if buf.len() >= CHUNK_MAX {
                let cut = quietest_cut(&buf[..CHUNK_MAX]);
                Some(buf.drain(..cut).collect())
            } else if stopping && !buf.is_empty() {
                Some(std::mem::take(&mut *buf))
            } else {
                None
            }
        };

        match chunk {
            Some(chunk) => {
                let start = consumed as f32 / RATE as f32;
                consumed += chunk.len();
                let end = consumed as f32 / RATE as f32;
                let text = match state.engine.lock().as_mut() {
                    Some(engine) => engine.transcribe(&chunk, &language, drop_fillers),
                    None => Err(anyhow!("the speech model was unloaded")),
                };
                match text {
                    Ok(text) if !text.is_empty() => {
                        let text = dictionary::apply(&text, &mut state.dictionary.lock());
                        let segment = Segment { start, end, text };
                        meeting.segments.push(segment.clone());
                        let _ = store::write_json(&state.paths.meeting(&meeting.id), &meeting);
                        let _ = app.emit("meeting-segment", SegmentEvent { meeting_id: meeting.id.clone(), segment });
                    }
                    Ok(_) => {} // silence
                    Err(e) => log::warn!("meeting chunk lost: {e:#}"),
                }
            }
            None if stopping => break,
            None => thread::sleep(Duration::from_millis(400)),
        }
    }

    meeting.state = "done".into();
    save_and_emit(&app, &meeting);
}

fn save_and_emit(app: &AppHandle, meeting: &Meeting) {
    let state = app.state::<AppState>();
    if let Err(e) = store::write_json(&state.paths.meeting(&meeting.id), meeting) {
        log::warn!("meeting not saved: {e:#}");
    }
    let _ = app.emit("meeting-updated", meeting.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_at_the_pause() {
        // 28 s of "speech" with one 300 ms pause at 21 s.
        let mut audio: Vec<f32> = (0..CHUNK_MAX).map(|i| ((i as f32) * 0.3).sin() * 0.4).collect();
        let pause = 21 * RATE;
        for s in &mut audio[pause..pause + RATE * 3 / 10] {
            *s = 0.0;
        }
        let cut = quietest_cut(&audio);
        assert!((pause..pause + RATE * 3 / 10).contains(&cut), "cut at {cut}");
    }

    #[test]
    fn never_cuts_before_the_minimum() {
        let audio = vec![0.0f32; CHUNK_MAX];
        assert!(quietest_cut(&audio) >= CHUNK_MIN);
    }
}
