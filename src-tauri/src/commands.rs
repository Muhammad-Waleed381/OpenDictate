use tauri::{AppHandle, Emitter, Manager, State};

use opendictate_core::audio::capture::AudioRecorder;
use opendictate_core::stt::models;

use crate::db;
use crate::dictation;
use crate::state::{AppState, HistoryChange, ModelsStatus, TranscriptResult};

/// Enumeration can wait seconds on a stuck audio server, so it stays off the
/// main thread.
#[tauri::command]
pub async fn list_mics(app: AppHandle) -> Result<Vec<opendictate_core::audio::MicDevice>, String> {
    let handsfree = app
        .state::<AppState>()
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .handsfree_mode;
    tauri::async_runtime::spawn_blocking(move || enumerate_mics(handsfree))
        .await
        .map_err(|e| format!("microphone list worker failed: {e}"))
}

/// Depends on the session and on the configured hotkey (a double-tap gesture
/// only toggles), so the UI should ask again after the hotkey changes.
#[tauri::command]
pub fn hold_to_talk_supported(state: State<AppState>) -> bool {
    let hotkey = state
        .settings
        .lock()
        .map(|s| s.hotkey.clone())
        .unwrap_or_default();
    crate::hotkey::hold_to_talk_supported(&hotkey)
}

fn enumerate_mics(handsfree: bool) -> Vec<opendictate_core::audio::MicDevice> {
    use opendictate_core::audio::MicDevice;

    let mut mics = vec![MicDevice {
        id: "default".to_string(),
        label: dictation::automatic_headset(handsfree).map_or_else(
            || "System default".to_string(),
            |headset| format!("Automatic ({})", headset.name),
        ),
    }];

    // Prefer PulseAudio sources when the server is reachable: they cover every
    // mic the OS can access (built-in, USB, Bluetooth), which cpal/ALSA cannot.
    #[cfg(target_os = "linux")]
    if let Some(sources) = opendictate_core::audio::pulse::list_sources() {
        let headsets = opendictate_core::audio::pulse::bluetooth_mics();
        for headset in &headsets {
            mics.push(MicDevice {
                id: format!(
                    "{}{}",
                    opendictate_core::audio::pulse::BLUETOOTH_PREFIX,
                    headset.card
                ),
                label: format!("{} (Bluetooth)", headset.label),
            });
        }
        if !sources.is_empty() || !headsets.is_empty() {
            // A headset in call mode also shows up as a source: list it once.
            let sources = sources
                .into_iter()
                .filter(|s| !headsets.iter().any(|h| h.index == s.card));
            for s in sources {
                mics.push(MicDevice {
                    id: format!("{}{}", opendictate_core::audio::pulse::PULSE_PREFIX, s.name),
                    label: s.description,
                });
            }
            return mics;
        }
    }

    for name in AudioRecorder::list_input_devices() {
        mics.push(MicDevice {
            id: name.clone(),
            label: name,
        });
    }
    mics
}

#[tauri::command]
pub fn get_mic(state: State<AppState>) -> Option<String> {
    state.settings.lock().ok()?.mic.clone()
}

#[tauri::command]
pub async fn set_mic(name: String, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _settings_update = state
            .sessions
            .settings_update
            .lock()
            .map_err(|e| e.to_string())?;
        let mut settings = state.settings.lock().map_err(|e| e.to_string())?.clone();
        settings.mic = if name.is_empty() || name == "default" {
            None
        } else {
            Some(name)
        };
        apply_settings(&app, &state, settings)
    })
    .await
    .map_err(|e| format!("microphone update worker failed: {e}"))?
}

#[tauri::command]
pub async fn models_status(app: AppHandle) -> Result<ModelsStatus, String> {
    tauri::async_runtime::spawn_blocking(move || read_models_status(&app.state::<AppState>()))
        .await
        .map_err(|error| format!("model status worker failed: {error}"))
}

pub(crate) fn read_models_status(state: &AppState) -> ModelsStatus {
    let selected = state
        .settings
        .lock()
        .ok()
        .map(|settings| settings.stt_model.clone());
    let selected_model = selected.as_deref().and_then(|id| {
        models::selected_model_info(if id.is_empty() {
            models::STT_MODEL_ID
        } else {
            id
        })
    });
    let active_provider = selected_model
        .as_ref()
        .and_then(|model| dictation::active_provider(state, &model.id));
    ModelsStatus {
        stt_ready: selected_model
            .as_ref()
            .is_some_and(|model| model.kind == "stt" && model.installed && model.available),
        selected_model,
        vad_ready: models::is_vad_ready(),
        caption_ready: models::is_caption_model_ready(),
        kws_ready: models::is_kws_ready(),
        streaming_rtf_x100: state
            .streaming_rtf_x100
            .load(std::sync::atomic::Ordering::SeqCst),
        gpu_mode: current_gpu_mode(state),
        gpu_active: active_provider
            .as_deref()
            .is_some_and(|provider| provider != "cpu"),
        gpu_build: crate::state::GPU_BUILD,
        vulkan_build: crate::state::VULKAN_BUILD,
        active_provider,
    }
}

#[tauri::command]
pub async fn models_catalog() -> Result<Vec<models::ModelInfo>, String> {
    // On a cold start, checking installed models can scan large ONNX files.
    tauri::async_runtime::spawn_blocking(models::catalog)
        .await
        .map_err(|error| format!("model catalog worker failed: {error}"))
}

/// Invoked by Models when it needs the performance badge.
#[tauri::command]
pub async fn benchmark_streaming(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || measure_streaming_when_idle(&app))
        .await
        .map_err(|e| format!("streaming benchmark worker failed: {e}"))?
}

