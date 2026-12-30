//! The models an API really offers, asked from the provider itself, so the list never gets old.

use crate::byok::{RequestOptions, is_on_this_computer, openai_key, opendive_user_agent, with_bearer};
use crate::types::ModelInfo;
use anyhow::{Result, anyhow};
use opendive_core::{ByokConfig, ProviderKind};
use serde_json::Value;
use std::time::Duration;

/// Models for other work than reading a request and answering in text.
const OTHER_WORK: &[&str] = &[
    "embed", "whisper", "tts", "transcribe", "translate", "moderation", "image", "dall-e", "sora", "veo", "imagen", "lyria", "audio", "speech", "realtime",
    "-live", "rerank", "guard", "instruct-0914", "davinci", "babbage", "cyber", "rosalind", "robotics", "deep-research", "search-api", "aqa", "banana", "omni-moderation",
];

fn answers_in_text(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    !OTHER_WORK.iter().any(|other| id.contains(other))
}

/// A dated copy of a model that is in the list anyway, such as `gpt-6-luna-2026-09-01`.
fn is_dated_copy(id: &str, all: &[&str]) -> bool {
    all.iter().any(|other| id.strip_prefix(other).and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|date| date.len() >= 8 && date.chars().all(|c| c.is_ascii_digit() || c == '-')))
}

/// The version in a name, for the newest first: `gemini-3.8-flash` is 3.8.
fn version(id: &str) -> f32 {
    id.split(['-', '/', ':']).find_map(|part| part.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse::<f32>().ok().filter(|v| *v < 100.)).unwrap_or(0.)
}

pub(crate) fn read_list(kind: &ProviderKind, json: &Value) -> Vec<ModelInfo> {
    let list = json[if *kind == ProviderKind::GeminiByok { "models" } else { "data" }].as_array().cloned().unwrap_or_default();
    let mut found: Vec<(String, String, i64)> = list.iter().filter_map(|m| {
        let id = match kind {
            ProviderKind::GeminiByok => {
                let can = |what: &str| m["supportedGenerationMethods"].as_array().is_some_and(|all| all.iter().any(|c| c == what));
                let id = m["name"].as_str()?.trim_start_matches("models/");
                if !can("generateContent") && !(can("bidiGenerateContent") && crate::gemini_live::is_live_model(id)) { return None; }
                id
            }
            _ => m["id"].as_str()?,
        };
        let name = m["displayName"].as_str().or(m["display_name"].as_str()).or(m["name"].as_str().filter(|n| !n.starts_with("models/"))).unwrap_or(id);
        (answers_in_text(id) || crate::gemini_live::is_live_model(id)).then(|| (id.to_string(), name.to_string(), m["created"].as_i64().unwrap_or(0)))
    }).collect();
    let ids: Vec<String> = found.iter().map(|f| f.0.clone()).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    found.retain(|(id, ..)| !is_dated_copy(id, &ids));
    match kind {
        // Anthropic sends the newest first.
        ProviderKind::AnthropicByok => {}
        ProviderKind::GeminiByok => found.sort_by(|a, b| version(&b.0).total_cmp(&version(&a.0))),
        _ => found.sort_by_key(|f| std::cmp::Reverse(f.2)),
    }
    found.into_iter().map(|(id, name, _)| ModelInfo { id, name, description: String::new(), supported_efforts: Vec::new() }).collect()
}

