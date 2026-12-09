//! Shared application state and the events the UI listens to.

use std::collections::HashSet;
use std::sync::mpsc::Sender;
use std::thread;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::dictation::Command;
use crate::dictionary::Rule;
use crate::engine::Engine;
use crate::meetings::ActiveMeeting;
use crate::models;
use crate::store::{HistoryEntry, Paths, Settings};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    /// `missing` (not downloaded), `loading`, `ready` or `error`.
    pub state: String,
    pub model_id: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseEvent {
    /// `idle`, `recording` or `transcribing`.
    pub phase: String,
    /// Something to tell the user as the phase changes (an error, "nothing heard"…).
    pub notice: Option<String>,
}

pub struct AppState {
    pub paths: Paths,
    pub settings: Mutex<Settings>,
    pub history: Mutex<Vec<HistoryEntry>>,
    pub dictionary: Mutex<Vec<Rule>>,
    pub engine: Mutex<Option<Engine>>,
    pub engine_status: Mutex<EngineStatus>,
    pub phase: Mutex<String>,
    pub meeting: Mutex<Option<ActiveMeeting>>,
    pub downloading: Mutex<HashSet<String>>,
    pub dictation: Mutex<Option<Sender<Command>>>,
    /// Why the global shortcut is not armed (usually: another app registered it first).
    pub hotkey_error: Mutex<Option<String>>,
    /// The server the phone app talks to, while phone access is on.
    pub phone: Mutex<Option<crate::phone::Server>>,
    /// Why that server is not running although it should (usually: the port is taken).
    pub phone_error: Mutex<Option<String>>,
}

pub fn set_engine_status(app: &AppHandle, state: &str, model_id: &str, message: &str) {
    let status = EngineStatus { state: state.into(), model_id: model_id.into(), message: message.into() };
    *app.state::<AppState>().engine_status.lock() = status.clone();
    let _ = app.emit("engine-status", status);
}

/// (Re)load the model named in the settings, off the calling thread.
pub fn load_engine(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        let state = app.state::<AppState>();
        let model_id = state.settings.lock().model_id.clone();
        let Some(spec) = models::spec(&model_id) else {
            set_engine_status(&app, "error", &model_id, "Unknown model in settings.");
            return;
        };
        if !spec.is_installed(&state.paths.models()) {
            *state.engine.lock() = None;
            set_engine_status(&app, "missing", &model_id, "Download this model to start dictating.");
            return;
        }
        if state.engine.lock().as_ref().is_some_and(|e| e.model_id == model_id) {
            set_engine_status(&app, "ready", &model_id, "");
            return;
        }
        set_engine_status(&app, "loading", &model_id, "Loading the model…");
        // Free the previous model before the new one allocates.
        *state.engine.lock() = None;
        match Engine::load(spec, &state.paths.models()) {
            Ok(engine) => {
                // The settings may have moved on while this one was loading.
                if state.settings.lock().model_id == model_id {
                    *state.engine.lock() = Some(engine);
                    set_engine_status(&app, "ready", &model_id, "");
                }
            }
            Err(e) => set_engine_status(&app, "error", &model_id, &format!("{e:#}")),
        }
    });
}