fn measure_streaming_when_idle(app: &AppHandle) -> Result<(), String> {
    use opendictate_core::stt::streaming::StreamingRecognizer;
    use std::sync::{atomic::Ordering, Mutex};
    use std::time::{Duration, Instant};

    static BENCHMARK: Mutex<()> = Mutex::new(());
    let _benchmark = BENCHMARK.lock().map_err(|e| e.to_string())?;
    let state = app.state::<AppState>();
    let id = models::PARAKEET_STREAMING_MODEL_ID;
    if !models::is_model_installed(id) {
        return Ok(());
    }
    let dir = models::model_dir_for(id);
    let key = StreamingRecognizer::benchmark_key(&dir).map_err(|e| e.to_string())?;
    let cached = {
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        (settings.streaming_rtf_version == key).then_some(settings.streaming_rtf_x100)
    };
    let rtf_x100 = if let Some(cached) = cached {
        cached
    } else {
        if state.streaming_rtf_x100.swap(0, Ordering::SeqCst) != 0 {
            dictation::emit_models_status_changed();
        }
        let quiet = || {
            !state.user_dictation_active.load(Ordering::SeqCst)
                && !state.handsfree_speaking.load(Ordering::SeqCst)
                && !state.sessions.is_finalizing()
                && state.sessions.transition.try_lock().is_ok()
                && state.sessions.inference.try_lock().is_ok()
                && state.stt_engine_load.try_lock().is_ok()
                && state.streaming_engine.try_lock().is_ok()
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut idle_since = Instant::now();
        let rtf = loop {
            if Instant::now() >= deadline {
                return Ok(());
            }
            if !quiet() {
                idle_since = Instant::now();
            } else if idle_since.elapsed() >= Duration::from_secs(2) {
                let token = state.sessions.token();
                let result =
                    StreamingRecognizer::benchmark_rtf_while(&dir, Some("nemo_transducer"), || {
                        quiet() && state.sessions.current(token)
                    })
                    .map_err(|e| e.to_string())?;
                if let Some(rtf) = result {
                    break rtf;
                }
                idle_since = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        if StreamingRecognizer::benchmark_key(&dir).ok().as_ref() != Some(&key) {
            return Ok(());
        }
        let rtf_x100 = (rtf * 100.0) as u32;
        let mut settings = state.settings.lock().map_err(|e| e.to_string())?;
        settings.streaming_rtf_x100 = rtf_x100;
        settings.streaming_rtf_version = key;
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        db::save_settings(&conn, &settings).map_err(|e| e.to_string())?;
        rtf_x100
    };
    state.streaming_rtf_x100.store(rtf_x100, Ordering::SeqCst);
    dictation::emit_models_status_changed();
    Ok(())
}

#[tauri::command]
pub async fn ensure_model(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let downloads = Arc::clone(&state.active_downloads);
    {
        let mut active = downloads.lock().map_err(|e| e.to_string())?;
        if active.contains_key(&id) {
            return Err(format!("a download for '{id}' is already in progress"));
        }
        // The app exits once the update installs; a download would be cut off.
        if crate::update::is_applying() {
            return Err(crate::update::APPLYING_MESSAGE.into());
        }
        active.insert(id.clone(), Arc::clone(&cancel));
    }
    let worker_app = app.clone();
    let worker_id = id.clone();
    let worker_cancel = Arc::clone(&cancel);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let cancelled = || worker_cancel.load(Ordering::SeqCst);
        let mut progress = |file: &str, received, total| {
            let _ = worker_app.emit(
                "model-progress",
                serde_json::json!({ "file": file, "received": received, "total": total }),
            );
        };
        models::ensure_model_with_cancel(&worker_id, &mut progress, &cancelled)
            .map_err(|e| e.to_string())?;
        // The primary files may already have changed even if the follow-up
        // VAD download fails or the user cancels at this point.
        dictation::invalidate_model_cache(&worker_app.state::<AppState>(), &worker_id);
        if cancelled() {
            return Err("model download cancelled".to_string());
        }
        if models::speech_engine_key(&worker_id).is_some() || worker_id == models::KWS_MODEL_ID {
            models::ensure_model_with_cancel(models::VAD_MODEL_ID, &mut progress, &cancelled)
                .map_err(|e| e.to_string())?;
        }
        if cancelled() {
            return Err("model download cancelled".to_string());
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("model download worker failed: {e}"))
    .and_then(|result| result);
    // Keep ownership through worker exit (including panic/join failure). A
    // cancelled operation cannot delete another operation's files or slot.
    {
        let mut active = downloads.lock().map_err(|e| e.to_string())?;
        crate::session::release_download_owner(&mut active, &id, &cancel);
    }
    match &result {
        Ok(()) => {
            let _ = app.emit("models-ready", serde_json::json!({ "file": id }));
        }
        Err(error) if cancel.load(Ordering::SeqCst) => {
            let _ = app.emit("model-cancelled", serde_json::json!({ "file": id }));
            log::info!("model download cancelled: {id}: {error}");
        }
        Err(error) => {
            let _ = app.emit(
                "model-error",
                serde_json::json!({ "file": id, "error": error }),
            );
        }
    }
    result
}

#[tauri::command]
pub fn cancel_model_download(id: String, state: State<AppState>) -> Result<(), String> {
    let active = state.active_downloads.lock().map_err(|e| e.to_string())?;
    crate::session::request_download_cancel(&active, &id);
    Ok(())
}

#[tauri::command]
pub fn play_test_sound(
    event: String,
    volume: Option<f32>,
    state: State<AppState>,
) -> Result<(), String> {
    let vol = volume.unwrap_or_else(|| {
        state
            .settings
            .lock()
            .map(|s| s.audio_feedback_volume)
            .unwrap_or(0.5)
    });
    let evt = match event.to_lowercase().as_str() {
        "listening" | "start" => crate::audio::SoundEvent::Listening,
        "inserted" | "insert" => crate::audio::SoundEvent::Inserted,
        "error" => crate::audio::SoundEvent::Error,
        other => return Err(format!("unknown sound event '{other}'")),
    };
    crate::audio::play_event(vol, evt);
    Ok(())
}

#[tauri::command]
pub async fn reset_settings(app: AppHandle) -> Result<crate::state::Settings, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _settings_update = state
            .sessions
            .settings_update
            .lock()
            .map_err(|e| e.to_string())?;
        let current = state.settings.lock().map_err(|e| e.to_string())?.clone();
        let settings = reset_settings_from(&current);
        apply_settings(&app, &state, settings.clone())?;
        Ok(settings)
    })
    .await
    .map_err(|e| format!("reset settings worker failed: {e}"))?
}

/// Reset returns preferences to their defaults. Finishing setup and the user's
/// API key are not preferences: losing them would reopen onboarding and silently
/// disable a paid service.
fn reset_settings_from(current: &crate::state::Settings) -> crate::state::Settings {
    crate::state::Settings {
        onboarded: current.onboarded,
        groq_api_key: current.groq_api_key.clone(),
        ..Default::default()
    }
}

fn remove_model_files(
    state: &AppState,
    id: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    models::remove_model_with_cancel(id, cancelled).map_err(|e| e.to_string())?;
    dictation::invalidate_model_cache(state, id);
    Ok(())
}

#[tauri::command]
pub async fn remove_model(id: String, app: AppHandle) -> Result<(), String> {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let downloads = Arc::clone(&app.state::<AppState>().active_downloads);
    let owner = Arc::new(AtomicBool::new(false));
    {
        let mut active = downloads.lock().map_err(|e| e.to_string())?;
        if active.contains_key(&id) || (id == models::VAD_MODEL_ID && !active.is_empty()) {
            return Err(format!("model '{id}' has an active installation operation"));
        }
        // Reserve this path while removing it, without holding the global
        // registry mutex across filesystem work or a core path lock.
        active.insert(id.clone(), Arc::clone(&owner));
    }
    let worker_id = id.clone();
    let worker_cancel = Arc::clone(&owner);
    let result = tauri::async_runtime::spawn_blocking(move || {
        // The removal waits for any in-flight operation on the same model.
        // A cancellation must abort that wait instead of blocking forever.
        let cancelled = || worker_cancel.load(Ordering::SeqCst);
        remove_model_files(&app.state::<AppState>(), &worker_id, &cancelled)
    })
    .await
    .map_err(|e| format!("remove model worker failed: {e}"))
    .and_then(|result| result);
    let mut active = downloads.lock().map_err(|e| e.to_string())?;
    crate::session::release_download_owner(&mut active, &id, &owner);
    result
}

