//! A minimal client for any OpenAI-compatible chat endpoint (Ollama, llama-server, LM Studio).

use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};

use crate::store::Settings;

fn client(timeout_secs: u64) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(timeout_secs))
        .build()?)
}

fn base(settings: &Settings) -> String {
    settings.llm_base_url.trim().trim_end_matches('/').to_string()
}

/// Model ids the endpoint offers.
pub async fn list_models(settings: &Settings) -> Result<Vec<String>> {
    let mut req = client(8)?.get(format!("{}/models", base(settings)));
    if !settings.llm_api_key.is_empty() {
        req = req.bearer_auth(&settings.llm_api_key);
    }
    let body: Value = req
        .send()
        .await
        .with_context(|| format!("nothing is answering at {}", base(settings)))?
        .error_for_status()?
        .json()
        .await?;
    Ok(body["data"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect())
        .unwrap_or_default())
}

pub async fn chat(settings: &Settings, system: &str, user: &str, timeout_secs: u64) -> Result<String> {
    if settings.llm_model.trim().is_empty() {
        return Err(anyhow!("no language model selected — choose one in Settings"));
    }
    let mut req = client(timeout_secs)?
        .post(format!("{}/chat/completions", base(settings)))
        .json(&json!({
            "model": settings.llm_model.trim(),
            "temperature": 0.2,
            "stream": false,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user },
            ],
        }));
    if !settings.llm_api_key.is_empty() {
        req = req.bearer_auth(&settings.llm_api_key);
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("nothing is answering at {}", base(settings)))?;
    let status = resp.status();
    let body: Value = resp.json().await.context("the language model sent an unreadable reply")?;
    if !status.is_success() {
        let msg = body["error"]["message"].as_str().unwrap_or("request rejected");
        return Err(anyhow!("language model error ({status}): {msg}"));
    }
    let text = body["choices"][0]["message"]["content"].as_str().unwrap_or("").trim();
    if text.is_empty() {
        return Err(anyhow!("the language model returned an empty reply"));
    }
    Ok(strip_reasoning(text))
}

/// Reasoning models wrap their scratchpad in <think> tags; only the answer is wanted.
fn strip_reasoning(text: &str) -> String {
    match text.rfind("</think>") {
        Some(i) => text[i + "</think>".len()..].trim().to_string(),
        None => text.to_string(),
    }
}

const CLEANUP_SYSTEM: &str = "You clean up dictated text. Remove filler words (um, uh, euh, \
ben, du coup when empty), false starts and repetitions; fix punctuation and capitalisation. Keep \
the speaker's language (English or French), wording and meaning — never translate, never add, \
never answer questions in the text. Reply with the cleaned text only.";

const NOTES_SYSTEM: &str = "You write meeting notes from a raw transcript. The transcript is \
machine-made, has no speaker labels and may mix English and French. Write in the language most \
of the meeting was held in. Use only what the transcript says; if something is unclear, leave it \
out rather than guess. Reply in Markdown with exactly these sections:\n\n\
## Summary\nThree to five sentences.\n\n\
## Key points\nBullets.\n\n\
## Decisions\nBullets, or \"None recorded.\"\n\n\
## Action items\nBullets as \"- [ ] owner — task\" (owner only if named), or \"None recorded.\"";

/// Names and terms from the personal dictionary, as an instruction to keep them as written.
fn spelling_note(vocabulary: &[String]) -> String {
    if vocabulary.is_empty() {
        String::new()
    } else {
        format!("\n\nSpell these names and terms exactly as given: {}.", vocabulary.join(", "))
    }
}

pub fn cleanup_system(vocabulary: &[String]) -> String {
    format!("{CLEANUP_SYSTEM}{}", spelling_note(vocabulary))
}

pub fn notes_system(vocabulary: &[String]) -> String {
    format!("{NOTES_SYSTEM}{}", spelling_note(vocabulary))
}

#[cfg(test)]
mod tests {
    use super::strip_reasoning;

    #[test]
    fn drops_think_blocks() {
        assert_eq!(strip_reasoning("<think>hmm</think>\n\nHello."), "Hello.");
        assert_eq!(strip_reasoning("Hello."), "Hello.");
    }
}
