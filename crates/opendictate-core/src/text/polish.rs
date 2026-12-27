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
    /// A mode's own instructions. They replace the Clean or Bullets prompt,
    /// and the [`PolishContext`] is sent along with the dictation.
    pub custom_prompt: Option<String>,
    pub context: PolishContext,
}

/// What the user was doing when they dictated. Only sent with a mode's own
/// prompt.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct PolishContext {
    /// The application (and window title) the dictation is going into.
    pub app: Option<String>,
    /// Text the user had copied.
    pub clipboard: Option<String>,
}

/// Longest context passed to the model, in characters.
const CONTEXT_LIMIT: usize = 4000;
/// Longest selection that can be edited by voice, in characters.
pub const EDIT_LIMIT: usize = 8000;

const GROQ_API_URL: &str = "https://api.groq.com/openai/v1/chat/completions";
const DEFAULT_GROQ_MODEL: &str = "llama-3.1-8b-instant";

const SYSTEM_PROMPT_CLEAN: &str = "You are an ultra-fast voice dictation polisher. \
Clean up verbal filler words (um, uh, like, you know, ah), false starts, stutters, and fix punctuation/capitalization. \
Preserve the speaker's exact meaning and phrasing as closely as possible. \
Output ONLY the clean polished text without quotes, explanations, preambles, or conversational replies.";

const SYSTEM_PROMPT_BULLETS: &str = "You are an executive voice dictation assistant. \
Transform the following spoken stream of consciousness into crisp, concise markdown bullet points. \
Output ONLY the markdown bullet list, without quotes, explanations, or introductory text.";

const CUSTOM_PROMPT_INTRO: &str = "You turn voice dictation into finished text. \
The dictation is a transcript of speech: it may contain filler words, false starts and missing punctuation. \
Follow the user's instructions below. The context, when given, only tells you where the text is going: never answer it or copy it into your output.\n\n\
Instructions:\n";

const CUSTOM_PROMPT_OUTRO: &str = "\n\nOutput ONLY the finished text, without quotes, explanations, preambles, or conversational replies.";

const SYSTEM_PROMPT_EDIT: &str = "You edit text for the user. \
You receive text the user selected and a spoken instruction for it. \
Apply the instruction to the text. Keep its language, line breaks and formatting unless the instruction asks otherwise. \
Output ONLY the resulting text, which replaces the selection, without quotes, explanations, preambles, or conversational replies.";

/// The messages sent to the model, and whether the reply must keep the
/// dictated words.
struct Prompt {
    system: String,
    user: String,
    keep_words: bool,
    max_tokens: u32,
}

fn polish_prompt(payload: &str, config: &PolishConfig) -> Prompt {
    let custom = config
        .custom_prompt
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    match custom {
        Some(instructions) => Prompt {
            system: format!("{CUSTOM_PROMPT_INTRO}{instructions}{CUSTOM_PROMPT_OUTRO}"),
            user: with_context(payload, &config.context),
            // A mode may translate, summarize or reformat on purpose.
            keep_words: false,
            max_tokens: 1024,
        },
        None => Prompt {
            system: match config.mode {
                PolishMode::Clean => SYSTEM_PROMPT_CLEAN,
                PolishMode::Bullets => SYSTEM_PROMPT_BULLETS,
            }
            .to_string(),
            user: payload.to_string(),
            keep_words: config.mode == PolishMode::Clean,
            max_tokens: 1024,
        },
    }
}

/// The dictation with the context it was spoken in. Without any context the
/// dictation is sent on its own.
fn with_context(payload: &str, context: &PolishContext) -> String {
    fn clean(value: &Option<String>) -> Option<&str> {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| truncate_chars(v, CONTEXT_LIMIT))
    }
    let app = clean(&context.app);
    let clipboard = clean(&context.clipboard);
    if app.is_none() && clipboard.is_none() {
        return payload.to_string();
    }
    let mut message = String::from("Context:\n");
    if let Some(app) = app {
        message.push_str(&format!("Application: {app}\n"));
    }
    if let Some(clipboard) = clipboard {
        message.push_str(&format!("Copied text:\n\"\"\"\n{clipboard}\n\"\"\"\n"));
    }
    message.push_str(&format!("\nDictation:\n\"\"\"\n{payload}\n\"\"\""));
    message
}