/// Asks the provider for its models. The key goes only to the address the user chose.
pub async fn list_models(kind: &ProviderKind, byok: &ByokConfig) -> Result<Vec<ModelInfo>> {
    let options = RequestOptions::parse(byok)?;
    let or = |own: &str, usual: &str| if own.trim().is_empty() { usual.to_string() } else { own.trim().trim_end_matches('/').to_string() };
    let http = reqwest::Client::builder().timeout(Duration::from_secs(15)).build()?;
    let request = match kind {
        ProviderKind::OpenAiByok => {
            let base = or(&byok.openai_base_url, "https://api.openai.com/v1");
            let key = openai_key(byok)?;
            if key.is_empty() && !is_on_this_computer(&base) { return Err(anyhow!("no key yet")); }
            with_bearer(http.get(format!("{base}/models")), key).header("User-Agent", opendive_user_agent())
        }
        ProviderKind::AnthropicByok if !byok.anthropic_api_key.trim().is_empty() => {
            let base = or(&byok.anthropic_base_url, "https://api.anthropic.com");
            http.get(format!("{}/v1/models?limit=100", base.trim_end_matches("/v1"))).header("x-api-key", byok.anthropic_api_key.trim())
                .header("anthropic-version", "2023-06-01")
        }
        ProviderKind::GeminiByok if !byok.gemini_api_key.trim().is_empty() => {
            let base = or(&byok.gemini_base_url, "https://generativelanguage.googleapis.com");
            http.get(format!("{base}/v1beta/models?pageSize=1000")).header("x-goog-api-key", byok.gemini_api_key.trim())
        }
        _ => return Err(anyhow!("no key yet")),
    };
    let reply = request.headers(options.headers()).send().await?;
    anyhow::ensure!(reply.status().is_success(), "HTTP {}", reply.status().as_u16());
    let models = read_list(kind, &reply.json().await?);
    anyhow::ensure!(!models.is_empty(), "the list is empty");
    Ok(models)
}

/// Model programs on this computer that OpenDive knows, by their usual address.
const LOCAL: [(&str, &str); 2] = [("Ollama", "http://127.0.0.1:11434/v1"), ("LM Studio", "http://127.0.0.1:1234/v1")];

/// The first of them that is running and has a model: its name and address.
pub async fn local_server() -> Option<(&'static str, &'static str)> {
    let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_millis(800)).build().ok()?;
    for (name, base) in LOCAL {
        if has_models(&http, base).await { return Some((name, base)); }
    }
    None
}

async fn has_models(http: &reqwest::Client, base: &str) -> bool {
    let Ok(reply) = http.get(format!("{base}/models")).send().await else { return false };
    reply.json().await.is_ok_and(|list| !read_list(&ProviderKind::OpenAiByok, &list).is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ids(kind: ProviderKind, json: Value) -> Vec<String> {
        read_list(&kind, &json).into_iter().map(|m| m.id).collect()
    }

    #[test]
    fn keeps_the_models_that_can_do_tasks_newest_first() {
        let openai = json!({"data": [
            {"id": "gpt-6-luna", "created": 10}, {"id": "gpt-6.3-astra", "created": 30}, {"id": "gpt-6.3-astra-2026-12-01", "created": 31},
            {"id": "gpt-realtime-2.1", "created": 40}, {"id": "text-embedding-3-small", "created": 1}, {"id": "gpt-image-2.6-flare", "created": 41}]});
        assert_eq!(ids(ProviderKind::OpenAiByok, openai), ["gpt-6.3-astra", "gpt-6-luna"]);
        let gemini = json!({"models": [
            {"name": "models/gemini-3.5-flash-lite", "displayName": "Gemini 3.5 Flash-Lite", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/gemini-3.8-live", "supportedGenerationMethods": ["bidiGenerateContent"]},
            {"name": "models/gemini-4-argon", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/gemini-embedding-2", "supportedGenerationMethods": ["embedContent"]}]});
        assert_eq!(ids(ProviderKind::GeminiByok, gemini), ["gemini-4-argon", "gemini-3.8-live", "gemini-3.5-flash-lite"]);
        let anthropic = json!({"data": [{"id": "claude-opus-5-6", "display_name": "Claude Opus 5.6"}]});
        assert_eq!(read_list(&ProviderKind::AnthropicByok, &anthropic)[0].name, "Claude Opus 5.6");
        assert_eq!(ids(ProviderKind::OpenAiByok, json!({"data": [{"id": "qwen3-vl:8b"}, {"id": "nomic-embed-text"}]})), ["qwen3-vl:8b"]);
    }
}
