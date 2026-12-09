//! ZBWhisper — local voice dictation and meeting notes.

mod audio;
mod autostart;
mod dataset;
mod dictation;
mod dictionary;
mod engine;
mod hotkey;
mod llm;
mod meetings;
mod models;
mod paste;
mod phone;
mod state;
mod store;

use std::collections::HashSet;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};

use dictation::Command;
use dictionary::{Rule, Suggestion};
use state::{AppState, EngineStatus};
use store::{HistoryEntry, Meeting, Paths, Settings};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    settings: Settings,
    phase: String,
    engine: EngineStatus,
    models: Vec<models::ModelInfo>,
    downloading: Vec<String>,
    history: Vec<HistoryEntry>,
    active_meeting_id: Option<String>,
    hotkey_error: Option<String>,
    version: String,
}

#[tauri::command]
fn snapshot(app: AppHandle, state: State<AppState>) -> Snapshot {
    Snapshot {
        settings: state.settings.lock().clone(),
        phase: state.phase.lock().clone(),
        engine: state.engine_status.lock().clone(),
        models: models::list(&state.paths.models()),
        downloading: state.downloading.lock().iter().cloned().collect(),
        history: state.history.lock().clone(),
        active_meeting_id: state.meeting.lock().as_ref().map(|m| m.id.clone()),
        hotkey_error: state.hotkey_error.lock().clone(),
        version: app.package_info().version.to_string(),
    }
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, mut settings: Settings) -> CmdResult<Settings> {
    let previous = state.settings.lock().clone();
    if settings.phone_access && settings.phone_key.is_empty() {
        settings.phone_key = phone::new_key();
    }

    // Also retry when the saved shortcut was unusable at startup.
    if settings.hotkey != previous.hotkey || state.hotkey_error.lock().is_some() {
        let combo = hotkey::Combo::parse(&settings.hotkey).map_err(err)?;
        hotkey::set_combo(combo);
        *state.hotkey_error.lock() = None;
    }

    *state.settings.lock() = settings.clone();
    store::write_json(&state.paths.settings(), &settings).map_err(err)?;
    if settings.model_id != previous.model_id {
        state::load_engine(&app);
    }
    phone::apply(&app);
    Ok(settings)
}

#[tauri::command]
fn phone_status(app: AppHandle) -> phone::Status {
    phone::status(&app)
}

/// Replace the phone key: the phone app has to be given the new one.
#[tauri::command]
fn phone_new_key(app: AppHandle, state: State<AppState>) -> CmdResult<Settings> {
    let settings = {
        let mut settings = state.settings.lock();
        settings.phone_key = phone::new_key();
        settings.clone()
    };
    store::write_json(&state.paths.settings(), &settings).map_err(err)?;
    phone::apply(&app);
    Ok(settings)
}

#[tauri::command]
fn list_models(state: State<AppState>) -> Vec<models::ModelInfo> {
    models::list(&state.paths.models())
}

#[tauri::command]
async fn download_model(app: AppHandle, id: String) -> CmdResult<()> {
    let spec = models::spec(&id).ok_or("unknown model")?;
    let root = {
        let state = app.state::<AppState>();
        if !state.downloading.lock().insert(id.clone()) {
            return Err("this model is already downloading".into());
        }
        state.paths.models()
    };

    let progress_app = app.clone();
    let result = models::download(spec, &root, move |p| {
        let _ = progress_app.emit("model-progress", p);
    })
    .await;

    let state = app.state::<AppState>();
    state.downloading.lock().remove(&id);
    let _ = app.emit("models-changed", ());
    result.map_err(err)?;
    if state.settings.lock().model_id == id {
        state::load_engine(&app);
    }
    Ok(())
}

#[tauri::command]
fn delete_model(app: AppHandle, state: State<AppState>, id: String) -> CmdResult<()> {
    let spec = models::spec(&id).ok_or("unknown model")?;
    if state.downloading.lock().contains(&id) {
        return Err("wait for the download to finish first".into());
    }
    // ONNX Runtime keeps the files mapped while the model is loaded.
    if state.engine.lock().as_ref().is_some_and(|e| e.model_id == id) {
        *state.engine.lock() = None;
    }
    models::delete(spec, &state.paths.models()).map_err(err)?;
    let _ = app.emit("models-changed", ());
    state::load_engine(&app);
    Ok(())
}

