//! Settings, dictation history and meetings — plain JSON files under the app data dir.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub const HISTORY_CAP: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Global shortcut: `Ctrl+Super` (modifiers only) or `Ctrl+Alt+KeyD` (modifiers, then a key code).
    pub hotkey: String,
    /// `hold` (push-to-talk) or `toggle` (press to start, press to stop).
    pub hotkey_mode: String,
    /// `auto`, `en` or `fr`.
    pub language: String,
    pub model_id: String,
    /// Have the speech model leave out fillers, repeats and false starts, if it can.
    pub drop_fillers: bool,
    /// Input device name; `None` follows the Windows default.
    pub input_device: Option<String>,
    pub auto_paste: bool,
    pub restore_clipboard: bool,
    /// Run each dictation through the local LLM to drop fillers and fix punctuation.
    pub cleanup_with_llm: bool,
    /// OpenAI-compatible endpoint (Ollama, llama-server, LM Studio…).
    pub llm_base_url: String,
    pub llm_model: String,
    pub llm_api_key: String,
    /// Meetings also record what the speakers play (WASAPI loopback).
    pub meeting_capture_system: bool,
    /// Keep each dictation's audio with its text, as a training set. Off unless asked for.
    pub keep_audio: bool,
    /// Serve dictation to the phone app over Tailscale. Off unless asked for.
    pub phone_access: bool,
    pub phone_port: u16,
    /// The phone sends this key with every request. Made when phone access is first turned on.
    pub phone_key: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Ctrl+Win, as in Wispr Flow.
            hotkey: "Ctrl+Super".into(),
            hotkey_mode: "hold".into(),
            language: "auto".into(),
            model_id: "cohere-transcribe-2".into(),
            drop_fillers: false,
            input_device: None,
            auto_paste: true,
            restore_clipboard: true,
            cleanup_with_llm: false,
            llm_base_url: "http://localhost:11434/v1".into(),
            llm_model: String::new(),
            llm_api_key: String::new(),
            meeting_capture_system: true,
            keep_audio: false,
            phone_access: false,
            phone_port: 8765,
            phone_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub text: String,
    pub created_at: String,
    /// Length of the recording.
    pub audio_ms: u64,
    /// How long the model took.
    pub transcribe_ms: u64,
    pub model_id: String,
    pub words: usize,
    /// What the speech model produced, before the dictionary and any cleanup.
    #[serde(default)]
    pub raw_text: String,
    /// The user fixed this text by hand.
    #[serde(default)]
    pub corrected: bool,
    /// The recording was kept in the training set.
    #[serde(default)]
    pub has_audio: bool,
    /// `phone` for a dictation sent by the phone app; empty for one made on this PC.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Meeting {
    pub id: String,
    pub title: String,
    pub started_at: String,
    pub duration_secs: u64,
    pub segments: Vec<Segment>,
    /// Markdown notes written by the local LLM (or by hand).
    pub notes: String,
    pub model_id: String,
    /// `recording`, `transcribing` or `done`.
    pub state: String,
}

impl Default for Meeting {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            started_at: String::new(),
            duration_secs: 0,
            segments: Vec::new(),
            notes: String::new(),
            model_id: String::new(),
            state: "done".into(),
        }
    }
}

impl Meeting {
    pub fn transcript(&self) -> String {
        self.segments
            .iter()
            .map(|s| s.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Where everything lives on disk.
#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join("models"))?;
        fs::create_dir_all(root.join("meetings"))?;
        fs::create_dir_all(root.join("dataset"))?;
        Ok(Self { root })
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn history(&self) -> PathBuf {
        self.root.join("history.json")
    }
    pub fn dictionary(&self) -> PathBuf {
        self.root.join("dictionary.json")
    }
    pub fn dataset(&self) -> PathBuf {
        self.root.join("dataset")
    }
    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }
    pub fn meeting(&self, id: &str) -> PathBuf {
        self.root.join("meetings").join(format!("{id}.json"))
    }
    pub fn meetings_dir(&self) -> PathBuf {
        self.root.join("meetings")
    }
}

pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Write through a temp file so a crash mid-write never leaves half a JSON behind.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)
        .with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

pub fn list_meetings(paths: &Paths) -> Vec<Meeting> {
    let mut out: Vec<Meeting> = fs::read_dir(paths.meetings_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            fs::read_to_string(e.path())
                .ok()
                .and_then(|s| serde_json::from_str::<Meeting>(&s).ok())
        })
        .filter(|m| !m.id.is_empty())
        .collect();
    out.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    out
}

pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}