#[tauri::command]
pub fn warmup_model(_engine_key: String, app: AppHandle) -> Result<(), String> {
    std::thread::Builder::new()
        .name("opendictate-warmup".to_string())
        .spawn(move || {
            let state = dictation::state_from_app(&app);
            dictation::warmup_current_model(&state);
        })
        .map_err(|e| format!("failed to start warm-up thread: {e}"))?;
    Ok(())
}

// These three must be `async` so Tauri runs them on the async runtime. A
// synchronous command body executes on the MAIN thread, and each of these
// blocks for a long time: `dictation::stop` waits on the inference worker's
// channel until transcription finishes, and start/cancel drive CoreAudio
// setup and teardown. Running that on the main thread beachballs the whole
// window until it returns. The hotkey path already hops to a worker thread
// (see hotkey::toggle_dictation); this is the same fix for the UI path.
#[tauri::command]
pub async fn start_recording(mode: String, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        dictation::start(&app, &state, mode == "test")
    })
    .await
    .map_err(|e| format!("start_recording worker failed: {e}"))?
}

#[tauri::command]
pub async fn stop_recording(app: AppHandle) -> Result<TranscriptResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        dictation::stop(&app, &state)
    })
    .await
    .map_err(|e| format!("stop_recording worker failed: {e}"))?
}

#[tauri::command]
pub async fn cancel_recording(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        dictation::cancel(&app, &state)
    })
    .await
    .map_err(|e| format!("cancel_recording worker failed: {e}"))?
}

#[tauri::command]
pub async fn is_recording(app: AppHandle) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        dictation::recording_status(&app.state::<AppState>())
    })
    .await
    .map_err(|e| format!("recording status worker failed: {e}"))
}

fn current_gpu_mode(state: &AppState) -> String {
    state
        .settings
        .lock()
        .map(|s| s.gpu.clone())
        .unwrap_or_else(|_| "off".to_string())
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> Result<crate::state::Settings, String> {
    state
        .settings
        .lock()
        .map(|s| s.clone())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_settings(
    settings: crate::state::SettingsPatch,
    app: AppHandle,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _settings_update = state
            .sessions
            .settings_update
            .lock()
            .map_err(|e| e.to_string())?;
        let current = state.settings.lock().map_err(|e| e.to_string())?.clone();
        let hotkey_requested = settings.hotkey.is_some();
        let next = patched_settings(current, settings)?;
        apply_settings_with(&app, &state, next, hotkey_requested)
    })
    .await
    .map_err(|e| format!("settings worker failed: {e}"))?
}

fn patched_settings(
    mut current: crate::state::Settings,
    settings: crate::state::SettingsPatch,
) -> Result<crate::state::Settings, String> {
    if let Some(hotkey) = settings.hotkey {
        validate_hotkey(&hotkey)?;
        current.hotkey = hotkey;
    }
    if let Some(gpu) = settings.gpu {
        let gpu = gpu.trim().to_lowercase();
        if !matches!(
            gpu.as_str(),
            "" | "off" | "auto" | "cuda" | "coreml" | "vulkan"
        ) {
            return Err("gpu must be one of: off, auto, cuda, coreml, vulkan".into());
        }
        if !gpu.is_empty() {
            current.gpu = gpu;
        }
    }
    if let Some(language) = settings.language {
        if !language.is_empty() {
            current.language = language;
        }
    }
    if let Some(model) = settings.stt_model.filter(|id| !id.is_empty()) {
        current.engine = models::speech_engine_key(&model)
            .ok_or_else(|| format!("'{model}' is not a speech model"))?
            .to_string();
        current.stt_model = model;
    } else if let Some(engine) = settings.engine.filter(|key| !key.is_empty()) {
        if models::speech_engine_key(&current.stt_model) != Some(engine.as_str()) {
            return Err("The engine must match the selected speech model".into());
        }
        current.engine = engine;
    }
    if let Some(mode) = settings.insert_mode {
        if matches!(mode.as_str(), "auto" | "type" | "clipboard") {
            current.insert_mode = mode;
        }
    }
    if let Some(target) = settings.input_target {
        if !matches!(target.as_str(), "text" | "terminal") {
            return Err("input target must be text or terminal".into());
        }
        current.input_target = target;
    }
    if let Some(color) = settings.heatmap_color {
        if color.starts_with('#')
            && matches!(color.len(), 4 | 7 | 9)
            && color[1..].chars().all(|c| c.is_ascii_hexdigit())
        {
            current.heatmap_color = color;
        }
    }
    if let Some(value) = settings.vad_sensitivity {
        if (0.0..=1.0).contains(&value) {
            current.vad_sensitivity = value;
        }
    }
    if let Some(value) = settings.tinyasr_live {
        current.tinyasr_live = value;
    }
    if let Some(value) = settings.continuous {
        current.continuous = value;
    }
    if let Some(value) = settings.hold_to_talk {
        current.hold_to_talk = value;
    }
    if let Some(value) = settings.autostart {
        current.autostart = value;
    }
    if let Some(value) = settings.spoken_punctuation {
        current.spoken_punctuation = value;
    }
    if let Some(value) = settings.audio_feedback {
        current.audio_feedback = value;
    }
    if let Some(value) = settings.audio_feedback_volume {
        if (0.0..=1.0).contains(&value) {
            current.audio_feedback_volume = value;
        }
    }
    if let Some(value) = settings.handsfree_mode {
        current.handsfree_mode = value;
    }
    if let Some(words) = settings.wake_words {
        current.wake_words = normalize_wake_words(&words)
            .ok_or_else(|| "Enter at least one wake phrase".to_string())?;
    }
    if let Some(timeout) = settings.handsfree_silence_timeout_sec {
        current.handsfree_silence_timeout_sec = timeout.clamp(5, 300);
    }
    if let Some(value) = settings.voice_actions_enabled {
        current.voice_actions_enabled = value;
    }
    if let Some(restore) = settings.restore_clipboard {
        current.restore_clipboard = restore;
    }
    if let Some(url) = settings.local_polish_url {
        let url = url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err("the server address must start with http:// or https://".into());
        }
        current.local_polish_url = url.to_string();
    }
    if let Some(model) = settings.local_polish_model {
        current.local_polish_model = model.trim().to_string();
    }
    if let Some(model) = settings.builtin_polish_model {
        if !models::is_language_model(&model) {
            return Err(format!("'{model}' is not a polish model"));
        }
        current.builtin_polish_model = model;
    }
    if let Some(provider) = settings.polish_provider {
        if !matches!(
            provider.as_str(),
            "off" | "groq" | "local_server" | "built_in"
        ) {
            return Err("unsupported polish provider".into());
        }
        current.polish_provider = provider;
    }
    if let Some(check_updates) = settings.check_updates {
        current.check_updates = check_updates;
    }
    if let Some(mode) = settings.polish_mode {
        if matches!(mode.as_str(), "clean" | "bullets") {
            current.polish_mode = mode;
        }
    }
    if let Some(key) = settings.groq_api_key {
        current.groq_api_key = if key.trim().is_empty() {
            None
        } else {
            Some(key.trim().to_string())
        };
    }
    if let Some(model) = settings.groq_model {
        if !model.trim().is_empty() {
            current.groq_model = Some(model.trim().to_string());
        }
    }
    if let Some(position) = settings.dock_position {
        if matches!(
            position.as_str(),
            "bottom_right" | "bottom_center" | "bottom_left" | "top_right" | "top_left" | "custom"
        ) {
            current.dock_position = position;
        }
    }
    if let Some(modes) = settings.modes {
        current.modes = validated_modes(modes)?;
    }
    if let Some(value) = settings.edit_by_voice {
        current.edit_by_voice = value;
    }
    if let Some(value) = settings.pause_media {
        current.pause_media = value;
    }
    if let Some(value) = settings.keep_audio {
        current.keep_audio = value;
    }
    if let Some(visibility) = settings.dock_visibility {
        if matches!(visibility.as_str(), "always" | "while_dictating" | "never") {
            current.dock_visibility = visibility;
        }
    }
    Ok(current)
}

