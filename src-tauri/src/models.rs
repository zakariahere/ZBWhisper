//! The speech-model catalog and its downloader.
//!
//! Models are ONNX or GGUF files fetched from Hugging Face into `<data>/models/<id>/`.
//! A `.complete` marker is written last, so a half-finished download never looks installed.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use futures_util::StreamExt;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    Parakeet,
    Cohere,
    /// Cohere Transcribe 2: one GGUF file run by transcribe.cpp, not ONNX Runtime.
    Cohere2,
}

pub struct ModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub maker: &'static str,
    pub tagline: &'static str,
    pub description: &'static str,
    pub license: &'static str,
    pub engine: EngineKind,
    /// Detects the spoken language by itself.
    pub auto_language: bool,
    /// Can leave out fillers, repeats and false starts by itself (a "clean" transcript).
    pub can_drop_fillers: bool,
    pub repo: &'static str,
    /// (file name, size in bytes)
    pub files: &'static [(&'static str, u64)],
}

/// The first entry is the default of a fresh install (`Settings::default`).
pub const CATALOG: &[ModelSpec] = &[
    ModelSpec {
        id: "cohere-transcribe-2",
        name: "Cohere Transcribe 2",
        maker: "Cohere",
        tagline: "Most accurate · detects the language by itself",
        description: "The December 2026 2B-parameter encoder-decoder. About a quarter fewer English \
                      errors than the first Cohere Transcribe, and it stays quiet on silence. \
                      Slower than Parakeet.",
        license: "Apache-2.0",
        engine: EngineKind::Cohere2,
        auto_language: true,
        can_drop_fillers: true,
        repo: "handy-computer/cohere-transcribe-2.0-gguf",
        files: &[("cohere-transcribe-2.0-Q4_K_M.gguf", 1_404_711_296)],
    },
    ModelSpec {
        id: "parakeet-v3",
        name: "Parakeet TDT 0.6B v3",
        maker: "NVIDIA",
        tagline: "Fast · detects English and French by itself",
        description: "A 600M-parameter transducer covering 25 European languages. Punctuation and \
                      capitals come built in, and it runs many times faster than real time on CPU.",
        license: "CC-BY-4.0",
        engine: EngineKind::Parakeet,
        auto_language: true,
        can_drop_fillers: false,
        repo: "istupakov/parakeet-tdt-0.6b-v3-onnx",
        files: &[
            ("encoder-model.int8.onnx", 652_183_999),
            ("decoder_joint-model.int8.onnx", 18_202_004),
            ("nemo128.onnx", 139_764),
            ("vocab.txt", 93_939),
        ],
    },
    ModelSpec {
        id: "cohere-transcribe",
        name: "Cohere Transcribe",
        maker: "Cohere",
        tagline: "First generation · needs a fixed language",
        description: "The March 2026 2B-parameter encoder-decoder. Slower than Parakeet, and it \
                      cannot guess the language: pick EN or FR.",
        license: "Apache-2.0",
        engine: EngineKind::Cohere,
        auto_language: false,
        can_drop_fillers: false,
        repo: "cstr/cohere-transcribe-onnx-int4",
        files: &[
            ("cohere-encoder.int4.onnx", 6_153_388),
            ("cohere-encoder.int4.onnx.data", 1_844_879_360),
            ("cohere-decoder.int4.onnx", 371_849),
            ("cohere-decoder.int4.onnx.data", 143_245_312),
            ("tokens.txt", 207_437),
        ],
    },
];

pub fn spec(id: &str) -> Option<&'static ModelSpec> {
    CATALOG.iter().find(|m| m.id == id)
}

impl ModelSpec {
    pub fn dir(&self, models_root: &Path) -> PathBuf {
        models_root.join(self.id)
    }
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|(_, size)| size).sum()
    }
    pub fn is_installed(&self, models_root: &Path) -> bool {
        self.dir(models_root).join(".complete").exists()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub maker: String,
    pub tagline: String,
    pub description: String,
    pub license: String,
    pub auto_language: bool,
    pub can_drop_fillers: bool,
    pub total_bytes: u64,
    pub installed: bool,
}

pub fn list(models_root: &Path) -> Vec<ModelInfo> {
    CATALOG
        .iter()
        .map(|m| ModelInfo {
            id: m.id.into(),
            name: m.name.into(),
            maker: m.maker.into(),
            tagline: m.tagline.into(),
            description: m.description.into(),
            license: m.license.into(),
            auto_language: m.auto_language,
            can_drop_fillers: m.can_drop_fillers,
            total_bytes: m.total_bytes(),
            installed: m.is_installed(models_root),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub id: String,
    pub downloaded: u64,
    pub total: u64,
    pub file: String,
}

/// Download every file of a model, resuming past files that are already complete.
pub async fn download(
    spec: &'static ModelSpec,
    models_root: &Path,
    on_progress: impl Fn(Progress),
) -> Result<()> {
    let dir = spec.dir(models_root);
    fs::create_dir_all(&dir)?;
    let client = reqwest::Client::builder()
        .user_agent("zbwhisper")
        .connect_timeout(Duration::from_secs(20))
        .build()?;

    let total = spec.total_bytes();
    let mut done: u64 = 0;

    for (name, expected) in spec.files {
        let target = dir.join(name);
        if fs::metadata(&target).map(|m| m.len() == *expected).unwrap_or(false) {
            done += expected;
            continue;
        }

        let url = format!("https://huggingface.co/{}/resolve/main/{}", spec.repo, name);
        let resp = client
            .get(&url)
            .send()
            .await
            .with_context(|| format!("requesting {name}"))?
            .error_for_status()
            .with_context(|| format!("downloading {name}"))?;

        let part = dir.join(format!("{name}.part"));
        let mut file = fs::File::create(&part)?;
        let mut stream = resp.bytes_stream();
        let mut file_bytes: u64 = 0;
        let mut last_tick = Instant::now();

        while let Some(chunk) = stream.next().await {
            let chunk = chunk.with_context(|| format!("network dropped while fetching {name}"))?;
            file.write_all(&chunk)?;
            file_bytes += chunk.len() as u64;
            if last_tick.elapsed() > Duration::from_millis(200) {
                last_tick = Instant::now();
                on_progress(Progress {
                    id: spec.id.into(),
                    downloaded: done + file_bytes,
                    total,
                    file: (*name).into(),
                });
            }
        }
        file.flush()?;
        drop(file);

        if file_bytes != *expected {
            let _ = fs::remove_file(&part);
            return Err(anyhow!(
                "{name} arrived as {file_bytes} bytes, expected {expected} — try again"
            ));
        }
        fs::rename(&part, &target)?;
        done += expected;
        on_progress(Progress { id: spec.id.into(), downloaded: done, total, file: (*name).into() });
    }

    fs::write(dir.join(".complete"), b"ok")?;
    Ok(())
}

pub fn delete(spec: &ModelSpec, models_root: &Path) -> Result<()> {
    let dir = spec.dir(models_root);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_pick_the_first_catalog_model() {
        assert_eq!(crate::store::Settings::default().model_id, CATALOG[0].id);
    }

    /// The engine only passes the transcript style to transcribe.cpp, so a model on
    /// another runtime that claimed the feature would show a switch that does nothing.
    #[test]
    fn only_transcribe_cpp_models_claim_to_drop_fillers() {
        for m in CATALOG {
            assert!(!m.can_drop_fillers || m.engine == EngineKind::Cohere2, "{}", m.id);
        }
    }
}