/// Listen for the next chord the user presses, to use as the new shortcut. The answer
/// arrives as a `hotkey-captured` event.
#[tauri::command]
fn hotkey_capture_start() {
    hotkey::start_capture();
}

#[tauri::command]
fn hotkey_capture_stop() {
    hotkey::stop_capture();
}

#[tauri::command]
fn list_inputs() -> Vec<String> {
    audio::list_inputs()
}

#[tauri::command]
fn dictation_toggle(app: AppHandle) {
    dictation::send(&app, Command::Toggle);
}

#[tauri::command]
fn dictation_cancel(app: AppHandle) {
    dictation::send(&app, Command::Cancel);
}

#[tauri::command]
fn copy_text(text: String) -> CmdResult<()> {
    paste::copy(&text).map_err(err)
}

#[tauri::command]
fn delete_history(state: State<AppState>, id: Option<String>) -> CmdResult<Vec<HistoryEntry>> {
    let mut history = state.history.lock();
    match id {
        Some(id) => {
            // Deleting one dictation means "do not keep this": its recording goes too.
            dataset::delete(&state.paths.dataset(), &id);
            history.retain(|h| h.id != id);
        }
        // Clearing the list is tidying up; the training set has its own delete.
        None => history.clear(),
    }
    store::write_json(&state.paths.history(), &*history).map_err(err)?;
    Ok(history.clone())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Correction {
    entry: HistoryEntry,
    /// Replacements found in the fix that are not dictionary rules yet.
    suggestions: Vec<Suggestion>,
}

/// The user fixed a dictation by hand: keep the fix, and report what they changed so it
/// can become a dictionary rule.
#[tauri::command]
fn correct_history(state: State<AppState>, id: String, text: String) -> CmdResult<Correction> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("the text cannot be empty; delete the dictation instead".into());
    }
    let (entry, before) = {
        let mut history = state.history.lock();
        let entry = history.iter_mut().find(|h| h.id == id).ok_or("that dictation is no longer in the history")?;
        let before = std::mem::replace(&mut entry.text, text.clone());
        entry.corrected = true;
        entry.words = store::count_words(&text);
        let entry = entry.clone();
        store::write_json(&state.paths.history(), &*history).map_err(err)?;
        (entry, before)
    };
    if entry.has_audio {
        dataset::correct(&state.paths.dataset(), &id, &text).map_err(err)?;
    }
    let rules = state.dictionary.lock();
    let suggestions = dictionary::learn(&before, &text)
        .into_iter()
        .filter(|s| !rules.iter().any(|r| r.from.to_lowercase() == s.from.to_lowercase() && r.to == s.to))
        .collect();
    Ok(Correction { entry, suggestions })
}

#[tauri::command]
fn dictionary_list(state: State<AppState>) -> Vec<Rule> {
    state.dictionary.lock().clone()
}

/// Add a rule, or update the one that already covers the same phrase.
#[tauri::command]
fn dictionary_add(state: State<AppState>, from: String, to: String, source: String) -> CmdResult<Vec<Rule>> {
    let (from, to) = (from.trim().to_string(), to.trim().to_string());
    if from.is_empty() || to.is_empty() {
        return Err("fill in both sides of the rule".into());
    }
    if from == to {
        return Err("both sides are the same, so the rule would change nothing".into());
    }
    let mut rules = state.dictionary.lock();
    match rules.iter_mut().find(|r| r.from.to_lowercase() == from.to_lowercase()) {
        Some(existing) => {
            existing.to = to;
            existing.enabled = true;
        }
        None => rules.insert(
            0,
            Rule {
                id: uuid::Uuid::new_v4().to_string(),
                from,
                to,
                enabled: true,
                hits: 0,
                source: if source == "learned" { "learned".into() } else { "manual".into() },
                created_at: chrono::Local::now().to_rfc3339(),
            },
        ),
    }
    store::write_json(&state.paths.dictionary(), &*rules).map_err(err)?;
    Ok(rules.clone())
}

#[tauri::command]
fn dictionary_set_enabled(state: State<AppState>, id: String, enabled: bool) -> CmdResult<Vec<Rule>> {
    let mut rules = state.dictionary.lock();
    if let Some(rule) = rules.iter_mut().find(|r| r.id == id) {
        rule.enabled = enabled;
    }
    store::write_json(&state.paths.dictionary(), &*rules).map_err(err)?;
    Ok(rules.clone())
}