const MAX_MODES: usize = 40;
const MAX_MODE_PROMPT: usize = 4000;

/// Trims the modes and refuses ones the polish could not use.
fn validated_modes(
    modes: Vec<opendictate_core::text::Mode>,
) -> Result<Vec<opendictate_core::text::Mode>, String> {
    if modes.len() > MAX_MODES {
        return Err(format!("at most {MAX_MODES} modes"));
    }
    let mut seen = std::collections::HashSet::new();
    modes
        .into_iter()
        .map(|mut mode| {
            mode.id = mode.id.trim().to_string();
            mode.name = mode.name.trim().to_string();
            if mode.id.is_empty() || !seen.insert(mode.id.clone()) {
                return Err("every mode needs its own id".to_string());
            }
            if mode.name.is_empty() {
                return Err("every mode needs a name".to_string());
            }
            mode.apps = mode
                .apps
                .iter()
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
                .collect();
            mode.prompt = mode.prompt.trim().to_string();
            if mode.prompt.chars().count() > MAX_MODE_PROMPT {
                return Err(format!(
                    "the instructions of \"{}\" are longer than {MAX_MODE_PROMPT} characters",
                    mode.name
                ));
            }
            Ok(mode)
        })
        .collect()
}

/// A global hotkey swallows its key everywhere. Shift alone is not enough of
/// a modifier: Shift+A would toggle dictation whenever the user types a
/// capital A. F13–F24 exist on no ordinary keyboard row, so they may stand
/// alone, and the F-keys are not typing keys, so any modifier will do.
/// Double-tap gestures (`double:*`) are validated where they are armed.
fn validate_hotkey(hotkey: &str) -> Result<(), String> {
    let hotkey = hotkey.trim();
    if hotkey.is_empty() {
        return Err("hotkey cannot be empty".into());
    }
    if hotkey.starts_with("double:") {
        return Ok(());
    }
    let mut strong_modifier = false;
    let mut shift = false;
    let mut key: Option<String> = None;
    for part in hotkey.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "shift" => shift = true,
            "ctrl" | "control" | "alt" | "option" | "super" | "meta" | "cmd" | "command"
            | "win" | "commandorcontrol" | "cmdorctrl" | "commandorctrl" | "cmdorcontrol" => {
                strong_modifier = true
            }
            _ => key = Some(part),
        }
    }
    let key = key.ok_or_else(|| "the hotkey needs a key besides its modifiers".to_string())?;
    let function_key = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| (1..=24).contains(n));
    match function_key {
        Some(13..=24) => Ok(()),
        Some(_) if strong_modifier || shift => Ok(()),
        Some(_) => Err(format!(
            "{} needs a modifier such as Ctrl or Alt",
            key.to_uppercase()
        )),
        None if strong_modifier => Ok(()),
        None if shift => Err(
            "Shift alone would trigger while typing. Add Ctrl, Alt or Super to the hotkey.".into(),
        ),
        None => Err("the hotkey needs a modifier such as Ctrl or Alt".into()),
    }
}

/// Cleans a comma-separated wake phrase list, or `None` when no phrase remains.
/// Without this check, a value like "," would silently enable the spotter's
/// built-in default phrases instead of what the user sees in Settings.
fn normalize_wake_words(words: &str) -> Option<String> {
    let mut phrases: Vec<String> = Vec::new();
    for phrase in words.split(',') {
        let phrase = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
        if !phrase.is_empty() && !phrases.iter().any(|p| p.eq_ignore_ascii_case(&phrase)) {
            phrases.push(phrase);
        }
    }
    (!phrases.is_empty()).then(|| phrases.join(", "))
}

/// All preference entry points use the same runtime transition and rollback.
/// Locks never span settings reads plus KWS/engine-cache access.
fn apply_settings(
    app: &AppHandle,
    state: &AppState,
    next: crate::state::Settings,
) -> Result<(), String> {
    apply_settings_with(app, state, next, false)
}

/// How a settings change treats the hotkey registration.
#[derive(Debug, PartialEq, Eq)]
enum HotkeyStep {
    /// Bound and unchanged.
    Keep,
    /// Must register; a failure rejects (and rolls back) the whole change.
    Register,
    /// Not bound since an earlier failure: try again, but a failure only
    /// warns, so an unrelated preference can still be saved.
    Retry,
}

fn hotkey_step(previous: &str, next: &str, bound: Option<&str>, requested: bool) -> HotkeyStep {
    if previous != next {
        HotkeyStep::Register
    } else if bound == Some(next) {
        HotkeyStep::Keep
    } else if requested {
        // The user picked this key again to retry it: tell them if it fails.
        HotkeyStep::Register
    } else {
        HotkeyStep::Retry
    }
}

/// Whether a failure to start Handsfree must reject the settings change.
/// Turning it on, or restarting a running listener for a new microphone or
/// wake phrase, is the change itself. A preference that was already on but is
/// not running (no microphone at login) is only retried.
fn handsfree_start_is_fatal(previous_on: bool, was_running: bool) -> bool {
    !previous_on || was_running
}

