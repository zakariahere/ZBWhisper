//! The loaded speech model. One trait object, whichever engine is behind it.

use std::path::Path;
use std::sync::Once;
use std::time::Instant;

use anyhow::{anyhow, Result};
use transcribe_cpp::{Model, RunOptions, Session, TimestampKind, TranscriptStyle};
use transcribe_rs::onnx::cohere::CohereModel;
use transcribe_rs::onnx::parakeet::ParakeetModel;
use transcribe_rs::onnx::Quantization;
use transcribe_rs::transcriber::{EnergyAdaptiveChunked, EnergyAdaptiveConfig, Transcriber};
use transcribe_rs::{SpeechModel, TranscribeOptions};

use crate::audio::{rms, TARGET_RATE};
use crate::models::{EngineKind, ModelSpec};

/// Recordings longer than this are split at quiet points and transcribed piece by piece.
const SINGLE_PASS_SECS: usize = 28;
/// Below this overall level the recording is treated as silence and not sent to the model:
/// encoder-decoder models happily invent a sentence out of room noise.
const SILENCE_RMS: f32 = 0.0015;

pub struct Engine {
    pub model_id: String,
    backend: Backend,
}

/// The two inference runtimes behind the catalog.
enum Backend {
    /// ONNX Runtime through transcribe-rs.
    Onnx {
        model: Box<dyn SpeechModel>,
        /// The model cannot detect the language and needs one named.
        fixed_language: bool,
    },
    /// ggml through transcribe.cpp. The session keeps its model alive.
    Ggml(Session),
}

impl Engine {
    pub fn load(spec: &ModelSpec, models_root: &Path) -> Result<Self> {
        let dir = spec.dir(models_root);
        if !spec.is_installed(models_root) {
            return Err(anyhow!("{} is not downloaded yet", spec.name));
        }
        let started = Instant::now();
        let failed = |e: &dyn std::fmt::Display| anyhow!("loading {}: {e}", spec.name);
        let backend = match spec.engine {
            EngineKind::Parakeet => Backend::Onnx {
                model: Box::new(
                    ParakeetModel::load(&dir, &Quantization::Int8).map_err(|e| failed(&e))?,
                ),
                fixed_language: false,
            },
            EngineKind::Cohere => Backend::Onnx {
                model: Box::new(
                    CohereModel::load(&dir, &Quantization::Int4).map_err(|e| failed(&e))?,
                ),
                fixed_language: true,
            },
            EngineKind::Cohere2 => {
                // Without this the native library writes its own lines to stderr.
                static NATIVE_LOG: Once = Once::new();
                NATIVE_LOG.call_once(transcribe_cpp::init_logging);
                let (file, _) = spec.files[0];
                let model = Model::load(dir.join(file)).map_err(|e| failed(&e))?;
                Backend::Ggml(model.session().map_err(|e| failed(&e))?)
            }
        };
        log::info!("loaded {} in {:?}", spec.id, started.elapsed());
        Ok(Self { model_id: spec.id.into(), backend })
    }

