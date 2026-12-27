use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use opendictate_core::audio::capture::AudioRecorder;
use opendictate_core::audio::vad::SileroVad;
use opendictate_core::stt::engine::SttEngine;
use opendictate_core::stt::streaming::{StreamingRecognizer, StreamingSession};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SettingsPatch {
    pub hotkey: Option<String>,
    pub gpu: Option<String>,
    pub engine: Option<String>,
    pub language: Option<String>,
    pub stt_model: Option<String>,
    pub insert_mode: Option<String>,
    pub input_target: Option<String>,
    pub heatmap_color: Option<String>,
    pub vad_sensitivity: Option<f32>,
    pub continuous: Option<bool>,
    pub hold_to_talk: Option<bool>,
    pub autostart: Option<bool>,
    pub spoken_punctuation: Option<bool>,
    pub audio_feedback: Option<bool>,
    pub audio_feedback_volume: Option<f32>,
    pub handsfree_mode: Option<bool>,
    pub wake_words: Option<String>,
    pub handsfree_silence_timeout_sec: Option<u32>,
    pub voice_actions_enabled: Option<bool>,
    pub restore_clipboard: Option<bool>,
    pub local_polish_url: Option<String>,
    pub local_polish_model: Option<String>,
    pub builtin_polish_model: Option<String>,
    pub polish_provider: Option<String>,
    pub polish_mode: Option<String>,
    pub groq_api_key: Option<String>,
    pub groq_model: Option<String>,
    pub dock_position: Option<String>,
    pub dock_visibility: Option<String>,
    pub check_updates: Option<bool>,
    pub modes: Option<Vec<opendictate_core::text::Mode>>,
    pub edit_by_voice: Option<bool>,
    pub pause_media: Option<bool>,
    pub keep_audio: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub hotkey: String,
    /// Execution-provider mode: "off" | "auto" | "cuda" | "coreml". Defaults
    /// to "auto" in the CUDA build and "off" everywhere else.
    #[serde(default = "default_gpu")]
    pub gpu: String,
    pub mic: Option<String>,
    pub engine: String,
    pub language: String,
    pub onboarded: bool,
    #[serde(default = "default_stt_model", alias = "sttModel")]
    pub stt_model: String,
    /// Ask GitHub for a newer release when the app opens.
    #[serde(default = "default_check_updates")]
    pub check_updates: bool,
    /// Last streaming benchmark and fingerprint of its model, runtime and CPU.
    #[serde(default)]
    pub streaming_rtf_x100: u32,
    #[serde(default)]
    pub streaming_rtf_version: String,
    #[serde(default = "default_insert_mode")]
    pub insert_mode: String,
    #[serde(default = "default_input_target")]
    pub input_target: String,
    #[serde(default = "default_heatmap_color")]
    pub heatmap_color: String,
    #[serde(default = "default_vad_sensitivity")]
    pub vad_sensitivity: f32,
    #[serde(default)]
    pub continuous: bool,
    #[serde(default)]
    pub hold_to_talk: bool,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub spoken_punctuation: bool,
    #[serde(default)]
    pub audio_feedback: bool,
    #[serde(default = "default_audio_feedback_volume")]
    pub audio_feedback_volume: f32,
    #[serde(default)]
    pub handsfree_mode: bool,
    #[serde(default = "default_wake_words")]
    pub wake_words: String,
    #[serde(default = "default_handsfree_silence_timeout_sec")]
    pub handsfree_silence_timeout_sec: u32,
    #[serde(default = "default_voice_actions_enabled")]
    pub voice_actions_enabled: bool,
    /// Put the user's clipboard back after pasting a dictation.
    #[serde(default = "default_restore_clipboard")]
    pub restore_clipboard: bool,
    /// Base URL of an OpenAI-compatible server, such as Ollama.
    #[serde(default = "default_local_polish_url")]
    pub local_polish_url: String,
    #[serde(default)]
    pub local_polish_model: String,
    /// The Models tab language model the built-in polish runs.
    #[serde(default = "default_builtin_polish_model")]
    pub builtin_polish_model: String,
    #[serde(default = "default_polish_provider")]
    pub polish_provider: String,
    #[serde(default = "default_polish_mode")]
    pub polish_mode: String,
    #[serde(default)]
    pub groq_api_key: Option<String>,
    #[serde(default = "default_groq_model")]
    pub groq_model: Option<String>,
    #[serde(default = "default_dock_position")]
    pub dock_position: String,
    /// When the dock is on screen: `always`, `while_dictating` or `never`.
    #[serde(default = "default_dock_visibility")]
    pub dock_visibility: String,
    /// Per-application polish. Used when AI voice polish is on.
    #[serde(default = "opendictate_core::text::preset_modes")]
    pub modes: Vec<opendictate_core::text::Mode>,
    /// "Make this more formal" rewrites the selected text.
    #[serde(default)]
    pub edit_by_voice: bool,
    /// Pause music and videos while recording.
    #[serde(default)]
    pub pause_media: bool,
    /// Keep the audio of each dictation, to play it or transcribe it again.
    #[serde(default)]
    pub keep_audio: bool,
}