fn apply_settings_with(
    app: &AppHandle,
    state: &AppState,
    next: crate::state::Settings,
    hotkey_requested: bool,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let _transition = state
        .sessions
        .transition
        .lock()
        .map_err(|e| e.to_string())?;
    let previous = state.settings.lock().map_err(|e| e.to_string())?.clone();
    let mic_changed = previous.mic != next.mic;
    if mic_changed && state.user_dictation_active.load(Ordering::SeqCst) {
        return Err("stop the active recording before changing microphones".into());
    }
    let handsfree_running = state.handsfree_active.load(Ordering::SeqCst);
    let restart_handsfree =
        handsfree_running && (mic_changed || previous.wake_words != next.wake_words);
    // A hotkey that failed at startup has no binding yet. Every save retries
    // it, but only a change of the hotkey itself (or the user re-picking it)
    // may fail the save: otherwise one unavailable key would block every
    // other preference.
    let bound_hotkey = state.hotkey.lock().map_err(|e| e.to_string())?.clone();
    let hotkey_step = hotkey_step(
        &previous.hotkey,
        &next.hotkey,
        bound_hotkey.as_deref(),
        hotkey_requested,
    );
    let hotkey_changed = hotkey_step == HotkeyStep::Register;
    let autostart_changed = previous.autostart != next.autostart;
    *state.settings.lock().map_err(|e| e.to_string())? = next.clone();
    let result = (|| {
        match hotkey_step {
            HotkeyStep::Register => crate::hotkey::register(app, state, &next.hotkey)?,
            HotkeyStep::Retry => {
                if let Err(error) = crate::hotkey::register(app, state, &next.hotkey) {
                    log::warn!("hotkey {} is still unavailable: {error}", next.hotkey);
                }
            }
            HotkeyStep::Keep => {}
        }
        if autostart_changed {
            crate::autostart::set_enabled(app, next.autostart)?;
        }
        if handsfree_running && (!next.handsfree_mode || restart_handsfree) {
            dictation::stop_handsfree_locked(app, state)?;
        }
        if next.handsfree_mode && !state.handsfree_active.load(Ordering::SeqCst) {
            if let Err(error) = dictation::start_handsfree_locked(app, state) {
                if handsfree_start_is_fatal(previous.handsfree_mode, handsfree_running) {
                    return Err(error);
                }
                // The preference stays on and is saved; Handsfree is simply
                // not running (see `handsfree_running`).
                log::warn!("handsfree is still unavailable: {error}");
            }
        }
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        db::save_settings(&conn, &next).map_err(|e| e.to_string())?;
        Ok::<(), String>(())
    })();
    if let Err(error) = result {
        let mut rollback_errors = Vec::new();
        if state.handsfree_active.load(Ordering::SeqCst)
            && (!handsfree_running || restart_handsfree)
        {
            if let Err(e) = dictation::stop_handsfree_locked(app, state) {
                rollback_errors.push(e);
            }
        }
        *state.settings.lock().map_err(|e| e.to_string())? = previous.clone();
        if hotkey_changed && previous.hotkey != next.hotkey {
            if let Err(e) = crate::hotkey::register(app, state, &previous.hotkey) {
                rollback_errors.push(e);
            }
        }
        if autostart_changed {
            if let Err(e) = crate::autostart::set_enabled(app, previous.autostart) {
                rollback_errors.push(e);
            }
        }
        if handsfree_running && !state.handsfree_active.load(Ordering::SeqCst) {
            if let Err(e) = dictation::start_handsfree_locked(app, state) {
                rollback_errors.push(e);
            }
        }
        let _ = app.emit("settings-changed", serde_json::json!({}));
        return Err(if rollback_errors.is_empty() {
            error
        } else {
            format!("{error}; rollback errors: {}", rollback_errors.join("; "))
        });
    }
    if previous.gpu != next.gpu || previous.tinyasr_live != next.tinyasr_live {
        let _loading = state.stt_engine_load.lock().map_err(|e| e.to_string())?;
        *state.stt_engine.lock().map_err(|e| e.to_string())? = None;
        *state.streaming_engine.lock().map_err(|e| e.to_string())? = None;
        dictation::emit_models_status_changed();
    }
    if previous.wake_words != next.wake_words && !next.handsfree_mode {
        *state.kws_engine.lock().map_err(|e| e.to_string())? = None;
    }
    if previous.vad_sensitivity != next.vad_sensitivity {
        *state.vad.lock().map_err(|e| e.to_string())? = None;
    }
    if previous.dock_position != next.dock_position {
        let _ = app.emit("dock-position", next.dock_position.clone());
        crate::dock::reposition(app);
    }
    if previous.dock_visibility != next.dock_visibility {
        crate::dock::apply_visibility(app);
    }
    let builtin = |s: &crate::state::Settings| {
        (s.polish_provider == "built_in").then(|| s.builtin_polish_model.clone())
    };
    if builtin(&previous) != builtin(&next) {
        match builtin(&next) {
            // Load the model now rather than on the first dictation.
            Some(model) if models::is_model_installed(&model) => {
                opendictate_core::llm::warm_up(&model)
            }
            Some(_) => {}
            // Frees the memory the model held.
            None => opendictate_core::llm::stop(),
        }
    }
    let _ = app.emit("settings-changed", serde_json::json!({}));
    Ok(())
}

#[tauri::command]
pub async fn toggle_handsfree(enabled: bool, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _settings_update = state
            .sessions
            .settings_update
            .lock()
            .map_err(|e| e.to_string())?;
        let mut next = state.settings.lock().map_err(|e| e.to_string())?.clone();
        next.handsfree_mode = enabled;
        apply_settings(&app, &state, next)
    })
    .await
    .map_err(|e| format!("handsfree settings worker failed: {e}"))?
}

/// Whether the Handsfree listener is running right now. It can be off while
/// `settings.handsfree_mode` is on, for example when no microphone was
/// available at login; any settings change retries it.
#[tauri::command]
pub fn handsfree_running(state: State<AppState>) -> bool {
    state
        .handsfree_active
        .load(std::sync::atomic::Ordering::SeqCst)
}

#[cfg(test)]
mod settings_session_tests {
    use super::*;

    #[test]
    fn unavailable_polish_provider_rejects_entire_patch() {
        let original = crate::state::Settings::default();
        let patch = crate::state::SettingsPatch {
            handsfree_mode: Some(true),
            polish_provider: Some("bogus".into()),
            ..Default::default()
        };
        assert!(patched_settings(original.clone(), patch).is_err());
        assert!(!original.handsfree_mode);
    }