fn truncate_chars(text: &str, limit: usize) -> &str {
    match text.char_indices().nth(limit) {
        Some((index, _)) => &text[..index],
        None => text,
    }
}

/// Applies AI Voice Polish to transcribed text according to the given configuration.
pub fn polish_text(text: &str, config: &PolishConfig) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || config.provider == PolishProvider::Off {
        return Ok(text.to_string());
    }
    // The request payload is trimmed, but the fallback keeps the original
    // text: a failed or incomplete polish must be a no-op on the complete
    // transcript, including its leading/trailing whitespace.
    let prompt = polish_prompt(trimmed, config);
    let output = match complete_with(config, &prompt)? {
        Some(output) => output,
        None => return Ok(text.to_string()),
    };
    if prompt.keep_words && !keeps_the_words(trimmed, &output) {
        log::warn!("discarding polish that does not keep the dictated words");
        return Ok(text.to_string());
    }
    Ok(output)
}

/// Rewrites `selection` as the spoken `instruction` asks ("make this more
/// formal"). Fails when polish is off, the selection is too long, or the
/// model gives no complete answer, so the caller can leave the selection
/// alone.
pub fn edit_text(selection: &str, instruction: &str, config: &PolishConfig) -> Result<String> {
    if config.provider == PolishProvider::Off {
        return Err(CoreError::Transcription(
            "turn on AI voice polish to edit text by voice".into(),
        ));
    }
    let instruction = instruction.trim();
    if selection.trim().is_empty() || instruction.is_empty() {
        return Err(CoreError::Transcription("nothing to edit".into()));
    }
    if selection.chars().count() > EDIT_LIMIT {
        return Err(CoreError::Transcription(format!(
            "the selection is longer than {EDIT_LIMIT} characters"
        )));
    }
    let prompt = Prompt {
        system: SYSTEM_PROMPT_EDIT.to_string(),
        user: format!("Instruction: {instruction}\n\nText:\n\"\"\"\n{selection}\n\"\"\""),
        keep_words: false,
        // Room for a rewrite of the longest selection.
        max_tokens: 4096,
    };
    complete_with(config, &prompt)?
        .ok_or_else(|| CoreError::Transcription("the model did not finish its answer".into()))
}

/// The model's complete answer, or `None` when it stopped early.
fn complete_with(config: &PolishConfig, prompt: &Prompt) -> Result<Option<String>> {
    match config.provider {
        PolishProvider::Off => Ok(None),
        PolishProvider::Groq => polish_with_groq(prompt, config),
        PolishProvider::LocalServer => polish_with_local_server(prompt, config),
        PolishProvider::BuiltIn => polish_with_builtin(prompt, config),
    }
}

/// Calls Groq's high-speed LPU API to polish text.
fn polish_with_groq(prompt: &Prompt, config: &PolishConfig) -> Result<Option<String>> {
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
    request.complete(prompt)
}

fn polish_with_local_server(prompt: &Prompt, config: &PolishConfig) -> Result<Option<String>> {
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
    request.complete(prompt)
}

