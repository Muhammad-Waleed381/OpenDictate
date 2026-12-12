use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PolishProvider {
    #[default]
    Off,
    Groq,
    /// An OpenAI-compatible server such as Ollama, LM Studio or llama.cpp.
    LocalServer,
    /// A model from the Models tab, run by `crate::llm`.
    BuiltIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PolishMode {
    #[default]
    Clean,
    Bullets,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PolishConfig {
    pub provider: PolishProvider,
    pub mode: PolishMode,
    pub groq_api_key: Option<String>,
    pub groq_model: Option<String>,
    pub local_url: Option<String>,
    pub local_model: Option<String>,
    /// The catalog id of the built-in model.
    pub builtin_model: Option<String>,
}

const GROQ_API_URL: &str = "https://api.groq.com/openai/v1/chat/completions";
const DEFAULT_GROQ_MODEL: &str = "llama-3.1-8b-instant";

const SYSTEM_PROMPT_CLEAN: &str = "You are an ultra-fast voice dictation polisher. \
Clean up verbal filler words (um, uh, like, you know, ah), false starts, stutters, and fix punctuation/capitalization. \
Preserve the speaker's exact meaning and phrasing as closely as possible. \
Output ONLY the clean polished text without quotes, explanations, preambles, or conversational replies.";

const SYSTEM_PROMPT_BULLETS: &str = "You are an executive voice dictation assistant. \
Transform the following spoken stream of consciousness into crisp, concise markdown bullet points. \
Output ONLY the markdown bullet list, without quotes, explanations, or introductory text.";

/// Applies AI Voice Polish to transcribed text according to the given configuration.
pub fn polish_text(text: &str, config: &PolishConfig) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || config.provider == PolishProvider::Off {
        return Ok(text.to_string());
    }

    match config.provider {
        PolishProvider::Off => Ok(text.to_string()),
        // The request payload is trimmed, but the fallback keeps the original
        // text: a failed or incomplete polish must be a no-op on the complete
        // transcript, including its leading/trailing whitespace.
        PolishProvider::Groq => polish_with_groq(trimmed, text, config),
        PolishProvider::LocalServer => polish_with_local_server(trimmed, text, config),
        PolishProvider::BuiltIn => polish_with_builtin(trimmed, text, config),
    }
}

/// Calls Groq's high-speed LPU API to polish text.
fn polish_with_groq(payload: &str, original: &str, config: &PolishConfig) -> Result<String> {
    let api_key = config
        .groq_api_key
        .as_ref()
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| CoreError::Transcription("Groq API key is missing or empty".to_string()))?;
    let request = ChatRequest {
        name: "Groq",
        url: GROQ_API_URL.to_string(),
        api_key: Some(api_key.trim()),
        model: config.groq_model.as_deref().unwrap_or(DEFAULT_GROQ_MODEL),
        // Generous: Groq completions with up to 1024 output tokens regularly
        // exceed 4 s under load, and every timeout skips the polish.
        timeout: Duration::from_secs(15),
    };
    request.complete(payload, original, config.mode)
}

fn polish_with_local_server(
    payload: &str,
    original: &str,
    config: &PolishConfig,
) -> Result<String> {
    let setting = |value: &Option<String>, what: &str| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .ok_or_else(|| CoreError::Transcription(format!("no local polish {what} is set")))
    };
    let url = setting(&config.local_url, "server address")?;
    let model = setting(&config.local_model, "model")?;
    let request = ChatRequest {
        name: "Local server",
        url: chat_completions_url(&url),
        api_key: None,
        model: &model,
        // The first request may have to load the model into memory.
        timeout: Duration::from_secs(60),
    };
    request.complete(payload, original, config.mode)
}

fn polish_with_builtin(payload: &str, original: &str, config: &PolishConfig) -> Result<String> {
    let model = config
        .builtin_model
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(crate::stt::models::DEFAULT_POLISH_MODEL_ID);
    let endpoint = crate::llm::endpoint(model)?;
    let request = ChatRequest {
        name: "Built-in model",
        url: chat_completions_url(&endpoint.url),
        api_key: Some(&endpoint.api_key),
        model,
        // A CPU may need a while for a long dictation, and the model loads
        // again after the server has slept.
        timeout: Duration::from_secs(60),
    };
    request.complete(payload, original, config.mode)
}