    #[test]
    fn input_target_defaults_to_text_and_accepts_only_supported_profiles() {
        let defaults = crate::state::Settings::default();
        assert_eq!(defaults.input_target, "text");
        let terminal = patched_settings(
            defaults.clone(),
            crate::state::SettingsPatch {
                input_target: Some("terminal".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(terminal.input_target, "terminal");
        assert!(patched_settings(
            defaults,
            crate::state::SettingsPatch {
                input_target: Some("unknown".into()),
                ..Default::default()
            }
        )
        .is_err());
    }

    #[test]
    fn only_speech_models_can_be_selected_and_their_engine_follows_the_catalog() {
        let choose = |id: &str| {
            patched_settings(
                Default::default(),
                crate::state::SettingsPatch {
                    stt_model: Some(id.to_string()),
                    ..Default::default()
                },
            )
        };
        for id in [
            models::KWS_MODEL_ID,
            models::VAD_MODEL_ID,
            models::CAPTION_MODEL_ID,
            models::DEFAULT_POLISH_MODEL_ID,
            "unknown",
        ] {
            assert!(choose(id).is_err(), "{id}");
        }
        assert_eq!(
            choose(models::WHISPER_BASE_MODEL_ID).unwrap().engine,
            "whisper"
        );
        assert!(patched_settings(
            Default::default(),
            crate::state::SettingsPatch {
                engine: Some("whisper".into()),
                ..Default::default()
            },
        )
        .is_err());
    }

    #[test]
    fn dock_visibility_accepts_only_known_modes() {
        let defaults = crate::state::Settings::default();
        assert_eq!(defaults.dock_visibility, "always");
        for mode in ["always", "while_dictating", "never"] {
            let patched = patched_settings(
                defaults.clone(),
                crate::state::SettingsPatch {
                    dock_visibility: Some(mode.into()),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(patched.dock_visibility, mode);
        }
        let ignored = patched_settings(
            defaults,
            crate::state::SettingsPatch {
                dock_visibility: Some("sometimes".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ignored.dock_visibility, "always");
    }

    #[test]
    fn wake_phrases_are_cleaned_and_an_empty_list_is_rejected() {
        assert_eq!(
            normalize_wake_words(" hey   dictate,,Computer , computer ").as_deref(),
            Some("hey dictate, Computer")
        );
        for empty in ["", "  ", ",", " , ,"] {
            assert_eq!(normalize_wake_words(empty), None);
            assert!(patched_settings(
                crate::state::Settings::default(),
                crate::state::SettingsPatch {
                    wake_words: Some(empty.into()),
                    ..Default::default()
                }
            )
            .is_err());
        }
    }

    #[test]
    fn an_unavailable_hotkey_only_blocks_changes_to_the_hotkey() {
        let key = "ctrl+alt+space";
        assert_eq!(hotkey_step(key, key, Some(key), false), HotkeyStep::Keep);
        // Failed at startup: other preferences retry it without failing.
        assert_eq!(hotkey_step(key, key, None, false), HotkeyStep::Retry);
        // Picking it again, or a new key, must report a failure.
        assert_eq!(hotkey_step(key, key, None, true), HotkeyStep::Register);
        assert_eq!(
            hotkey_step(key, "ctrl+k", Some(key), false),
            HotkeyStep::Register
        );
        assert_eq!(
            hotkey_step(key, "ctrl+k", None, false),
            HotkeyStep::Register
        );
    }

    #[test]
    fn handsfree_that_failed_at_login_is_retried_without_blocking_saves() {
        // Preference on, listener not running: retry only.
        assert!(!handsfree_start_is_fatal(true, false));
        // Turning it on is the change being made.
        assert!(handsfree_start_is_fatal(false, false));
        // A running listener restarted for a new mic or wake phrase.
        assert!(handsfree_start_is_fatal(true, true));
    }

    #[test]
    fn global_hotkeys_need_more_than_shift() {
        for ok in [
            "ctrl+alt+space",
            "cmd+shift+space",
            "super+d",
            "ctrl+shift+k",
            "f13",
            "F24",
            "shift+f13",
            "shift+f5",
            "ctrl+f1",
            "alt+f12",
            "double:fn",
            "double:shift",
        ] {
            assert!(validate_hotkey(ok).is_ok(), "{ok} should be accepted");
        }
        for bad in [
            "",
            "  ",
            "shift+a",
            "shift+space",
            "a",
            "space",
            "f5",
            "ctrl+alt",
            "shift",
        ] {
            assert!(validate_hotkey(bad).is_err(), "{bad} should be rejected");
        }
        assert!(patched_settings(
            crate::state::Settings::default(),
            crate::state::SettingsPatch {
                hotkey: Some("shift+a".into()),
                ..Default::default()
            }
        )
        .is_err());
    }

    #[test]
    fn reset_keeps_onboarding_and_the_api_key() {
        let current = crate::state::Settings {
            onboarded: true,
            groq_api_key: Some("key".into()),
            handsfree_mode: true,
            ..Default::default()
        };
        let reset = reset_settings_from(&current);
        assert!(reset.onboarded);
        assert_eq!(reset.groq_api_key.as_deref(), Some("key"));
        assert!(!reset.handsfree_mode);
    }

    #[test]
    fn patch_keeps_unrelated_runtime_preferences() {
        let original = crate::state::Settings {
            mic: Some("USB".into()),
            handsfree_mode: true,
            ..Default::default()
        };
        let patched = patched_settings(
            original,
            crate::state::SettingsPatch {
                audio_feedback: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(patched.mic.as_deref(), Some("USB"));
        assert!(patched.handsfree_mode && patched.audio_feedback);
    }
}

#[tauri::command]
pub async fn test_groq_api_key(api_key: String, model: Option<String>) -> Result<String, String> {
    // Network request: run on a blocking thread so the main thread (and the
    // whole UI) is not frozen for the duration of the API round-trip.
    tauri::async_runtime::spawn_blocking(move || {
        let config = opendictate_core::text::PolishConfig {
            provider: opendictate_core::text::PolishProvider::Groq,
            mode: opendictate_core::text::PolishMode::Clean,
            groq_api_key: Some(api_key),
            groq_model: model,
            ..Default::default()
        };
        opendictate_core::text::polish_text("um hello world this is a test like you know", &config)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("api key test task failed: {e}"))?
}

#[tauri::command]
pub async fn test_local_polish(url: String, model: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let config = opendictate_core::text::PolishConfig {
            provider: opendictate_core::text::PolishProvider::LocalServer,
            local_url: Some(url),
            local_model: Some(model),
            ..Default::default()
        };
        opendictate_core::text::polish_text("um hello world this is a test like you know", &config)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("local polish test task failed: {e}"))?
}

#[tauri::command]
pub async fn test_builtin_polish(model: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let config = opendictate_core::text::PolishConfig {
            provider: opendictate_core::text::PolishProvider::BuiltIn,
            builtin_model: Some(model),
            ..Default::default()
        };
        opendictate_core::text::polish_text("um hello world this is a test like you know", &config)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("built-in polish test task failed: {e}"))?
}

#[tauri::command]
pub async fn complete_onboarding(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _update = state
            .sessions
            .settings_update
            .lock()
            .map_err(|e| e.to_string())?;
        let mut settings = state.settings.lock().map_err(|e| e.to_string())?;
        let mut next = settings.clone();
        next.onboarded = true;
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        db::save_settings(&conn, &next).map_err(|e| e.to_string())?;
        *settings = next;
        let _ = app.emit("settings-changed", serde_json::json!({}));
        Ok(())
    })
    .await
    .map_err(|e| format!("onboarding completion failed: {e}"))?
}

/// Marks the entries whose recording was kept.
fn with_audio(
    state: &AppState,
    entries: Vec<crate::state::HistoryEntry>,
) -> Vec<crate::state::HistoryEntry> {
    let dir = &state.recordings_dir;
    if !dir.is_dir() {
        return entries;
    }
    entries
        .into_iter()
        .map(|mut entry| {
            entry.has_audio = crate::recordings::exists(dir, entry.id);
            entry
        })
        .collect()
}

#[tauri::command]
pub fn get_history(state: State<AppState>) -> Result<Vec<crate::state::HistoryEntry>, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    let entries = db::get_history(&conn).map_err(|e| e.to_string())?;
    drop(conn);
    Ok(with_audio(&state, entries))
}

/// The kept recording of a history entry, as a WAV file.
#[tauri::command]
pub async fn get_history_audio(id: i64, app: AppHandle) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        crate::recordings::read_bytes(&state.recordings_dir, id).map(tauri::ipc::Response::new)
    })
    .await
    .map_err(|e| format!("recording reader failed: {e}"))?
}

fn history_update_error(error: rusqlite::Error) -> String {
    match error {
        rusqlite::Error::QueryReturnedNoRows => "This dictation was deleted.".into(),
        other => other.to_string(),
    }
}

/// Transcribes a kept recording again and replaces the entry's text.
#[tauri::command]
pub async fn reprocess_history(
    id: i64,
    model_id: Option<String>,
    app: AppHandle,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let audio = crate::recordings::load(&state.recordings_dir, id)?;
        let text = dictation::transcribe_again(&app, &state, &audio, model_id.as_deref())?;
        {
            let conn = state.db.lock().map_err(|e| e.to_string())?;
            db::update_history(&conn, id, &text).map_err(history_update_error)?;
            let _ = app.emit(
                "history-updated",
                HistoryChange::Text {
                    id,
                    text: text.clone(),
                },
            );
        }
        Ok(text)
    })
    .await
    .map_err(|e| format!("transcription task failed: {e}"))?
}

