//! The dictation loop: hotkey → record → transcribe → paste.
//!
//! A single controller thread owns the whole cycle and takes commands over a channel, so
//! "pressed" and "released" are always handled in order and never on the UI thread.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::audio::{Capture, TARGET_RATE};
use crate::state::{AppState, PhaseEvent};
use crate::store::{self, HistoryEntry, HISTORY_CAP};
use crate::dataset::{self, Sample};
use crate::{dictionary, llm, paste};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Begin,
    End,
    Toggle,
    Cancel,
}

const OVERLAY_W: f64 = 300.0;
const OVERLAY_H: f64 = 64.0;
/// Shorter than this is an accidental tap, not speech.
const MIN_AUDIO_MS: u64 = 300;

pub fn send(app: &AppHandle, cmd: Command) {
    if let Some(tx) = app.state::<AppState>().dictation.lock().as_ref() {
        let _ = tx.send(cmd);
    }
}

pub fn spawn_controller(app: &AppHandle) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    let app = app.clone();
    thread::Builder::new()
        .name("zb-dictation".into())
        .spawn(move || controller(app, rx))
        .expect("dictation thread");
    tx
}

fn controller(app: AppHandle, rx: Receiver<Command>) {
    let mut capture: Option<Capture> = None;
    while let Ok(cmd) = rx.recv() {
        let recording = capture.is_some();
        match (cmd, recording) {
            (Command::Begin, false) | (Command::Toggle, false) => capture = begin(&app),
            (Command::End, true) | (Command::Toggle, true) => {
                if let Some(c) = capture.take() {
                    finish(&app, c);
                    // Presses made while the model was busy are stale by now.
                    while rx.try_recv().is_ok() {}
                }
            }
            (Command::Cancel, true) => {
                capture = None; // dropping the capture stops the stream
                set_phase(&app, "idle", None);
                hide_overlay(&app);
            }
            _ => {}
        }
    }
}

fn begin(app: &AppHandle) -> Option<Capture> {
    let state = app.state::<AppState>();
    let status = state.engine_status.lock().clone();
    if status.state != "ready" {
        let why = match status.state.as_str() {
            "loading" => "The model is still loading — one moment.".to_string(),
            "missing" => "No speech model yet. Open ZBWhisper and download one.".to_string(),
            _ => format!("The speech model failed to load: {}", status.message),
        };
        flash(app, &why);
        return None;
    }

    let device = state.settings.lock().input_device.clone();
    let level_app = app.clone();
    match Capture::start(device, false, move |level| {
        let _ = level_app.emit("level", level);
    }) {
        Ok(capture) => {
            set_phase(app, "recording", None);
            show_overlay(app);
            Some(capture)
        }
        Err(e) => {
            flash(app, &format!("{e:#}"));
            None
        }
    }
}

fn finish(app: &AppHandle, capture: Capture) {
    let state = app.state::<AppState>();
    let samples = capture.stop();
    let audio_ms = samples.len() as u64 * 1000 / TARGET_RATE as u64;
    if audio_ms < MIN_AUDIO_MS {
        set_phase(app, "idle", None);
        hide_overlay(app);
        return;
    }

    set_phase(app, "transcribing", None);
    let settings = state.settings.lock().clone();
    let done = match transcribe(app, &samples) {
        Ok(Some(done)) => done,
        Ok(None) => return flash(app, "Nothing heard — check the microphone."),
        Err(e) => return flash(app, &format!("{e:#}")),
    };

    let delivered = if settings.auto_paste {
        paste::paste(&done.text, settings.restore_clipboard)
    } else {
        paste::copy(&done.text)
    };
    record(app, done, &samples, "");

    match delivered {
        Ok(()) => {
            set_phase(app, "idle", None);
            hide_overlay(app);
        }
        // The text is safe in the history even if the paste failed.
        Err(e) => flash(app, &format!("Transcribed, but could not paste: {e:#}")),
    }
}

/// A recording turned into text, before it is kept anywhere.
pub struct Transcribed {
    pub text: String,
    pub raw_text: String,
    pub model_id: String,
    pub audio_ms: u64,
    pub transcribe_ms: u64,
    /// The text no longer matches the audio word for word.
    pub cleaned: bool,
}