/// Accepts a base URL (`http://localhost:11434/v1`) or the full endpoint.
fn chat_completions_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/chat/completions") {
        base.to_string()
    } else {
        format!("{base}/chat/completions")
    }
}

struct ChatRequest<'a> {
    name: &'a str,
    url: String,
    api_key: Option<&'a str>,
    model: &'a str,
    timeout: Duration,
}

impl ChatRequest<'_> {
    fn complete(&self, payload: &str, original: &str, mode: PolishMode) -> Result<String> {
        let name = self.name;
        let system_prompt = match mode {
            PolishMode::Clean => SYSTEM_PROMPT_CLEAN,
            PolishMode::Bullets => SYSTEM_PROMPT_BULLETS,
        };
        let body = json!({
            "model": self.model,
            "temperature": 0.2,
            "max_tokens": 1024,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": payload }
            ]
        });

        // `http_status_as_error(false)` keeps non-2xx responses as responses
        // so the server's own error body can be surfaced to the user.
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(self.timeout))
            .http_status_as_error(false)
            .build()
            .new_agent();

        let mut post = agent
            .post(&self.url)
            .header("Content-Type", "application/json");
        if let Some(key) = self.api_key {
            post = post.header("Authorization", &format!("Bearer {key}"));
        }
        let resp = post.send_json(&body).map_err(|e| {
            log::warn!("{name} request failed: {e}");
            CoreError::Transcription(format!("{name} error: {e}"))
        })?;

        let status = resp.status();
        let raw = resp
            .into_body()
            .read_to_string()
            .map_err(|e| CoreError::Transcription(format!("invalid {name} response: {e}")))?;
        if !status.is_success() {
            // Forward the server's message (invalid key, unknown model, ...)
            // so the user sees something actionable.
            let detail = raw.trim();
            log::warn!("{name} returned {status}: {detail}");
            return Err(CoreError::Transcription(if detail.is_empty() {
                format!("{name} error: http status {status}")
            } else {
                format!("{name} error: http status {status}: {detail}")
            }));
        }

        let parsed: ChatResponse = serde_json::from_str(&raw)
            .map_err(|e| CoreError::Transcription(format!("invalid {name} response: {e}")))?;
        let output = completed_polish_output(parsed, original)?;
        if mode == PolishMode::Clean && !keeps_the_words(payload, &output) {
            log::warn!("discarding polish that does not keep the dictated words: {output:?}");
            return Ok(original.to_string());
        }
        Ok(output)
    }
}

/// A cleaned-up dictation keeps most of the speaker's words. Small models
/// sometimes answer the dictation or comment on it instead; such a reply
/// shares few words with it, or runs much longer. Text without spaces
/// between words (Chinese, Japanese) is not checked.
fn keeps_the_words(dictated: &str, polished: &str) -> bool {
    fn words(text: &str) -> Vec<String> {
        text.split_whitespace()
            .map(|w| {
                w.chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect::<String>()
            })
            .filter(|w| !w.is_empty())
            .collect()
    }
    let dictated = words(dictated);
    if dictated.len() < 4 {
        return true;
    }
    let polished = words(polished);
    if polished.len() > dictated.len() * 2 + 10 {
        return false;
    }
    let known: std::collections::HashSet<&str> = dictated.iter().map(String::as_str).collect();
    let kept = polished.iter().filter(|w| known.contains(w.as_str())).count();
    kept * 2 >= polished.len()
}

/// Reasoning models served locally put their thinking before the answer.
fn strip_reasoning(content: &str) -> &str {
    let content = content.trim();
    match content.strip_prefix("<think>") {
        Some(rest) => rest
            .split_once("</think>")
            .map_or("", |(_, answer)| answer.trim()),
        None => content,
    }
}

#[derive(Deserialize)]
struct ChatMessage {
    content: String,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessage,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Option<Vec<ChatChoice>>,
}

/// Finish reasons that mean the provider stopped normally and the response is
/// complete. `length` and `content_filter` mean it was cut short.
const COMPLETE_FINISH_REASONS: [&str; 3] = ["stop", "eos", "stop_sequence"];