/// True in the CUDA build of the app (`--features gpu-shared`), which links
/// the GPU-enabled sherpa-onnx libraries. The standard build is CPU only.
pub const GPU_BUILD: bool = cfg!(feature = "gpu-shared");

/// True when the GGUF models can run on a Vulkan GPU (`--features vulkan`,
/// Linux and Windows).
pub const VULKAN_BUILD: bool = opendictate_core::stt::ggml::GPU_BUILD;

fn default_gpu() -> String {
    if GPU_BUILD || VULKAN_BUILD {
        "auto"
    } else {
        "off"
    }
    .to_string()
}

fn default_check_updates() -> bool {
    true
}

fn default_stt_model() -> String {
    opendictate_core::stt::models::STT_MODEL_ID.to_string()
}

fn default_insert_mode() -> String {
    "auto".to_string()
}

fn default_input_target() -> String {
    "text".to_string()
}

fn default_heatmap_color() -> String {
    "#562ff7".to_string()
}

fn default_vad_sensitivity() -> f32 {
    0.5
}

fn default_audio_feedback_volume() -> f32 {
    0.5
}

fn default_wake_words() -> String {
    "hey dictate, computer".to_string()
}

fn default_handsfree_silence_timeout_sec() -> u32 {
    30
}

fn default_voice_actions_enabled() -> bool {
    true
}

fn default_restore_clipboard() -> bool {
    true
}

fn default_local_polish_url() -> String {
    "http://localhost:11434/v1".into()
}

fn default_builtin_polish_model() -> String {
    opendictate_core::stt::models::DEFAULT_POLISH_MODEL_ID.into()
}

fn default_polish_provider() -> String {
    "off".to_string()
}

fn default_polish_mode() -> String {
    "clean".to_string()
}

fn default_groq_model() -> Option<String> {
    Some("llama-3.1-8b-instant".to_string())
}

fn default_dock_position() -> String {
    "bottom_right".to_string()
}

fn default_dock_visibility() -> String {
    "always".to_string()
}

/// macOS reserves the Ctrl+Alt/Option row for input-source switching and treats
/// Cmd as the primary modifier, so `ctrl+alt+space` is both unidiomatic and
/// liable to collide there. Cmd+Space (Spotlight) and Cmd+Option+Space (Finder
/// search) are taken by the system; Cmd+Shift+Space is free.
#[cfg(target_os = "macos")]
pub fn default_hotkey() -> String {
    "cmd+shift+space".to_string()
}