/// The application the last dictation went into, for naming it in a mode.
#[tauri::command]
pub fn last_active_app(state: State<AppState>) -> Option<opendictate_core::text::ActiveApp> {
    state
        .last_active_app
        .lock()
        .ok()
        .and_then(|app| app.clone())
}

/// The focused application after `delay_ms`, so the user can switch to it
/// from Settings.
#[tauri::command]
pub async fn detect_active_app(delay_ms: u64) -> Option<opendictate_core::text::ActiveApp> {
    tauri::async_runtime::spawn_blocking(move || {
        std::thread::sleep(std::time::Duration::from_millis(delay_ms.min(10_000)));
        crate::active_app::active_app()
            .map(|(name, title)| opendictate_core::text::ActiveApp { name, title })
    })
    .await
    .ok()
    .flatten()
}

/// Older entries than the UI has loaded, for "Show older".
#[tauri::command]
pub fn get_history_before(
    before_id: i64,
    state: State<AppState>,
) -> Result<Vec<crate::state::HistoryEntry>, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    let entries =
        db::get_history_before(&conn, before_id, HISTORY_PAGE).map_err(|e| e.to_string())?;
    drop(conn);
    Ok(with_audio(&state, entries))
}

#[tauri::command]
pub async fn search_history(
    query: String,
    before_id: Option<i64>,
    app: AppHandle,
) -> Result<Vec<crate::state::HistoryEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        let entries = db::search_history(&conn, &query, before_id, HISTORY_PAGE as usize)
            .map_err(|e| e.to_string())?;
        drop(conn);
        Ok(with_audio(&state, entries))
    })
    .await
    .map_err(|e| format!("history search worker failed: {e}"))?
}

/// Matches the newest-entries page that `get_history` returns.
const HISTORY_PAGE: i64 = 500;

#[tauri::command]
pub fn delete_history(id: i64, state: State<AppState>) -> Result<(), String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    // Keep the entry available for a retry when the recording is locked.
    crate::recordings::remove(&state.recordings_dir, id)
        .map_err(|e| format!("Could not delete the recording: {e}"))?;
    db::delete_history(&conn, id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_history(id: i64, text: String, state: State<AppState>) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("history text cannot be empty".to_string());
    }
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    db::update_history(&conn, id, text).map_err(history_update_error)
}

#[tauri::command]
pub fn clear_history(state: State<AppState>) -> Result<(), String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    crate::recordings::remove_all(&state.recordings_dir)
        .map_err(|e| format!("Could not clear all recordings: {e}"))?;
    db::clear_history(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_dictionary(state: State<AppState>) -> Result<Vec<crate::state::DictEntry>, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    db::get_dictionary(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_dictionary_word(word: String, state: State<AppState>) -> Result<bool, String> {
    let word = word.trim().to_string();
    if word.is_empty() {
        return Err("word cannot be empty".to_string());
    }
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    db::add_dictionary_word(&conn, &word).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_dictionary_word(word: String, state: State<AppState>) -> Result<(), String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    db::remove_dictionary_word(&conn, &word).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_snippets(state: State<AppState>) -> Result<Vec<crate::state::SnippetEntry>, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    db::list_snippets(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_snippet(trigger: String, text: String, state: State<AppState>) -> Result<(), String> {
    let trigger = trigger.trim().to_string();
    let text = text.trim().to_string();
    if trigger.is_empty() || text.is_empty() {
        return Err("snippet trigger and text are required".to_string());
    }
    if !opendictate_core::text::is_single_word(&trigger) {
        return Err("snippet trigger must be a single word".to_string());
    }
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    if !db::add_snippet(&conn, &trigger, &text).map_err(|e| e.to_string())? {
        return Err(format!("a snippet named \"{trigger}\" already exists"));
    }
    Ok(())
}

#[tauri::command]
pub fn update_snippet(
    id: i64,
    trigger: String,
    text: String,
    state: State<AppState>,
) -> Result<(), String> {
    let trigger = trigger.trim().to_string();
    let text = text.trim().to_string();
    if trigger.is_empty() || text.is_empty() {
        return Err("snippet trigger and text are required".to_string());
    }
    if !opendictate_core::text::is_single_word(&trigger) {
        return Err("snippet trigger must be a single word".to_string());
    }
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    if !db::update_snippet(&conn, id, &trigger, &text).map_err(|e| e.to_string())? {
        return Err(format!("a snippet named \"{trigger}\" already exists"));
    }
    Ok(())
}

#[tauri::command]
pub fn remove_snippet(id: i64, state: State<AppState>) -> Result<(), String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    db::remove_snippet(&conn, id).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(serde::Deserialize)]
pub struct SnippetImport {
    trigger: String,
    text: String,
}

#[tauri::command]
pub fn import_snippets(contents: String, state: State<AppState>) -> Result<usize, String> {
    let entries: Vec<SnippetImport> =
        serde_json::from_str(&contents).map_err(|e| format!("invalid snippets JSON: {e}"))?;
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    let valid = entries.iter().filter_map(|entry| {
        let trigger = entry.trigger.trim();
        let text = entry.text.trim();
        (!text.is_empty() && opendictate_core::text::is_single_word(trigger))
            .then_some((trigger, text))
    });
    db::add_snippets(&conn, valid).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_dictionary(app: AppHandle, state: State<AppState>) -> Result<String, String> {
    let words = {
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        db::get_dictionary(&conn).map_err(|e| e.to_string())?
    };
    let exports_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("exports");
    std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;
    let path = exports_dir.join(format!("dictionary-{}.txt", db::now_timestamp()));
    let contents = words
        .into_iter()
        .map(|entry| entry.word)
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&path, contents).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn export_snippets(app: AppHandle, state: State<AppState>) -> Result<String, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    let entries = db::list_snippets(&conn).map_err(|e| e.to_string())?;
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let exports_dir = data_dir.join("exports");
    std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;
    let path = exports_dir.join(format!("snippets-{}.json", db::now_timestamp()));
    let contents = serde_json::to_string_pretty(&entries).map_err(|e| e.to_string())?;
    std::fs::write(&path, contents).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn paste_clipboard(text: String, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || insert_from_ui(&app, &text))
        .await
        .map_err(|e| format!("insertion task failed: {e}"))?
}

fn insert_from_ui(app: &AppHandle, text: &str) -> Result<(), String> {
    crate::inject::with_external_focus(app, || crate::inject::inject_text(app, text, "auto"))?;
    let state = app.state::<AppState>();
    *state.last_inserted.lock().map_err(|e| e.to_string())? = Some(text.to_owned());
    // History re-insert and snippet testing replace the backend's undo slot
    // too, so tell the main window what is now the last inserted text.
    let _ = app.emit(
        "transcript",
        serde_json::json!({
            "text": text,
            "injected": true,
            "copied": false,
            "duration_ms": 0,
        }),
    );
    Ok(())
}

#[tauri::command]
pub async fn test_snippet(text: String, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        // Read before insertion overwrites the clipboard, exactly like a
        // spoken snippet. Use the same cross-platform reader as dictation so
        // Wayland gets the wl-paste fallback. Copy remains literal.
        let clipboard = crate::inject::user_clipboard(&app);
        let expanded = opendictate_core::text::expand_snippet_template(&text, clipboard.as_deref());
        insert_from_ui(&app, &expanded)
    })
    .await
    .map_err(|e| format!("snippet test task failed: {e}"))?
}

#[tauri::command]
pub async fn copy_text(text: String, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::inject::copy_to_system_clipboard(&app, &text)
    })
    .await
    .map_err(|e| format!("clipboard task failed: {e}"))?
}