fn completed_polish_output(parsed: ChatResponse, text: &str) -> Result<String> {
    if let Some(choices) = parsed.choices {
        if let Some(first) = choices.into_iter().next() {
            let output = strip_reasoning(&first.message.content).to_string();
            let complete = first
                .finish_reason
                .as_deref()
                .is_some_and(|reason| COMPLETE_FINISH_REASONS.contains(&reason));
            if complete && !output.is_empty() {
                return Ok(output);
            }
            if let Some(reason) = first.finish_reason.as_deref() {
                if !COMPLETE_FINISH_REASONS.contains(&reason) {
                    log::warn!("discarding incomplete polish (finish_reason={reason})");
                }
            } else {
                log::warn!("discarding polish without a completion marker");
            }
        }
    }

    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_polish_preserves_complete_original() {
        for reason in [Some("length"), Some("content_filter"), None] {
            let response = serde_json::from_value(json!({"choices":[{
                "message":{"content":"Only the beginning"}, "finish_reason":reason
            }]}))
            .unwrap();
            assert_eq!(
                completed_polish_output(response, "Complete original sentence.").unwrap(),
                "Complete original sentence."
            );
        }
        let response = serde_json::from_value(json!({"choices":[{
            "message":{"content":"Complete polished sentence."}, "finish_reason":"stop"
        }]}))
        .unwrap();
        assert_eq!(
            completed_polish_output(response, "Original").unwrap(),
            "Complete polished sentence."
        );
    }

    #[test]
    fn alternative_completion_markers_are_accepted() {
        for reason in ["stop", "eos", "stop_sequence"] {
            let response = serde_json::from_value(json!({"choices":[{
                "message":{"content":"Complete polished sentence."}, "finish_reason":reason
            }]}))
            .unwrap();
            assert_eq!(
                completed_polish_output(response, "Original").unwrap(),
                "Complete polished sentence.",
                "finish_reason {reason} marks a complete response"
            );
        }
    }

    #[test]
    fn failed_polish_keeps_the_untrimmed_original() {
        // The provider is off, so the text must come back byte for byte.
        let config = PolishConfig {
            provider: PolishProvider::Off,
            ..Default::default()
        };
        assert_eq!(
            polish_text("  padded transcript  ", &config).unwrap(),
            "  padded transcript  "
        );
    }

    #[test]
    fn local_polish_needs_a_model() {
        let config = PolishConfig {
            provider: PolishProvider::LocalServer,
            local_url: Some("http://localhost:11434/v1".into()),
            ..Default::default()
        };
        assert!(polish_text("original", &config).is_err());
    }

    #[test]
    fn local_server_round_trip() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 1024];
            while !String::from_utf8_lossy(&request).contains("\"temperature\"") {
                let n = conn.read(&mut chunk).unwrap();
                assert!(n > 0, "request ended early");
                request.extend_from_slice(&chunk[..n]);
            }
            let body = json!({"choices":[{
                "message":{"content":"<think>hm</think>\nHello world."},
                "finish_reason":"stop"
            }]})
            .to_string();
            write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        let config = PolishConfig {
            provider: PolishProvider::LocalServer,
            local_url: Some(format!("http://127.0.0.1:{port}/v1/")),
            local_model: Some("test-model".into()),
            ..Default::default()
        };
        assert_eq!(
            polish_text("um hello world", &config).unwrap(),
            "Hello world."
        );
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /v1/chat/completions "));
        assert!(!request.to_lowercase().contains("authorization:"));
    }

    #[test]
    fn a_reply_instead_of_a_polish_is_rejected() {
        let dictated =
            "um so i was thinking that uh we should like move the meeting to tuesday you know";
        assert!(keeps_the_words(
            dictated,
            "I was thinking that we should move the meeting to Tuesday."
        ));
        assert!(!keeps_the_words(
            dictated,
            "I'm sorry, but as a voice dictation polisher I can't edit spoken language."
        ));
        assert!(!keeps_the_words(
            "move the meeting to tuesday",
            &"move the meeting to tuesday ".repeat(5)
        ));
        // Too short to judge, or written without spaces.
        assert!(keeps_the_words("um yes", "Sure, here you go."));
        assert!(keeps_the_words("我们明天开会吧嗯", "我们明天开会吧。"));
    }

    #[test]
    fn off_provider_returns_original_text() {
        let config = PolishConfig {
            provider: PolishProvider::Off,
            mode: PolishMode::Clean,
            groq_api_key: None,
            groq_model: None,
            ..Default::default()
        };
        assert_eq!(
            polish_text("um hello world like you know", &config).unwrap(),
            "um hello world like you know"
        );
    }
}