#[tauri::command]
fn dictionary_delete(state: State<AppState>, id: String) -> CmdResult<Vec<Rule>> {
    let mut rules = state.dictionary.lock();
    rules.retain(|r| r.id != id);
    store::write_json(&state.paths.dictionary(), &*rules).map_err(err)?;
    Ok(rules.clone())
}

#[tauri::command]
fn dataset_stats(state: State<AppState>) -> dataset::Stats {
    dataset::stats(&state.paths.dataset())
}

/// Write the NeMo manifest and return where it is.
#[tauri::command]
fn dataset_export(state: State<AppState>) -> CmdResult<String> {
    dataset::export_manifest(&state.paths.dataset()).map(|p| p.display().to_string()).map_err(err)
}

/// Delete every kept recording. History entries stay, without their audio.
#[tauri::command]
fn dataset_clear(state: State<AppState>) -> CmdResult<Vec<HistoryEntry>> {
    dataset::delete_all(&state.paths.dataset()).map_err(err)?;
    let mut history = state.history.lock();
    for entry in history.iter_mut() {
        entry.has_audio = false;
    }
    store::write_json(&state.paths.history(), &*history).map_err(err)?;
    Ok(history.clone())
}

/// Show the training-set folder in Explorer.
#[tauri::command]
fn dataset_reveal(state: State<AppState>) -> CmdResult<()> {
    std::process::Command::new("explorer").arg(state.paths.dataset()).spawn().map(|_| ()).map_err(err)
}

#[tauri::command]
fn meeting_start(app: AppHandle, title: Option<String>) -> CmdResult<Meeting> {
    meetings::start(&app, title).map_err(err)
}

#[tauri::command]
fn meeting_stop(app: AppHandle) -> CmdResult<String> {
    meetings::stop(&app).map_err(err)
}

#[tauri::command]
fn list_meetings(state: State<AppState>) -> Vec<Meeting> {
    store::list_meetings(&state.paths)
}

#[tauri::command]
fn save_meeting(state: State<AppState>, id: String, title: String, notes: String) -> CmdResult<Meeting> {
    let path = state.paths.meeting(&id);
    let mut meeting: Meeting = store::read_json(&path);
    if meeting.id.is_empty() {
        return Err("meeting not found".into());
    }
    meeting.title = title;
    meeting.notes = notes;
    store::write_json(&path, &meeting).map_err(err)?;
    Ok(meeting)
}