    /// Transcribe 16 kHz mono audio. `language` is `auto`, `en` or `fr`. `drop_fillers`
    /// asks for a transcript without fillers and false starts; only models whose spec
    /// says `can_drop_fillers` act on it.
    pub fn transcribe(&mut self, samples: &[f32], language: &str, drop_fillers: bool) -> Result<String> {
        if samples.len() < TARGET_RATE as usize / 4 || rms(samples) < SILENCE_RMS {
            return Ok(String::new());
        }

        let text = match &mut self.backend {
            Backend::Onnx { model, fixed_language } => {
                let options = TranscribeOptions {
                    language: match (*fixed_language, language) {
                        // Parakeet detects the language itself and ignores hints.
                        (false, _) => None,
                        // The first Cohere cannot detect: an unset language means English.
                        (true, "auto") => Some("en".into()),
                        (true, lang) => Some(lang.into()),
                    },
                    ..Default::default()
                };

                if samples.len() <= SINGLE_PASS_SECS * TARGET_RATE as usize {
                    model.transcribe(samples, &options)
                } else {
                    let config = EnergyAdaptiveConfig {
                        target_chunk_secs: 24.0,
                        search_window_secs: 4.0,
                        padding_secs: 0.25,
                        min_chunk_secs: 1.0,
                        ..Default::default()
                    };
                    EnergyAdaptiveChunked::new(config, options).transcribe(model.as_mut(), samples)
                }
                .map_err(|e| anyhow!("transcription failed: {e}"))?
                .text
            }
            // transcribe.cpp splits audio over 35 s at quiet points by itself.
            Backend::Ggml(session) => {
                let options = RunOptions {
                    // Word timing runs two extra heads the app has no use for.
                    timestamps: TimestampKind::None,
                    language: (language != "auto").then(|| language.to_string()),
                    transcript_style: if drop_fillers {
                        TranscriptStyle::Clean
                    } else {
                        TranscriptStyle::Default
                    },
                    ..Default::default()
                };
                match session.run(samples, &options) {
                    Ok(transcript) => transcript.text,
                    // A decode cut short at the token budget still carries what it got.
                    Err(e) => match e.partial().filter(|p| !p.text.trim().is_empty()) {
                        Some(partial) => {
                            log::warn!("transcript may be incomplete: {e}");
                            partial.text.clone()
                        }
                        None => return Err(anyhow!("transcription failed: {e}")),
                    },
                }
            }
        };

        Ok(tidy(&text))
    }
}

/// Collapse whitespace and drop the space models sometimes leave before punctuation.
pub fn tidy(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(joined.len());
    for ch in joined.chars() {
        if matches!(ch, '.' | ',') && out.ends_with(' ') {
            out.pop();
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// End-to-end check against a real model and real recordings. Not part of the normal
    /// test run because it needs the model on disk (and downloads it if missing):
    ///
    ///   ZB_MODELS=<models dir> ZB_WAVS="a.wav;b.wav" cargo test smoke -- --ignored --nocapture
    ///
    /// The WAVs must be 16 kHz mono 16-bit. `ZB_MODEL` picks the model (default cohere-transcribe-2),
    /// `ZB_LANG` the language (default auto), `ZB_CLEAN=1` asks for a transcript without fillers.
    #[test]
    #[ignore]
    fn smoke() {
        let root = std::path::PathBuf::from(std::env::var("ZB_MODELS").expect("set ZB_MODELS"));
        let id = std::env::var("ZB_MODEL").unwrap_or_else(|_| "cohere-transcribe-2".into());
        let lang = std::env::var("ZB_LANG").unwrap_or_else(|_| "auto".into());
        let clean = std::env::var("ZB_CLEAN").is_ok_and(|v| v == "1");
        let spec = crate::models::spec(&id).expect("known model id");

        if !spec.is_installed(&root) {
            let last = std::sync::atomic::AtomicU64::new(0);
            tauri::async_runtime::block_on(crate::models::download(spec, &root, |p| {
                let pct = p.downloaded * 100 / p.total;
                if pct / 10 > last.swap(pct, std::sync::atomic::Ordering::Relaxed) / 10 {
                    println!("download {pct}% ({})", p.file);
                }
            }))
            .expect("model download");
        }

        let started = Instant::now();
        let mut engine = Engine::load(spec, &root).expect("model loads");
        println!("loaded {id} in {:.2?}", started.elapsed());

        for wav in std::env::var("ZB_WAVS").expect("set ZB_WAVS").split(';') {
            let samples = transcribe_rs::audio::read_wav_samples(Path::new(wav)).expect("readable wav");
            let secs = samples.len() as f32 / TARGET_RATE as f32;
            let started = Instant::now();
            let text = engine.transcribe(&samples, &lang, clean).expect("transcribes");
            let took = started.elapsed().as_secs_f32();
            println!("\n{wav}\n  {secs:.1}s audio in {took:.2}s ({:.0}x real time)\n  → {text}", secs / took);
            assert!(!text.is_empty(), "no text for {wav}");
        }
    }

    #[test]
    fn tidy_normalises_spacing() {
        assert_eq!(tidy("  Bonjour   tout le monde .  "), "Bonjour tout le monde.");
        assert_eq!(tidy("one , two\nthree"), "one, two three");
        // French keeps its space before ? ! : ; — only . and , are pulled in.
        assert_eq!(tidy("Ça va ?"), "Ça va ?");
    }
}
