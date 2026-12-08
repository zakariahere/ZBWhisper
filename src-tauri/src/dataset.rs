//! The training set: each kept dictation is a 16 kHz WAV plus the text it should read as.
//!
//! Nothing is written here unless the user turns "keep my recordings" on. The point is to
//! collect, over time, audio paired with *corrected* text: the material a later fine-tune
//! of the speech model needs, and a fair test set to judge it with.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::audio::TARGET_RATE;
use crate::store;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sample {
    pub id: String,
    pub created_at: String,
    pub audio_ms: u64,
    pub model_id: String,
    /// Exactly what the speech model produced.
    pub raw_text: String,
    /// What it should have produced: after the dictionary, and after any fix by the user.
    pub text: String,
    /// The user edited this one by hand, so its text is trustworthy.
    pub corrected: bool,
    /// The speech model dropped the fillers or a language model reworded it, so the text
    /// may not match the audio word for word.
    pub cleaned: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub samples: usize,
    pub seconds: f64,
    pub corrected: usize,
    pub path: String,
}

fn wav_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.wav"))
}

fn meta_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

pub fn save(dir: &Path, sample: &Sample, audio: &[f32]) -> Result<()> {
    fs::create_dir_all(dir)?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let path = wav_path(dir, &sample.id);
    let mut writer = hound::WavWriter::create(&path, spec).with_context(|| format!("creating {}", path.display()))?;
    for s in audio {
        writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    store::write_json(&meta_path(dir, &sample.id), sample)
}

/// Record that the user corrected a kept dictation.
pub fn correct(dir: &Path, id: &str, text: &str) -> Result<()> {
    let path = meta_path(dir, id);
    let mut sample: Sample = store::read_json(&path);
    if sample.id.is_empty() {
        return Ok(()); // the recording was not kept
    }
    sample.text = text.to_string();
    sample.corrected = true;
    store::write_json(&path, &sample)
}

pub fn delete(dir: &Path, id: &str) {
    let _ = fs::remove_file(wav_path(dir, id));
    let _ = fs::remove_file(meta_path(dir, id));
}

pub fn delete_all(dir: &Path) -> Result<()> {
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::create_dir_all(dir)?;
    Ok(())
}

pub fn list(dir: &Path) -> Vec<Sample> {
    let mut samples: Vec<Sample> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| store::read_json::<Sample>(&e.path()))
        // A sample is only usable with its audio next to it.
        .filter(|s| !s.id.is_empty() && wav_path(dir, &s.id).exists())
        .collect();
    samples.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    samples
}

pub fn stats(dir: &Path) -> Stats {
    let samples = list(dir);
    Stats {
        samples: samples.len(),
        seconds: samples.iter().map(|s| s.audio_ms as f64 / 1000.0).sum(),
        corrected: samples.iter().filter(|s| s.corrected).count(),
        path: dir.display().to_string(),
    }
}

/// Write `manifest.jsonl`, one line per recording, in the layout NVIDIA NeMo trains from.
pub fn export_manifest(dir: &Path) -> Result<PathBuf> {
    let lines: Vec<String> = list(dir)
        .iter()
        .filter(|s| !s.text.trim().is_empty())
        .map(|s| {
            serde_json::json!({
                "audio_filepath": wav_path(dir, &s.id).display().to_string(),
                "duration": s.audio_ms as f64 / 1000.0,
                "text": s.text,
                "corrected": s.corrected,
                "cleaned": s.cleaned,
            })
            .to_string()
        })
        .collect();
    let path = dir.join("manifest.jsonl");
    fs::write(&path, lines.join("\n") + "\n").with_context(|| format!("writing {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zbwhisper-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample(id: &str, text: &str) -> Sample {
        Sample { id: id.into(), created_at: format!("2026-11-27T10:00:0{id}"), audio_ms: 1500, raw_text: text.into(), text: text.into(), ..Default::default() }
    }

    #[test]
    fn keeps_audio_and_text_together_and_tracks_corrections() {
        let dir = scratch("dataset");
        let audio: Vec<f32> = (0..24_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        save(&dir, &sample("1", "Hey it's the carrier."), &audio).unwrap();
        save(&dir, &sample("2", "Second one."), &audio).unwrap();

        // The WAV is what a trainer expects: 16 kHz, mono, 16-bit, every sample there.
        let reader = hound::WavReader::open(wav_path(&dir, "1")).unwrap();
        assert_eq!((reader.spec().sample_rate, reader.spec().channels, reader.spec().bits_per_sample), (16_000, 1, 16));
        assert_eq!(reader.len(), 24_000);

        correct(&dir, "1", "Hey it's Zakaria.").unwrap();
        correct(&dir, "not-kept", "ignored").unwrap();
        let s = stats(&dir);
        assert_eq!((s.samples, s.corrected), (2, 1));
        assert!((s.seconds - 3.0).abs() < 1e-9);

        let manifest = fs::read_to_string(export_manifest(&dir).unwrap()).unwrap();
        let first: serde_json::Value = serde_json::from_str(manifest.lines().next().unwrap()).unwrap();
        assert_eq!(first["text"], "Hey it's Zakaria.");
        assert_eq!(first["duration"], 1.5);
        assert_eq!(first["corrected"], true);
        assert_eq!(manifest.lines().count(), 2);

        delete(&dir, "1");
        assert_eq!(stats(&dir).samples, 1);
        delete_all(&dir).unwrap();
        assert_eq!(stats(&dir).samples, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