#[cfg(not(target_os = "macos"))]
pub fn default_hotkey() -> String {
    "ctrl+alt+space".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: default_hotkey(),
            gpu: default_gpu(),
            mic: None,
            engine: "parakeet".to_string(),
            language: "auto".to_string(),
            onboarded: false,
            stt_model: default_stt_model(),
            insert_mode: default_insert_mode(),
            input_target: default_input_target(),
            heatmap_color: default_heatmap_color(),
            vad_sensitivity: default_vad_sensitivity(),
            continuous: false,
            hold_to_talk: false,
            autostart: false,
            spoken_punctuation: false,
            audio_feedback: false,
            audio_feedback_volume: default_audio_feedback_volume(),
            handsfree_mode: false,
            wake_words: default_wake_words(),
            handsfree_silence_timeout_sec: default_handsfree_silence_timeout_sec(),
            voice_actions_enabled: default_voice_actions_enabled(),
            restore_clipboard: default_restore_clipboard(),
            local_polish_url: default_local_polish_url(),
            local_polish_model: String::new(),
            builtin_polish_model: default_builtin_polish_model(),
            polish_provider: default_polish_provider(),
            polish_mode: default_polish_mode(),
            groq_api_key: None,
            groq_model: default_groq_model(),
            dock_position: default_dock_position(),
            dock_visibility: default_dock_visibility(),
            check_updates: default_check_updates(),
            streaming_rtf_x100: 0,
            streaming_rtf_version: String::new(),
            modes: opendictate_core::text::preset_modes(),
            edit_by_voice: false,
            pause_media: false,
            keep_audio: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub text: String,
    pub created_at: String,
    pub duration_ms: u64,
    pub source: String,
    /// The recording is kept on disk.
    #[serde(default)]
    pub has_audio: bool,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryChange {
    Inserted { entry: HistoryEntry },
    Text { id: i64, text: String },
    Audio { id: i64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictEntry {
    pub id: i64,
    pub word: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnippetEntry {
    pub id: i64,
    pub trigger: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelsStatus {
    pub stt_ready: bool,
    pub selected_model: Option<opendictate_core::stt::models::ModelInfo>,
    pub vad_ready: bool,
    pub caption_ready: bool,
    pub kws_ready: bool,
    pub streaming_rtf_x100: u32,
    /// Requested gpu mode ("off" | "auto" | "cuda" | "coreml" | "vulkan").
    pub gpu_mode: String,
    /// True when an STT engine is actually running on a non-CPU provider.
    pub gpu_active: bool,
    /// Execution provider of the loaded engine for the selected model:
    /// "cpu", "cuda", "coreml", "vulkan" or "metal", after any fallback. `None` until that
    /// model has been loaded (a `models-status-changed` event follows).
    pub active_provider: Option<String>,
    /// True in the CUDA build; the standard build can only use the CPU.
    pub gpu_build: bool,
    /// True when the GGUF models can run on a Vulkan GPU.
    pub vulkan_build: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptResult {
    pub text: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayWords {
    pub day: String,
    pub words: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordStats {
    pub daily: Vec<DayWords>,
    pub total_words: u64,
    pub total_sessions: u64,
    pub streak_days: u64,
    pub best_day: Option<String>,
    pub best_words: u64,
}

pub struct AppState {
    pub sessions: Arc<crate::session::SessionControl>,
    pub recording_token: Arc<Mutex<Option<crate::session::WorkToken>>>,
    pub continuous_queue:
        Arc<Mutex<Option<std::sync::mpsc::SyncSender<crate::dictation::QueuedAudio>>>>,
    /// The earlier parts of a long manual recording, transcribed in the
    /// background while the user keeps talking.
    pub long_recording: Arc<Mutex<Option<crate::dictation::LongRecording>>>,
    pub recorder: Arc<AudioRecorder>,
    pub test_mode: Arc<AtomicBool>,
    pub db: Arc<Mutex<Connection>>,
    pub settings: Arc<Mutex<Settings>>,
    pub hotkey: Arc<Mutex<Option<String>>>,
    pub continuous: Arc<AtomicBool>,
    pub stream: Arc<Mutex<Option<StreamingPipe>>>,
    pub stream_active: Arc<AtomicBool>,
    /// Live-caption engine (small zipformer): runs during any recording and
    /// owns `partial` emission; the selected accuracy model still produces
    /// the final transcript.
    pub caption_engine: Arc<Mutex<Option<CachedStreamingEngine>>>,
    pub caption_stream: Arc<Mutex<Option<StreamingPipe>>>,
    pub caption_active: Arc<AtomicBool>,
    /// Handsfree Keyword Spotter (KWS): monitors mic stream for wake words
    /// while sleeping.
    pub kws_engine: Arc<Mutex<Option<CachedKwsEngine>>>,
    pub handsfree_active: Arc<AtomicBool>,
    pub handsfree_awake: Arc<AtomicBool>,
    /// The awake Handsfree listener is inside an utterance right now.
    pub handsfree_speaking: Arc<AtomicBool>,
    /// True while the user has an explicit dictation session open (started via
    /// hotkey/hold-to-talk). Distinct from handsfree holding the mic open.
    /// Used by the hotkey toggle to know whether a second press should stop.
    pub user_dictation_active: Arc<AtomicBool>,
    /// Measured decode speed of the selectable streaming STT model, x100
    /// (e.g. 1500 = RTF 15.0). 0 = not benchmarked yet.
    pub streaming_rtf_x100: Arc<AtomicU32>,
    /// True when any STT engine is currently running on a non-CPU provider.
    pub gpu_active: Arc<std::sync::atomic::AtomicBool>,
    pub last_inserted: Arc<Mutex<Option<String>>>,
    pub stt_engine: Arc<Mutex<Option<CachedSttEngine>>>,
    /// Held while a model loads, so concurrent callers share one load.
    pub stt_engine_load: Arc<Mutex<()>>,
    pub streaming_engine: Arc<Mutex<Option<CachedStreamingEngine>>>,
    pub vad: Arc<Mutex<Option<CachedVad>>>,
    pub active_downloads: Arc<Mutex<std::collections::HashMap<String, Arc<AtomicBool>>>>,
    /// The continuous/streaming/Handsfree session whose last inserted segment
    /// did not end in whitespace, so its next segment needs a separating
    /// space. Cleared when a voice command runs in between.
    pub continuous_tail: Arc<Mutex<Option<crate::session::WorkToken>>>,
    /// The application the last dictation went into, shown in Settings so
    /// the user can name it in a mode.
    pub last_active_app: Arc<Mutex<Option<opendictate_core::text::ActiveApp>>>,
    /// The audio of the utterance being transcribed, kept with its history
    /// entry when the user asked for that.
    pub pending_audio: Arc<Mutex<Option<PendingAudio>>>,
    /// Where kept recordings are stored.
    pub recordings_dir: std::path::PathBuf,
}

/// An utterance's audio and the session it belongs to.
pub type PendingAudio = (crate::session::WorkToken, KeptAudio);

pub enum KeptAudio {
    Samples(Vec<f32>),
    Long(crate::recordings::LongAudio),
}

pub struct CachedKwsEngine {
    pub wake_words: String,
    pub spotter: Arc<opendictate_core::stt::kws::Spotter>,
}

pub struct CachedSttEngine {
    pub model_id: String,
    pub language: String,
    pub engine: Arc<SttEngine>,
}

pub struct CachedStreamingEngine {
    pub model_id: String,
    pub recognizer: Arc<StreamingRecognizer>,
}

pub struct CachedVad {
    pub sensitivity: f32,
    pub detector: Arc<SileroVad>,
}

impl AppState {
    pub fn is_test_mode(&self) -> bool {
        self.test_mode.load(Ordering::SeqCst)
    }

    pub fn set_test_mode(&self, enabled: bool) {
        self.test_mode.store(enabled, Ordering::SeqCst);
    }

    pub fn set_continuous(&self, enabled: bool) {
        self.continuous.store(enabled, Ordering::SeqCst);
    }

    pub fn is_streaming_active(&self) -> bool {
        self.stream_active.load(Ordering::SeqCst)
    }

    pub fn set_streaming(&self, enabled: bool) {
        self.stream_active.store(enabled, Ordering::SeqCst);
    }
}

/// Live state for streaming ASR: the recognizer, its active session and the
/// capture-buffer watermark. All access is serialized through the mutex.
pub struct StreamingPipe {
    pub token: crate::session::WorkToken,
    pub recognizer: Arc<StreamingRecognizer>,
    pub session: StreamingSession,
    /// Absolute count of samples already fed to the recognizer (total samples
    /// ever appended to the capture buffer). Monotonic across buffer drains
    /// and `clear_buffer` calls; `AudioRecorder::take_since` translates it to
    /// a buffer index via the recorder's base offset.
    pub watermark: u64,
    pub total_fed: usize,
    /// Whether words are typed into the focused application while the user
    /// speaks. Off for copy-only insertion, when AI polish rewrites each
    /// phrase, and when a modifier shortcut is held down to talk.
    pub live: bool,
    /// Off for the rest of the phrase: it began like a voice command, or a
    /// live insert failed. The phrase is then inserted whole when it ends.
    pub phrase_held: bool,
    /// What this phrase has typed so far, exactly as it was inserted.
    pub typed: String,
    /// The user's dictionary, read once per session for live typing.
    pub dictionary: Vec<String>,
}