/// Speech model, personal dictionary, then the optional language-model cleanup. Shared by
/// the shortcut and the phone. `None` means the recording held no speech.
pub fn transcribe(app: &AppHandle, samples: &[f32]) -> anyhow::Result<Option<Transcribed>> {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().clone();
    let audio_ms = samples.len() as u64 * 1000 / TARGET_RATE as u64;
    let started = Instant::now();

    let (raw_text, model_id) = {
        let mut engine = state.engine.lock();
        let engine = engine.as_mut().ok_or_else(|| anyhow::anyhow!("the speech model is not loaded"))?;
        let text = engine.transcribe(samples, &settings.language, settings.drop_fillers)?;
        (text, engine.model_id.clone())
    };
    let transcribe_ms = started.elapsed().as_millis() as u64;
    if raw_text.is_empty() {
        return Ok(None);
    }

    // The personal dictionary: fix what the model is known to get wrong.
    let (mut text, vocabulary) = {
        let mut rules = state.dictionary.lock();
        let fixed = dictionary::apply(&raw_text, &mut rules);
        if fixed != raw_text {
            // A rule fired: its hit count changed.
            if let Err(e) = store::write_json(&state.paths.dictionary(), &*rules) {
                log::warn!("dictionary not saved: {e:#}");
            }
        }
        (fixed, dictionary::vocabulary(&rules))
    };

    // Either kind of cleanup leaves text that no longer matches the audio word for word.
    let mut cleaned =
        settings.drop_fillers && crate::models::spec(&model_id).is_some_and(|m| m.can_drop_fillers);
    if settings.cleanup_with_llm {
        // Cleanup is a nicety: if the language model is down, the text still gets typed.
        match tauri::async_runtime::block_on(llm::chat(&settings, &llm::cleanup_system(&vocabulary), &text, 20)) {
            Ok(reworded) => {
                text = reworded;
                cleaned = true;
            }
            Err(e) => log::warn!("cleanup skipped: {e:#}"),
        }
    }
    Ok(Some(Transcribed { text, raw_text, model_id, audio_ms, transcribe_ms, cleaned }))
}

/// Put a dictation in the history and, if the user opted in, its audio in the training set.
/// `source` is `phone` for the phone app, empty for this PC.
pub fn record(app: &AppHandle, done: Transcribed, samples: &[f32], source: &str) -> HistoryEntry {
    let state = app.state::<AppState>();
    let keep_audio = state.settings.lock().keep_audio;
    let id = uuid::Uuid::new_v4().to_string();
    let created_at = chrono::Local::now().to_rfc3339();
    // Opt-in: keep the recording next to its text, for a future fine-tune.
    let has_audio = keep_audio && {
        let sample = Sample {
            id: id.clone(),
            created_at: created_at.clone(),
            audio_ms: done.audio_ms,
            model_id: done.model_id.clone(),
            raw_text: done.raw_text.clone(),
            text: done.text.clone(),
            corrected: false,
            cleaned: done.cleaned,
        };
        dataset::save(&state.paths.dataset(), &sample, samples)
            .inspect_err(|e| log::warn!("recording not kept: {e:#}"))
            .is_ok()
    };
    let entry = HistoryEntry {
        id,
        words: store::count_words(&done.text),
        text: done.text,
        created_at,
        audio_ms: done.audio_ms,
        transcribe_ms: done.transcribe_ms,
        model_id: done.model_id,
        raw_text: done.raw_text,
        corrected: false,
        has_audio,
        source: source.to_string(),
    };
    {
        let mut history = state.history.lock();
        history.insert(0, entry.clone());
        history.truncate(HISTORY_CAP);
        if let Err(e) = store::write_json(&state.paths.history(), &*history) {
            log::warn!("history not saved: {e:#}");
        }
    }
    let _ = app.emit("history-added", entry.clone());
    entry
}

pub fn set_phase(app: &AppHandle, phase: &str, notice: Option<String>) {
    *app.state::<AppState>().phase.lock() = phase.to_string();
    let _ = app.emit("phase", PhaseEvent { phase: phase.into(), notice });
}

/// Go back to idle with a message, keeping the overlay up long enough to read it.
fn flash(app: &AppHandle, message: &str) {
    log::warn!("{message}");
    set_phase(app, "idle", Some(message.to_string()));
    show_overlay(app);
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(2600));
        if *app.state::<AppState>().phase.lock() == "idle" {
            hide_overlay(&app);
        }
    });
}

pub fn create_overlay(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .title("ZBWhisper overlay")
        .inner_size(OVERLAY_W, OVERLAY_H)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        // Never take focus: the text has to land in the app the user is typing in.
        .focused(false)
        .focusable(false)
        .visible(false)
        .build()?;
    Ok(())
}

/// Show the pill at the bottom centre of the monitor the cursor is on.
fn show_overlay(app: &AppHandle) {
    let Some(window) = app.get_webview_window("overlay") else { return };
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    if let Some(m) = monitor {
        let scale = m.scale_factor();
        let (pos, size) = (m.position(), m.size());
        let x = pos.x as f64 + (size.width as f64 - OVERLAY_W * scale) / 2.0;
        let y = pos.y as f64 + size.height as f64 - (OVERLAY_H + 84.0) * scale;
        let _ = window.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
    }
    let _ = window.show();
}

fn hide_overlay(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("overlay") {
        let _ = window.hide();
    }
}