#[tauri::command]
pub async fn undo_last_insert(app: AppHandle) -> Result<(), String> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut last = state.last_inserted.lock().map_err(|e| e.to_string())?;
        undo_when_available(&mut last, || {
            crate::inject::with_external_focus(&app, || crate::inject::undo_in_target(&app))
        })?;
        let _ = app.emit("last-insert-undone", serde_json::json!({}));
        Ok(())
    })
    .await
    .map_err(|e| format!("undo task failed: {e}"))?;
    result
}

fn undo_when_available(
    last: &mut Option<String>,
    undo: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if last.is_none() {
        return Err("nothing to undo".into());
    }
    undo()?;
    *last = None;
    Ok(())
}

#[tauri::command]
pub fn word_stats(state: State<AppState>) -> Result<crate::state::WordStats, String> {
    use crate::state::{DayWords, WordStats};
    use std::collections::HashMap;

    let conn = state.db.lock().map_err(|e| e.to_string())?;
    let rows = db::word_stats(&conn).map_err(|e| e.to_string())?;
    let total_sessions: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(sessions), 0) FROM daily_stats",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;

    let mut by_day: HashMap<String, u64> = HashMap::new();
    let mut total_words: u64 = 0;
    let mut best_day: Option<String> = None;
    let mut best_words: u64 = 0;
    for (day, words) in &rows {
        let words = *words as u64;
        total_words += words;
        by_day.insert(day.clone(), words);
        if words > best_words {
            best_words = words;
            best_day = Some(day.clone());
        }
    }
    let total_sessions = total_sessions as u64;

    let streak_days = current_streak(&by_day, chrono_day_offset);

    Ok(WordStats {
        daily: by_day
            .into_iter()
            .map(|(day, words)| DayWords { day, words })
            .collect(),
        total_words,
        total_sessions,
        streak_days,
        best_day,
        best_words,
    })
}

#[tauri::command]
pub fn reset_word_stats(state: State<AppState>) -> Result<(), String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    db::reset_word_stats(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn export_history(
    kind: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    // Disk IO + serialization: keep off the main thread via spawn_blocking.
    // The DB guard is confined to this scope (it is not Send) so the future
    // stays Send across the await below.
    let entries = {
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        db::get_all_history(&conn).map_err(|e| e.to_string())?
    };
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;

    tauri::async_runtime::spawn_blocking(move || {
        let exports_dir = data_dir.join("exports");
        std::fs::create_dir_all(&exports_dir).map_err(|e| e.to_string())?;

        let ext = match kind.as_str() {
            "json" => "json",
            "csv" => "csv",
            other => return Err(format!("unsupported export format '{other}'")),
        };
        let path = exports_dir.join(format!("history-{}.{ext}", db::now_timestamp()));

        let contents = match ext {
            "json" => serde_json::to_string_pretty(&entries).map_err(|e| e.to_string())?,
            _ => csv_contents(&entries),
        };

        std::fs::write(&path, contents).map_err(|e| e.to_string())?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| format!("export task failed: {e}"))?
}

fn csv_contents(entries: &[crate::state::HistoryEntry]) -> String {
    let mut out = String::from("id,text,created_at,duration_ms,source\n");
    for e in entries {
        let text = e.text.replace('"', "\"\"");
        out.push_str(&format!(
            "{},\"{}\",{},{},\"{}\"\n",
            e.id,
            text,
            e.created_at,
            e.duration_ms,
            e.source.replace('"', "\"\"").replace(['\n', '\r'], " ")
        ));
    }
    out
}

fn current_streak(
    by_day: &std::collections::HashMap<String, u64>,
    day_offset: impl Fn(i64) -> String,
) -> u64 {
    let mut offset = if by_day.get(&day_offset(0)).copied().unwrap_or(0) > 0 {
        0
    } else {
        1
    };
    let mut days = 0;
    while by_day.get(&day_offset(-offset)).copied().unwrap_or(0) > 0 {
        days += 1;
        offset += 1;
    }
    days
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::HistoryEntry;

    #[test]
    fn failed_undo_can_be_retried() {
        let mut last = Some("inserted text".into());
        assert!(undo_when_available(&mut last, || Err("focus blocked".into())).is_err());
        assert_eq!(last.as_deref(), Some("inserted text"));
        undo_when_available(&mut last, || Ok(())).unwrap();
        assert!(last.is_none());
        assert!(undo_when_available(&mut last, || panic!("must not issue another undo")).is_err());
    }

    #[test]
    fn an_empty_today_does_not_break_yesterdays_streak() {
        let mut days = std::collections::HashMap::from([("-1".into(), 5), ("-2".into(), 2)]);
        assert_eq!(current_streak(&days, |n| n.to_string()), 2);
        days.insert("0".into(), 0);
        assert_eq!(current_streak(&days, |n| n.to_string()), 2);
        days.insert("0".into(), 3);
        assert_eq!(current_streak(&days, |n| n.to_string()), 3);
    }

    #[test]
    fn csv_escapes_quotes_and_newlines() {
        let entries = vec![
            HistoryEntry {
                id: 1,
                text: "say \"hi\"".to_string(),
                created_at: "1724000000".to_string(),
                duration_ms: 1200,
                source: "hotkey".to_string(),
                has_audio: false,
            },
            HistoryEntry {
                id: 2,
                text: "line1\nline2, with comma".to_string(),
                created_at: "1724000001".to_string(),
                duration_ms: 800,
                source: "continuous".to_string(),
                has_audio: false,
            },
        ];
        let csv = csv_contents(&entries);
        assert_eq!(
            csv,
            "id,text,created_at,duration_ms,source\n\
             1,\"say \"\"hi\"\"\",1724000000,1200,\"hotkey\"\n\
             2,\"line1\nline2, with comma\",1724000001,800,\"continuous\"\n"
        );
    }
}

/// Local calendar date `days` from today (`days` negative → past). Uses the
/// OS timezone so "today" matches the day bucketing in `daily_stats`
/// (`date(created_at, 'unixepoch', 'localtime')`) and the frontend heatmap
/// grid, which both build keys in local time. The previous epoch-days/UTC
/// civil-date math disagreed with local dates for anyone not in UTC.
fn chrono_day_offset(days: i64) -> String {
    use chrono::Datelike;
    let local_date = chrono::Local::now().date_naive() + chrono::Duration::days(days);
    format!(
        "{:04}-{:02}-{:02}",
        local_date.year(),
        local_date.month(),
        local_date.day()
    )
}