#[tauri::command]
fn delete_meeting(state: State<AppState>, id: String) -> CmdResult<()> {
    if state.meeting.lock().as_ref().is_some_and(|m| m.id == id) {
        return Err("stop the recording before deleting it".into());
    }
    let path = state.paths.meeting(&id);
    if path.exists() {
        std::fs::remove_file(path).map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
async fn generate_notes(app: AppHandle, id: String) -> CmdResult<Meeting> {
    let (settings, path, vocabulary) = {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().clone();
        let vocabulary = dictionary::vocabulary(&state.dictionary.lock());
        (settings, state.paths.meeting(&id), vocabulary)
    };
    let mut meeting: Meeting = store::read_json(&path);
    let transcript = meeting.transcript();
    if transcript.trim().is_empty() {
        return Err("there is no transcript to summarise yet".into());
    }
    let prompt = format!("Meeting title: {}\n\nTranscript:\n{}", meeting.title, transcript);
    meeting.notes = llm::chat(&settings, &llm::notes_system(&vocabulary), &prompt, 600).await.map_err(err)?;
    store::write_json(&path, &meeting).map_err(err)?;
    Ok(meeting)
}

#[tauri::command]
async fn llm_models(settings: Settings) -> CmdResult<Vec<String>> {
    llm::list_models(&settings).await.map_err(err)
}

#[tauri::command]
fn autostart_status() -> autostart::Status {
    autostart::status()
}

#[tauri::command]
fn autostart_set(enabled: bool) -> CmdResult<autostart::Status> {
    autostart::set(enabled).map_err(err)
}

/// The whole logging setup: warnings and info from this crate, to stderr.
struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info && metadata.target().starts_with("zbwhisper")
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.level().as_str().to_lowercase(), record.args());
        }
    }
    fn flush(&self) {}
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open ZBWhisper", true, None::<&str>)?;
    let dictate = MenuItem::with_id(app, "dictate", "Start / stop dictation", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &dictate, &PredefinedMenuItem::separator(app)?, &quit])?;

    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("ZBWhisper")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "dictate" => dictation::send(app, Command::Toggle),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if log::set_logger(&StderrLog).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .setup(|app| {
            let handle = app.handle().clone();
            let paths = Paths::new(app.path().app_data_dir()?)?;
            let settings: Settings = store::read_json(&paths.settings());
            let history: Vec<HistoryEntry> = store::read_json(&paths.history());
            let rules: Vec<Rule> = store::read_json(&paths.dictionary());

            app.manage(AppState {
                engine_status: Mutex::new(EngineStatus {
                    state: "loading".into(),
                    model_id: settings.model_id.clone(),
                    message: String::new(),
                }),
                paths,
                settings: Mutex::new(settings.clone()),
                history: Mutex::new(history),
                dictionary: Mutex::new(rules),
                engine: Mutex::new(None),
                phase: Mutex::new("idle".into()),
                meeting: Mutex::new(None),
                downloading: Mutex::new(HashSet::new()),
                dictation: Mutex::new(None),
                hotkey_error: Mutex::new(None),
                phone: Mutex::new(None),
                phone_error: Mutex::new(None),
            });
            *app.state::<AppState>().dictation.lock() = Some(dictation::spawn_controller(&handle));

            // A saved shortcut that no longer parses falls back to the default for this
            // session; the UI shows why and lets the user pick again.
            let combo = hotkey::Combo::parse(&settings.hotkey).unwrap_or_else(|e| {
                let problem = format!("\"{}\" is not usable: {e:#}", settings.hotkey);
                log::warn!("{problem}");
                *app.state::<AppState>().hotkey_error.lock() = Some(problem);
                hotkey::Combo::DEFAULT
            });
            let hook_app = handle.clone();
            let installed = hotkey::install(combo, move |event| match event {
                hotkey::Event::Signal(signal) => {
                    let toggle = hook_app.state::<AppState>().settings.lock().hotkey_mode == "toggle";
                    let command = match (signal, toggle) {
                        (hotkey::Signal::Pressed, true) => Some(Command::Toggle),
                        (hotkey::Signal::Pressed, false) => Some(Command::Begin),
                        (hotkey::Signal::Released, false) => Some(Command::End),
                        (hotkey::Signal::Released, true) => None,
                        // The chord was the start of a longer shortcut: drop the recording.
                        (hotkey::Signal::Cancelled, _) => Some(Command::Cancel),
                    };
                    if let Some(command) = command {
                        dictation::send(&hook_app, command);
                    }
                }
                hotkey::Event::Captured(combo) => {
                    let _ = hook_app.emit("hotkey-captured", combo);
                }
            });
            if let Err(e) = installed {
                let problem = format!("{e:#}");
                log::warn!("{problem}");
                *app.state::<AppState>().hotkey_error.lock() = Some(problem);
            }
            build_tray(&handle)?;
            dictation::create_overlay(&handle)?;
            state::load_engine(&handle);
            phone::apply(&handle);
            // The window is created hidden. Launched by Windows at sign-in, it stays that
            // way: the app waits in the tray with the shortcut armed.
            if !autostart::launched_hidden() {
                show_main(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the main window keeps the app alive in the tray, hotkey armed.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            save_settings,
            list_models,
            download_model,
            delete_model,
            hotkey_capture_start,
            hotkey_capture_stop,
            list_inputs,
            dictation_toggle,
            dictation_cancel,
            copy_text,
            delete_history,
            correct_history,
            dictionary_list,
            dictionary_add,
            dictionary_set_enabled,
            dictionary_delete,
            dataset_stats,
            dataset_export,
            dataset_clear,
            dataset_reveal,
            meeting_start,
            meeting_stop,
            list_meetings,
            save_meeting,
            delete_meeting,
            generate_notes,
            llm_models,
            autostart_status,
            autostart_set,
            phone_status,
            phone_new_key,
        ])
        .run(tauri::generate_context!())
        .expect("error while running ZBWhisper");
}