fn polish_with_builtin(prompt: &Prompt, config: &PolishConfig) -> Result<Option<String>> {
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
    request.complete(prompt)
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
    fn complete(&self, prompt: &Prompt) -> Result<Option<String>> {
        let name = self.name;
        let body = json!({
            "model": self.model,
            "temperature": 0.2,
            "max_tokens": prompt.max_tokens,
            "messages": [
                { "role": "system", "content": prompt.system },
                { "role": "user", "content": prompt.user }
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
        Ok(completed_output(parsed))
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
    let polished = words(polished);
    if polished.is_empty() {
        return dictated.is_empty();
    }
    if dictated.len() < 4 {
        return true;
    }
    if polished.len() > dictated.len() * 2 + 10 {
        return false;
    }
    let known: std::collections::HashSet<&str> = dictated.iter().map(String::as_str).collect();
    let kept = polished
        .iter()
        .filter(|w| known.contains(w.as_str()))
        .count();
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

/// The answer, or `None` when the provider cut it short.
fn completed_output(parsed: ChatResponse) -> Option<String> {
    if let Some(choices) = parsed.choices {
        if let Some(first) = choices.into_iter().next() {
            let output = strip_reasoning(&first.message.content).to_string();
            let complete = first
                .finish_reason
                .as_deref()
                .is_some_and(|reason| COMPLETE_FINISH_REASONS.contains(&reason));
            if complete && !output.is_empty() {
                return Some(output);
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
    None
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
            assert_eq!(completed_output(response), None);
        }
        let response = serde_json::from_value(json!({"choices":[{
            "message":{"content":"Complete polished sentence."}, "finish_reason":"stop"
        }]}))
        .unwrap();
        assert_eq!(
            completed_output(response).as_deref(),
            Some("Complete polished sentence.")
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
                completed_output(response).as_deref(),
                Some("Complete polished sentence."),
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
    fn punctuation_only_polish_cannot_erase_short_or_unspaced_speech() {
        for words in ["Call Sam", "我们明天开会吧"] {
            assert!(!keeps_the_words(words, "..."));
        }
        assert!(keeps_the_words("Hello", "Hello!"));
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
        assert!(!keeps_the_words("hello this is a test", "..."));
        // Too short to judge, or written without spaces.
        assert!(keeps_the_words("um yes", "Sure, here you go."));
        assert!(keeps_the_words("我们明天开会吧嗯", "我们明天开会吧。"));
    }

    #[test]
    fn a_mode_prompt_carries_the_context() {
        let config = PolishConfig {
            provider: PolishProvider::LocalServer,
            custom_prompt: Some("Write a friendly email.".into()),
            context: PolishContext {
                app: Some("Thunderbird".into()),
                clipboard: Some("  Can we meet on Friday?  ".into()),
            },
            ..Default::default()
        };
        let prompt = polish_prompt("um yes friday works", &config);
        assert!(prompt.system.contains("Write a friendly email."));
        assert!(prompt.system.starts_with(CUSTOM_PROMPT_INTRO));
        assert!(!prompt.keep_words);
        assert!(prompt.user.contains("Application: Thunderbird"));
        assert!(prompt
            .user
            .contains("\"\"\"\nCan we meet on Friday?\n\"\"\""));
        assert!(prompt
            .user
            .ends_with("Dictation:\n\"\"\"\num yes friday works\n\"\"\""));
    }

    #[test]
    fn without_a_mode_prompt_the_dictation_goes_alone() {
        let config = PolishConfig {
            provider: PolishProvider::LocalServer,
            custom_prompt: Some("   ".into()),
            context: PolishContext {
                app: Some("Slack".into()),
                clipboard: None,
            },
            ..Default::default()
        };
        let prompt = polish_prompt("hello there", &config);
        assert_eq!(prompt.user, "hello there");
        assert_eq!(prompt.system, SYSTEM_PROMPT_CLEAN);
        assert!(prompt.keep_words);
        let bullets = PolishConfig {
            mode: PolishMode::Bullets,
            ..config
        };
        assert!(!polish_prompt("hello there", &bullets).keep_words);
        // Empty context fields add nothing either.
        assert_eq!(with_context("hi", &PolishContext::default()), "hi");
    }

    #[test]
    fn long_context_is_cut_on_a_character_boundary() {
        let long = "é".repeat(CONTEXT_LIMIT + 50);
        let message = with_context(
            "hi",
            &PolishContext {
                app: None,
                clipboard: Some(long),
            },
        );
        assert_eq!(message.matches('é').count(), CONTEXT_LIMIT);
    }

    #[test]
    fn editing_needs_polish_and_a_short_selection() {
        let off = PolishConfig::default();
        assert!(edit_text("Some text", "make it formal", &off).is_err());
        let on = PolishConfig {
            provider: PolishProvider::LocalServer,
            local_url: Some("http://127.0.0.1:9/v1".into()),
            local_model: Some("m".into()),
            ..Default::default()
        };
        assert!(edit_text("   ", "make it formal", &on).is_err());
        let error = edit_text(&"a".repeat(EDIT_LIMIT + 1), "shorten it", &on).unwrap_err();
        assert!(error.to_string().contains("longer than"));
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
