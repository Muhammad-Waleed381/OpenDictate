use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use opendictate_core::audio::headset::{headset_in_use, Headset};
use opendictate_core::audio::vad::{
    apply_vad, sensitivity_to_energy_threshold, sensitivity_to_silero_threshold, SileroVad,
};
use opendictate_core::stt::engine::{ModelKind, SttEngine};
use opendictate_core::stt::models;
use opendictate_core::stt::streaming::StreamingRecognizer;
use tauri::{AppHandle, Emitter, Manager};

use crate::recording_queue::RecordingQueue;
use crate::session::{submit_after_insert, NoiseGate, SpeechBuffer, WorkToken};
use crate::state::{
    AppState, HistoryChange, HistoryEntry, KeptAudio, StreamingPipe, TranscriptResult,
};
use crate::{db, dock, inject, notify};

const MAX_OFFLINE_SAMPLES: usize = 110 * 16_000;
/// A manual recording that reaches this length has its front, up to a quiet
/// moment, transcribed in the background while the user keeps talking.
const LONG_RECORDING_PART_SAMPLES: usize = 60 * 16_000;
const CONTINUOUS_BACKLOG: usize = 2;
const MIC_RETRY_INTERVAL: Duration = Duration::from_secs(2);
const ERROR_DISPLAY: Duration = Duration::from_millis(2600);

pub struct QueuedAudio {
    audio: Vec<f32>,
    finish: bool,
    response: Option<mpsc::SyncSender<Result<TranscriptResult, String>>>,
}

/// The parts of a long manual recording handed to a background decoder.
pub struct LongRecording {
    wake: mpsc::SyncSender<()>,
    queue: Arc<Mutex<RecordingQueue>>,
    worker: std::thread::JoinHandle<EarlierParts>,
    unqueued: Vec<f32>,
}

/// What the background decoder made of the parts it was given.
#[derive(Default)]
struct EarlierParts {
    text: String,
    duration_ms: u64,
    failure: Option<String>,
    audio: Option<crate::recordings::LongAudio>,
    audio_failure: Option<String>,
}

impl LongRecording {
    /// Waits for every part already handed over and returns their text.
    fn finish(self) -> Result<(EarlierParts, Vec<f32>), String> {
        drop(self.wake);
        let parts = self
            .worker
            .join()
            .map_err(|_| "transcribing the start of the recording failed".to_string())?;
        Ok((parts, self.unqueued))
    }
}

fn spawn_long_recording(app: &AppHandle, token: WorkToken) -> Result<LongRecording, String> {
    let (wake, receiver) = mpsc::sync_channel(1);
    let queue = Arc::new(Mutex::new(RecordingQueue::default()));
    let worker_queue = Arc::clone(&queue);
    let app = app.clone();
    let worker = std::thread::Builder::new()
        .name("opendictate-long-recording".into())
        .spawn(move || {
            let state = state_from_app(&app);
            let mut parts = EarlierParts::default();
            if state.settings.lock().map(|s| s.keep_audio).unwrap_or(false) {
                match crate::recordings::LongAudio::new() {
                    Ok(audio) => parts.audio = Some(audio),
                    Err(error) => parts.audio_failure = Some(error.to_string()),
                }
            }
            while receiver.recv().is_ok() {
                while work_current(&state, token) {
                    let next = worker_queue
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .pop();
                    match next {
                        Ok(Some(audio)) => decode_part(&state, token, &audio, &mut parts),
                        Ok(None) => break,
                        Err(error) => {
                            parts.failure.get_or_insert_with(|| error.to_string());
                            return parts;
                        }
                    }
                }
            }
            parts
        })
        .map_err(|e| format!("failed to start long-recording transcription: {e}"))?;
    Ok(LongRecording {
        wake,
        queue,
        worker,
        unqueued: Vec::new(),
    })
}

fn decode_part(state: &AppState, token: WorkToken, audio: &[f32], parts: &mut EarlierParts) {
    if let Some(kept) = parts.audio.as_mut() {
        if let Err(error) = kept.append(audio) {
            parts.audio = None;
            parts.audio_failure = Some(error.to_string());
        }
    }
    let result = (|| -> Result<_, String> {
        ensure_current(state, token)?;
        let _inference = state.sessions.inference.lock().map_err(|e| e.to_string())?;
        ensure_current(state, token)?;
        let speech = speech_audio(state, audio, false)?;
        let raw = if speech.is_empty() {
            String::new()
        } else {
            transcribe_utterance(state, &speech)?
        };
        Ok((raw, speech.len() as u64 * 1000 / 16_000))
    })();
    parts.add_result(result);
}

impl EarlierParts {
    fn add_result(&mut self, result: Result<(String, u64), String>) {
        match result {
            Ok((text, duration_ms)) => {
                let text = text.trim();
                if !text.is_empty() {
                    if !self.text.is_empty() {
                        self.text.push(' ');
                    }
                    self.text.push_str(text);
                }
                self.duration_ms += duration_ms;
            }
            Err(error) => {
                self.failure.get_or_insert(error);
            }
        }
    }
}

/// Hands the front of a long manual recording to the background decoder.
/// An error asks the caller to finish the current recording with its tail.
fn hand_off_long_part(app: &AppHandle, state: &AppState, token: WorkToken) -> Result<(), String> {
    // Under the transition lock, a stop cannot take the recording halfway.
    let _transition = state
        .sessions
        .transition
        .lock()
        .map_err(|e| e.to_string())?;
    if !state.sessions.current(token) || !state.user_dictation_active.load(Ordering::SeqCst) {
        return Ok(());
    }
    let mut long = state.long_recording.lock().map_err(|e| e.to_string())?;
    if long.is_none() {
        *long = Some(spawn_long_recording(app, token)?);
    }
    let recording = long.as_mut().unwrap();
    if recording.worker.is_finished() {
        return Err("the transcription worker stopped".into());
    }
    let part = state
        .recorder
        .take_front_at_quiet(LONG_RECORDING_PART_SAMPLES);
    if part.is_empty() {
        return Ok(());
    }
    let queued = recording
        .queue
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(part);
    if let Err((error, part)) = queued {
        recording.unqueued = part;
        return Err(format!("could not buffer more audio: {error}"));
    }
    match recording.wake.try_send(()) {
        Ok(()) | Err(mpsc::TrySendError::Full(())) => Ok(()),
        Err(mpsc::TrySendError::Disconnected(())) => Err("the transcription worker stopped".into()),
    }
}

pub fn state_from_app(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

pub fn recording_status(state: &AppState) -> serde_json::Value {
    let recording = state.user_dictation_active.load(Ordering::SeqCst);
    let feedback = recording.then(|| {
        if state.is_test_mode() {
            "test"
        } else if state.is_streaming_active() {
            let live = state
                .stream
                .lock()
                .ok()
                .and_then(|stream| stream.as_ref().map(|pipe| pipe.live));
            if live == Some(true) {
                "live"
            } else {
                "pauses"
            }
        } else if state.continuous.load(Ordering::SeqCst) {
            "pauses"
        } else {
            "after_stop"
        }
    });
    serde_json::json!({ "recording": recording, "feedback": feedback })
}

fn selected_model_id(state: &AppState) -> String {
    state
        .settings
        .lock()
        .map(|s| {
            if s.stt_model.is_empty() {
                models::STT_MODEL_ID.to_string()
            } else {
                s.stt_model.clone()
            }
        })
        .unwrap_or_else(|_| models::STT_MODEL_ID.to_string())
}

fn desired_provider(state: &AppState) -> opendictate_core::stt::provider::Provider {
    let mode = state
        .settings
        .lock()
        .map(|s| s.gpu.clone())
        .unwrap_or_default();
    opendictate_core::stt::provider::resolve(&mode)
}

fn sensitivity(state: &AppState) -> f32 {
    state
        .settings
        .lock()
        .map(|s| s.vad_sensitivity)
        .unwrap_or(0.5)
}

fn play_sound(state: &AppState, event: crate::audio::SoundEvent) {
    let (enabled, volume) = state
        .settings
        .lock()
        .map(|s| (s.audio_feedback, s.audio_feedback_volume))
        .unwrap_or((false, 0.5));
    if enabled {
        crate::audio::play_event(volume, event);
    }
}

fn start_capture(state: &AppState) -> Result<(), String> {
    let (mic, handsfree) = {
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        (settings.mic.clone(), settings.handsfree_mode)
    };
    match mic {
        Some(name) if !name.is_empty() && name != "default" => {
            state.recorder.start_with_name(&name)
        }
        _ => match automatic_headset(handsfree) {
            Some(headset) => state.recorder.start_with_name(&headset.id),
            None => state.recorder.start(),
        },
    }
    .map_err(|e| e.to_string())
}

/// The Bluetooth headset the automatic microphone choice would record from,
/// Not in Handsfree mode: it keeps the microphone open,
/// which would hold the headset in its low-quality call mode.
pub(crate) fn automatic_headset(handsfree: bool) -> Option<Headset> {
    if handsfree {
        None
    } else {
        headset_in_use()
    }
}

fn cancel_capture(state: &AppState) -> Result<(), String> {
    match state.recorder.cancel() {
        Ok(()) => Ok(()),
        // Cancelling in-flight inference is valid after capture has stopped.
        Err(opendictate_core::CoreError::Audio(message))
            if message == "no recording in progress" =>
        {
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

fn work_current(state: &AppState, token: WorkToken) -> bool {
    state.sessions.current(token)
        && (token.handsfree_generation.is_none()
            || (state.handsfree_active.load(Ordering::SeqCst)
                && !state.user_dictation_active.load(Ordering::SeqCst)))
}

fn ensure_current(state: &AppState, token: WorkToken) -> Result<(), String> {
    if work_current(state, token) {
        Ok(())
    } else {
        Err("dictation session was cancelled or replaced".to_string())
    }
}

fn report_error(app: &AppHandle, state: &AppState, token: WorkToken, error: &str) {
    if let Ok(_commit) = state.sessions.commit_guard(token) {
        if !work_current(state, token) {
            return;
        }
        dock::set_state(app, "error", Some(error));
        let _ = app.emit("dictation-error", serde_json::json!({ "message": error }));
        notify::notify("Dictation error", error);
        play_sound(state, crate::audio::SoundEvent::Error);
        restore_dock_after(app, token, ERROR_DISPLAY);
    }
}

/// Returns the dock to the session's resting state once a temporary state has
/// been shown. Nothing else leaves "error" or "inserted" while Handsfree idles.
fn restore_dock_after(app: &AppHandle, token: WorkToken, delay: Duration) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let state = state_from_app(&app);
        if let Ok(_commit) = state.sessions.commit_guard(token) {
            restore_dock(&app, &state);
        };
    });
}

pub fn start(app: &AppHandle, state: &AppState, test: bool) -> Result<(), String> {
    let _transition = state
        .sessions
        .transition
        .lock()
        .map_err(|e| e.to_string())?;
    if state.user_dictation_active.load(Ordering::SeqCst) {
        return Err("a dictation session is already active".to_string());
    }
    if state.sessions.is_finalizing() {
        return Err("Still transcribing the last recording. Try again in a moment.".to_string());
    }
    // The app exits right after an update installs; a recording started now
    // would be cut off.
    if crate::update::is_applying() {
        return Err(crate::update::APPLYING_MESSAGE.to_string());
    }
    let model_id = selected_model_id(state);
    if !test && !models::is_model_installed(&model_id) {
        return Err(format!(
            "Download '{model_id}' from the Models tab before dictating."
        ));
    }
    let token = state.sessions.invalidate();
    *state.recording_token.lock().map_err(|e| e.to_string())? = Some(token);
    state.handsfree_awake.store(false, Ordering::SeqCst);
    state.set_test_mode(test);
    state.set_continuous(false);
    state.set_streaming(false);
    state.caption_active.store(false, Ordering::SeqCst);
    *state.caption_stream.lock().map_err(|e| e.to_string())? = None;
    *state.stream.lock().map_err(|e| e.to_string())? = None;
    *state.long_recording.lock().map_err(|e| e.to_string())? = None;
    if let Err(error) = crate::session::begin_explicit_capture(
        state.recorder.is_recording(),
        || cancel_capture(state),
        || state.recorder.clear_buffer(),
        || start_capture(state),
    ) {
        *state.recording_token.lock().map_err(|e| e.to_string())? = None;
        state.set_test_mode(false);
        // The new token cancelled the timer that would have taken down an
        // "inserted" or "error" dock state; without this the dock stays on
        // screen in "Only while dictating" mode.
        restore_dock(app, state);
        return Err(error);
    }
    state.user_dictation_active.store(true, Ordering::SeqCst);

    let streaming = !test && uses_live_model(state, &model_id);
    let continuous =
        !test && !streaming && state.settings.lock().map(|s| s.continuous).unwrap_or(false);
    let setup = if streaming {
        spawn_streaming(app, state, token)
    } else if continuous {
        spawn_continuous_loop(app, state, token)
    } else {
        Ok(())
    };
    if let Err(error) = setup {
        state.sessions.invalidate();
        *state.recording_token.lock().map_err(|e| e.to_string())? = None;
        state.user_dictation_active.store(false, Ordering::SeqCst);
        state.set_test_mode(false);
        state.set_streaming(false);
        state.set_continuous(false);
        *state.stream.lock().map_err(|e| e.to_string())? = None;
        *state.continuous_queue.lock().map_err(|e| e.to_string())? = None;
        if !state.handsfree_active.load(Ordering::SeqCst) {
            let _ = state.recorder.cancel();
        }
        restore_dock(app, state);
        return Err(error);
    }
    dock::set_state(app, "listening", None);
    dock::set_caption(
        app,
        Some(if test {
            "testing microphone…"
        } else {
            "listening…"
        }),
    );
    if !test {
        notify::notify("Dictation on", "Recording — use your hotkey to stop");
        play_sound(state, crate::audio::SoundEvent::Listening);
        if state
            .settings
            .lock()
            .map(|s| s.pause_media)
            .unwrap_or(false)
        {
            crate::media::pause();
        }
        let worker_app = app.clone();
        std::thread::Builder::new()
            .name("opendictate-eager-warmup".into())
            .spawn(move || {
                let state = state_from_app(&worker_app);
                warmup_current_model(&state);
            })
            .ok();
    }
    spawn_level_emitter(app, state, token);
    if !test
        && !(streaming && models::speech_engine_key(&model_id) == Some("tinyasr"))
        && models::is_caption_model_ready()
    {
        spawn_caption_loop(app, state, token);
    }
    spawn_capture_guard(app, token, !streaming && !continuous, !test);
    let _ = app.emit("recording-changed", recording_status(state));
    // Starting from the dock's microphone button activates OpenDictate on
    // macOS. Hand the activation straight back so the application the user
    // is working in keeps the key window.
    crate::focus::ensure_external_focus(app);
    Ok(())
}

/// Stops the recording and transcribes it on the calling thread.
pub fn stop(app: &AppHandle, state: &AppState) -> Result<TranscriptResult, String> {
    stop_session(app, state, None)
}

/// The capture half of a stop: ends the recording under the transition lock
/// and returns at once. The session stays "finalizing" until the returned
/// value is finished or dropped, so a start in between is refused with
/// "Still transcribing" instead of queueing behind the decode.
pub fn begin_stop(app: &AppHandle, state: &AppState) -> Result<PendingStop, String> {
    begin_stop_session(app, state, None)
}

/// A stopped recording that has not been transcribed yet.
pub struct PendingStop {
    sessions: Arc<crate::session::SessionControl>,
    token: WorkToken,
    test: bool,
    was_streaming: bool,
    pipe: Option<StreamingPipe>,
    queue: Option<mpsc::SyncSender<QueuedAudio>>,
    long: Option<LongRecording>,
    audio: Option<Result<Vec<f32>, String>>,
}

impl Drop for PendingStop {
    fn drop(&mut self) {
        // Ends the finalizing state on every path, including an early error.
        self.sessions.end_finalizing(self.token);
    }
}

fn stop_session(
    app: &AppHandle,
    state: &AppState,
    expected: Option<WorkToken>,
) -> Result<TranscriptResult, String> {
    begin_stop_session(app, state, expected)?.finish(app, state)
}

fn begin_stop_session(
    app: &AppHandle,
    state: &AppState,
    expected: Option<WorkToken>,
) -> Result<PendingStop, String> {
    let transition = state
        .sessions
        .transition
        .lock()
        .map_err(|e| e.to_string())?;
    let token = state
        .recording_token
        .lock()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "no recording in progress".to_string())?;
    if expected.is_some_and(|t| t != token) {
        return Err("recording session changed".into());
    }
    if !state.user_dictation_active.load(Ordering::SeqCst) {
        return Err("no recording in progress".into());
    }
    state.sessions.begin_finalizing(token);
    let mut pending = PendingStop {
        sessions: Arc::clone(&state.sessions),
        token,
        test: state.is_test_mode(),
        was_streaming: state.is_streaming_active(),
        pipe: None,
        queue: None,
        long: None,
        audio: None,
    };
    let test = pending.test;
    state.set_continuous(false);
    state.set_streaming(false);
    state.caption_active.store(false, Ordering::SeqCst);
    *state.caption_stream.lock().map_err(|e| e.to_string())? = None;
    pending.pipe = state.stream.lock().map_err(|e| e.to_string())?.take();
    pending.queue = state
        .continuous_queue
        .lock()
        .map_err(|e| e.to_string())?
        .take();
    pending.long = state
        .long_recording
        .lock()
        .map_err(|e| e.to_string())?
        .take();
    let handsfree = state.handsfree_active.load(Ordering::SeqCst);
    pending.audio = Some(if let Some(pipe) = pending.pipe.as_mut() {
        // Join the capture producer before its final unread tail. Handsfree
        // resumes capture after this explicit boundary if it is still enabled.
        state
            .recorder
            .stop_since(&mut pipe.watermark)
            .map_err(|e| e.to_string())
    } else if handsfree && state.recorder.is_recording() {
        Ok(state.recorder.drain_buffer())
    } else {
        match state.recorder.stop() {
            Ok(audio) => Ok(audio),
            Err(error) if pending.long.is_some() => {
                log::warn!("long recording stop failed: {error}; recovering the retained buffer");
                Ok(state.recorder.drain_buffer())
            }
            Err(error) => Err(error.to_string()),
        }
    });
    state.user_dictation_active.store(false, Ordering::SeqCst);
    *state.recording_token.lock().map_err(|e| e.to_string())? = None;
    state.set_test_mode(false);
    crate::media::resume_paused();
    if !test && state.sessions.current(token) {
        dock::set_state(app, "transcribing", None);
        dock::set_caption(app, Some("finalizing…"));
    }
    let _ = app.emit(
        "recording-changed",
        serde_json::json!({ "recording": false }),
    );
    drop(transition);
    Ok(pending)
}

impl PendingStop {
    /// The transcription half of a stop. Runs outside every session lock; a
    /// cancel or a newer session invalidates its token, and the commit guard
    /// then discards the result exactly as before the split.
    pub fn finish(mut self, app: &AppHandle, state: &AppState) -> Result<TranscriptResult, String> {
        let token = self.token;
        let test = self.test;
        let was_streaming = self.was_streaming;
        if let Some(long) = self.long.take() {
            let result = finish_long_recording(app, state, token, long, self.audio.take());
            if let Err(error) = &result {
                report_error(app, state, token, error);
            }
            crate::focus::ensure_external_focus(app);
            return result;
        }
        // The continuous worker has already reported its own failures.
        let mut reported_by_worker = self.queue.is_some() && !test && !was_streaming;
        let result = (|| -> Result<TranscriptResult, String> {
            let audio = match self.audio.take() {
                Some(Ok(audio)) => audio,
                Some(Err(error)) => return Err(error),
                None => return Err("no recording in progress".into()),
            };
            let queue = self.queue.take();
            if test {
                return Ok(microphone_test_result(&audio));
            }
            if was_streaming {
                let pipe = self
                    .pipe
                    .take()
                    .ok_or_else(|| "streaming session is missing".to_string())?;
                pipe.recognizer.accept(&pipe.session, &audio);
                pipe.recognizer.finish(&pipe.session);
                let raw = pipe
                    .recognizer
                    .checked_result(&pipe.session)
                    .map_err(|e| e.to_string())?;
                let duration_ms = pipe.session.started_at.elapsed().as_millis() as u64;
                let _inference = state.sessions.inference.lock().map_err(|e| e.to_string())?;
                return finalize_transcript(
                    app,
                    state,
                    &raw,
                    duration_ms,
                    token,
                    true,
                    true,
                    &pipe.typed,
                );
            }
            if let Some(queue) = queue {
                let (sender, receiver) = mpsc::sync_channel(1);
                if queue
                    .send(QueuedAudio {
                        audio,
                        finish: true,
                        response: Some(sender),
                    })
                    .is_err()
                {
                    reported_by_worker = false;
                    return Err("continuous inference worker exited".to_string());
                }
                drop(queue);
                return match receiver.recv() {
                    Ok(result) => result,
                    Err(_) => {
                        reported_by_worker = false;
                        Err("continuous inference worker exited".to_string())
                    }
                };
            }
            process_utterance(app, state, &audio, token, false, true)
        })();
        if test && state.sessions.current(token) {
            restore_dock(app, state);
        }
        if let Err(error) = &result {
            if !reported_by_worker {
                report_error(app, state, token, error);
            }
        }
        // The session is over: hand the activation back to the application
        // the user is working in, in case the dock took it when the session
        // started.
        crate::focus::ensure_external_focus(app);
        result
    }
}

pub fn cancel(app: &AppHandle, state: &AppState) -> Result<(), String> {
    // Signal cancellation before waiting for a transition that may itself be
    // waiting for an in-flight decode. Stop retains the original recording token.
    state.sessions.invalidate();
    let _transition = state
        .sessions
        .transition
        .lock()
        .map_err(|e| e.to_string())?;
    state.sessions.invalidate();
    *state.recording_token.lock().map_err(|e| e.to_string())? = None;
    state.set_continuous(false);
    state.set_streaming(false);
    state.caption_active.store(false, Ordering::SeqCst);
    state.user_dictation_active.store(false, Ordering::SeqCst);
    state.set_test_mode(false);
    *state.stream.lock().map_err(|e| e.to_string())? = None;
    *state.caption_stream.lock().map_err(|e| e.to_string())? = None;
    *state.continuous_queue.lock().map_err(|e| e.to_string())? = None;
    *state.long_recording.lock().map_err(|e| e.to_string())? = None;
    let capture_result =
        if state.handsfree_active.load(Ordering::SeqCst) && state.recorder.is_recording() {
            state.recorder.clear_buffer();
            Ok(())
        } else {
            cancel_capture(state)
        };
    // State is already cleared; finish the UI/media handoff even if stopping
    // the capture device failed, or the app would look stuck in recording.
    crate::media::resume_paused();
    let _ = app.emit(
        "recording-changed",
        serde_json::json!({ "recording": false }),
    );
    restore_dock(app, state);
    capture_result
}

fn microphone_test_result(audio: &[f32]) -> TranscriptResult {
    TranscriptResult {
        text: if audio.iter().any(|s| s.abs() >= 0.0005) {
            "Microphone detected audio".into()
        } else {
            String::new()
        },
        duration_ms: audio.len() as u64 * 1000 / 16_000,
    }
}

/// Watches a recording for a failed microphone and, for a manual recording,
/// for its length. With `long_parts`, a long recording is decoded in parts
/// as it goes; otherwise (the microphone test) it ends before the capture
/// buffer fills.
fn spawn_capture_guard(app: &AppHandle, token: WorkToken, manual: bool, long_parts: bool) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(60));
        let state = state_from_app(&app);
        if !state.sessions.current(token) || !state.user_dictation_active.load(Ordering::SeqCst) {
            break;
        }
        let failed = !state.recorder.is_recording();
        if !failed
            && manual
            && long_parts
            && state.recorder.buffered_samples() >= LONG_RECORDING_PART_SAMPLES
        {
            match hand_off_long_part(&app, &state, token) {
                Ok(()) => continue,
                Err(error) => {
                    log::warn!("could not continue long recording: {error}");
                    notify::notify(
                        "Recording stopped",
                        "Could not buffer more audio. Finishing the audio already captured.",
                    );
                    let _ = app.emit(
                        "dictation-error",
                        serde_json::json!({
                            "message": "Could not buffer more audio. Finishing the recording."
                        }),
                    );
                    let _ = stop_session(&app, &state, Some(token));
                    break;
                }
            }
        }
        if failed || (manual && state.recorder.buffered_samples() >= MAX_OFFLINE_SAMPLES) {
            if failed {
                notify::notify("Microphone stopped", "Finishing the audio already captured. Check your microphone before recording again.");
            } else {
                notify::notify("Recording limit reached", "Finishing this recording before the 120-second audio buffer fills. Start a new recording to continue.");
            }
            let _ = app.emit(
                "recording-limit",
                serde_json::json!({ "reason": if failed { "capture-ended" } else { "duration" } }),
            );
            let _ = stop_session(&app, &state, Some(token));
            break;
        }
    });
}

/// Inference consumes a bounded queue while this producer keeps capture open.
/// A full queue stops capture visibly, then flushes all already-captured audio.
fn spawn_continuous_loop(
    app: &AppHandle,
    state: &AppState,
    token: WorkToken,
) -> Result<(), String> {
    let (sender, receiver) = mpsc::sync_channel::<QueuedAudio>(CONTINUOUS_BACKLOG);
    let worker_app = app.clone();
    std::thread::Builder::new()
        .name("opendictate-continuous-inference".into())
        .spawn(move || {
            while let Ok(work) = receiver.recv() {
                let state = state_from_app(&worker_app);
                let result =
                    process_utterance(&worker_app, &state, &work.audio, token, true, work.finish);
                if let Err(error) = &result {
                    report_error(&worker_app, &state, token, error);
                }
                if let Some(response) = work.response {
                    let _ = response.send(result);
                }
                if work.finish {
                    state.sessions.end_finalizing(token);
                    break;
                }
            }
        })
        .map_err(|e| format!("failed to start continuous inference: {e}"))?;
    *state.continuous_queue.lock().map_err(|e| e.to_string())? = Some(sender.clone());
    state.set_continuous(true);
    let app = app.clone();
    let capture_worker = move || {
        let mut silent_since = Instant::now();
        let mut utterance_started = Instant::now();
        let mut heard_sound = false;
        loop {
            std::thread::sleep(Duration::from_millis(60));
            let state = state_from_app(&app);
            let Ok(transition) = state.sessions.transition.lock() else {
                break;
            };
            if !state.sessions.current(token)
                || !state.continuous.load(Ordering::SeqCst)
                || !state.user_dictation_active.load(Ordering::SeqCst)
            {
                break;
            }
            if !state.recorder.is_recording() {
                break;
            }
            if state.recorder.current_rms() >= sensitivity_to_energy_threshold(sensitivity(&state))
            {
                silent_since = Instant::now();
                heard_sound = true;
            }
            let endpoint = silent_since.elapsed() >= Duration::from_millis(1400)
                && utterance_started.elapsed() >= Duration::from_millis(600);
            let buffer_full = state.recorder.buffered_samples() >= MAX_OFFLINE_SAMPLES;
            // A silent stretch has nothing to decode. Queueing it would fill the
            // backlog during a slow decode and end the session for no reason.
            // The audio stays buffered in case it held speech too quiet to meter.
            if !buffer_full && (!endpoint || !heard_sound) {
                continue;
            }
            let audio = state.recorder.drain_buffer();
            let work = QueuedAudio {
                audio,
                finish: false,
                response: None,
            };
            match sender.try_send(work) {
                Ok(()) => {
                    silent_since = Instant::now();
                    utterance_started = Instant::now();
                    heard_sound = false;
                }
                Err(mpsc::TrySendError::Full(mut work)) => {
                    let tail = if state.handsfree_active.load(Ordering::SeqCst) {
                        state.recorder.drain_buffer()
                    } else {
                        match state.recorder.stop() {
                            Ok(audio) => audio,
                            Err(error) => {
                                log::warn!("continuous capture stop failed: {error}; recovering the retained buffer");
                                state.recorder.drain_buffer()
                            }
                        }
                    };
                    work.audio.extend(tail);
                    work.finish = true;
                    state.sessions.begin_finalizing(token);
                    state.set_continuous(false);
                    state.caption_active.store(false, Ordering::SeqCst);
                    state.user_dictation_active.store(false, Ordering::SeqCst);
                    if let Ok(mut recording) = state.recording_token.lock() {
                        *recording = None;
                    }
                    if let Ok(mut q) = state.continuous_queue.lock() {
                        *q = None;
                    }
                    crate::media::resume_paused();
                    if state.sessions.current(token) {
                        dock::set_state(&app, "transcribing", None);
                        dock::set_caption(&app, Some("finalizing…"));
                    }
                    let _ = app.emit(
                        "recording-changed",
                        serde_json::json!({ "recording": false }),
                    );
                    notify::notify("Recording paused", "Transcription could not keep up. Finishing all captured audio; start again when processing completes.");
                    let _ = app.emit(
                        "recording-limit",
                        serde_json::json!({ "reason": "processing-backlog" }),
                    );
                    drop(transition);
                    let _ = sender.send(work);
                    break;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    drop(transition);
                    let _ = stop_session(&app, &state, Some(token));
                    break;
                }
            }
        }
    };
    std::thread::Builder::new()
        .name("opendictate-continuous-capture".into())
        .spawn(capture_worker)
        .map_err(|e| {
            state.set_continuous(false);
            if let Ok(mut queue) = state.continuous_queue.lock() {
                *queue = None;
            }
            format!("failed to start continuous capture: {e}")
        })?;
    Ok(())
}

fn uses_live_model(state: &AppState, id: &str) -> bool {
    models::is_streaming_model(id)
        || (models::speech_engine_key(id) == Some("tinyasr")
            && state.settings.lock().is_ok_and(|s| s.tinyasr_live))
}

pub fn warmup_current_model(state: &AppState) {
    let model_id = selected_model_id(state);
    if !models::is_model_installed(&model_id) {
        return;
    }
    if uses_live_model(state, &model_id) {
        let _ = warmup_streaming(state);
    } else {
        let _ = load_engine(state);
    }
    if models::is_vad_ready() {
        let _ = run_vad(state, &[0.0f32; 1600]);
    }
    // Starting a recording waits on this, so load it before the first one.
    if models::is_caption_model_ready() {
        let _ = caption_recognizer(state);
    }
}

pub fn warmup_streaming(state: &AppState) -> Result<Arc<StreamingRecognizer>, String> {
    let model_id = selected_model_id(state);
    let provider = desired_provider(state);
    let mut cache = state.streaming_engine.lock().map_err(|e| e.to_string())?;
    if let Some(existing) = cache.as_ref().filter(|e| e.model_id == model_id) {
        return Ok(Arc::clone(&existing.recognizer));
    }
    let recognizer = Arc::new(
        StreamingRecognizer::new_with_provider(
            &models::model_dir_for(&model_id),
            if models::speech_engine_key(&model_id) == Some("tinyasr") {
                Some("tinyasr")
            } else {
                Some("nemo_transducer")
            },
            provider,
        )
        .map_err(|e| e.to_string())?,
    );
    *cache = Some(crate::state::CachedStreamingEngine {
        model_id,
        recognizer: Arc::clone(&recognizer),
    });
    drop(cache);
    emit_models_status_changed();
    Ok(recognizer)
}

/// The Language setting as a multilingual streaming model's session tag
/// (Nemotron 3.5); `None` lets the model detect it.
fn streaming_language(state: &AppState) -> Option<String> {
    let language = state.settings.lock().ok()?.language.clone();
    models::streaming_language(&selected_model_id(state), &language)
}

fn spawn_streaming(app: &AppHandle, state: &AppState, token: WorkToken) -> Result<(), String> {
    let recognizer = warmup_streaming(state)?;
    let session = recognizer.create_session_with_language(
        dictionary_hotwords(&dictionary_terms(state)).as_deref(),
        streaming_language(state).as_deref(),
    );
    let live = live_typing_allowed(state);
    *state.stream.lock().map_err(|e| e.to_string())? = Some(StreamingPipe {
        token,
        recognizer,
        session,
        watermark: 0,
        total_fed: 0,
        live,
        phrase_held: false,
        typed: String::new(),
        dictionary: if live {
            dictionary_terms(state)
        } else {
            Vec::new()
        },
    });
    state.set_streaming(true);
    let app = app.clone();
    std::thread::Builder::new()
        .name("opendictate-streaming".into())
        .spawn(move || {
            loop {
                let state = state_from_app(&app);
                if !state.sessions.current(token)
                    || !state.is_streaming_active()
                    || !state.user_dictation_active.load(Ordering::SeqCst)
                {
                    break;
                }
                let Ok(mut guard) = state.stream.lock() else {
                    break;
                };
                let Some(pipe) = guard.as_mut().filter(|p| p.token == token) else {
                    break;
                };
                if !state.is_streaming_active() || !state.sessions.current(token) {
                    break;
                }
                // Watermark advance and waveform acceptance are one ownership step.
                let samples = state.recorder.take_since(&mut pipe.watermark);
                pipe.total_fed += samples.len();
                if !samples.is_empty() {
                    pipe.recognizer.accept(&pipe.session, &samples);
                    pipe.recognizer.drain(&pipe.session);
                }
                let raw = pipe.recognizer.result(&pipe.session);
                if !raw.is_empty() && !state.caption_active.load(Ordering::SeqCst) {
                    if let Ok(_commit) = state.sessions.commit_guard(token) {
                        if state.is_streaming_active() {
                            let _ = app.emit(
                                "partial",
                                serde_json::json!({ "text": raw, "streaming": true }),
                            );
                            dock::set_caption(&app, Some(&raw));
                        }
                    }
                }
                if pipe.live && !pipe.phrase_held && state.is_streaming_active() {
                    // With the stream locked: a stop waits for this insert and
                    // then knows exactly what the phrase has typed.
                    type_live(&app, &state, pipe, &raw, token);
                }
                if pipe.recognizer.is_endpoint(&pipe.session) {
                    let duration = pipe.session.started_at.elapsed().as_millis() as u64;
                    let typed = std::mem::take(&mut pipe.typed);
                    pipe.phrase_held = false;
                    // Reserve inference order before releasing the pipe; manual
                    // finalization cannot overtake this endpoint's final transcript.
                    let inference = state.sessions.inference.lock();
                    pipe.recognizer.reset(&mut pipe.session);
                    drop(guard);
                    let result = inference.map_err(|e| e.to_string()).and_then(|_inference| {
                        finalize_transcript(
                            &app, &state, &raw, duration, token, true, false, &typed,
                        )
                    });
                    if let Err(error) = result {
                        report_error(&app, &state, token, &error);
                    }
                } else {
                    drop(guard);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
        .map_err(|e| format!("failed to start streaming worker: {e}"))?;
    Ok(())
}

/// Words of a streaming phrase kept back from live typing. The last word may
/// still grow ("play" to "playing"), and the one before it can join it in a
/// spoken mark ("question mark") or a dictionary term.
const LIVE_HOLDBACK_WORDS: usize = 2;

/// A phrase starts typing once this many words are settled. With the words
/// held back it is then five words long, longer than any voice command that
/// has to be the whole phrase ("switch to previous tab").
const LIVE_MIN_WORDS: usize = 3;

/// Whether a streaming session types words while the user speaks. Copy-only
/// insertion has nowhere to type, and AI polish rewrites the finished phrase,
/// which does not exist yet. A mode in the Raw style turns polish off for its
/// application. Holding a shortcut with a modifier to talk would turn the
/// typed keys into shortcuts (Ctrl+Backspace erases a word).
fn live_typing_allowed(state: &AppState) -> bool {
    if insert_mode(state) == "clipboard" {
        return false;
    }
    let Ok((polish, held_modifier)) = state.settings.lock().map(|s| {
        (
            matches!(
                s.polish_provider.as_str(),
                "groq" | "local_server" | "built_in"
            ),
            s.hold_to_talk && s.hotkey.contains('+'),
        )
    }) else {
        return false;
    };
    if held_modifier {
        return false;
    }
    !polish
        || detect_active_app(state)
            .and_then(|active| matching_mode(state, &active))
            .is_some_and(|mode| mode.style == opendictate_core::text::ModeStyle::Raw)
}

/// The settled start of a streaming hypothesis and its word count: every
/// word but the last [`LIVE_HOLDBACK_WORDS`].
fn settled_prefix(raw: &str) -> Option<(&str, usize)> {
    let ends: Vec<usize> = raw
        .split_whitespace()
        .map(|word| word.as_ptr() as usize - raw.as_ptr() as usize + word.len())
        .collect();
    let settled = ends
        .len()
        .checked_sub(LIVE_HOLDBACK_WORDS)
        .filter(|&n| n > 0)?;
    Some((raw[..ends[settled - 1]].trim_start(), settled))
}

/// What is left to type of `target` after `typed`, when `target` continues it.
fn live_increment<'a>(typed: &str, target: &'a str) -> Option<&'a str> {
    target.strip_prefix(typed).filter(|rest| !rest.is_empty())
}

/// How to turn the typed text into `target`: the characters to erase from
/// its end, then the text to type.
fn live_correction<'a>(typed: &str, target: &'a str) -> (usize, &'a str) {
    let common = typed
        .chars()
        .zip(target.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let rest = target
        .char_indices()
        .nth(common)
        .map_or("", |(index, _)| &target[index..]);
    (typed.chars().count() - common, rest)
}

/// Whether a phrase opens like a voice command, a snippet or an edit of the
/// selection. Those act on the whole phrase, so it is not typed live.
fn starts_like_command(state: &AppState, settled: &str) -> bool {
    let actions = state
        .settings
        .lock()
        .map(|s| s.voice_actions_enabled)
        .unwrap_or(true);
    let prepared = prepare_transcript(settled, false, &[], actions);
    prepared.action.is_some()
        || prepared.snippet.is_some()
        || edit_instruction(state, settled, None).is_some()
}

/// Types the settled words of the phrase that the focused application does
/// not have yet, prepared as the finished phrase will be (spoken
/// punctuation, capitals, the dictionary). Holds the phrase back for good
/// when it opens like a command, when the recognizer revises words already
/// typed, or when an insert fails: the end of the phrase settles it.
fn type_live(
    app: &AppHandle,
    state: &AppState,
    pipe: &mut StreamingPipe,
    raw: &str,
    token: WorkToken,
) {
    let Some((settled, words)) = settled_prefix(raw) else {
        return;
    };
    if pipe.typed.is_empty() {
        if words < LIVE_MIN_WORDS {
            return;
        }
        if starts_like_command(state, settled) {
            pipe.phrase_held = true;
            return;
        }
    }
    let punctuation = state
        .settings
        .lock()
        .map(|s| s.spoken_punctuation)
        .unwrap_or(false);
    let text = normalize_transcript(settled, punctuation, &pipe.dictionary);
    let pending_space = state
        .continuous_tail
        .lock()
        .is_ok_and(|tail| *tail == Some(token));
    let target = segment_text(&text, pending_space);
    let Some(more) = live_increment(&pipe.typed, &target) else {
        if !target.starts_with(pipe.typed.as_str()) {
            pipe.phrase_held = true;
        }
        return;
    };
    let typed = state
        .sessions
        .commit_guard(token)
        .and_then(|_commit| inject::inject_text(app, more, &insert_mode(state)));
    match typed {
        Ok(()) => pipe.typed = target.into_owned(),
        Err(error) => {
            log::warn!("live typing stopped for this phrase: {error}");
            pipe.phrase_held = true;
        }
    }
}

fn caption_recognizer(state: &AppState) -> Result<Arc<StreamingRecognizer>, String> {
    let mut cache = state.caption_engine.lock().map_err(|e| e.to_string())?;
    if let Some(existing) = cache.as_ref() {
        return Ok(Arc::clone(&existing.recognizer));
    }
    let created = Arc::new(
        StreamingRecognizer::new_caption(&models::caption_model_dir())
            .map_err(|e| e.to_string())?,
    );
    *cache = Some(crate::state::CachedStreamingEngine {
        model_id: models::CAPTION_MODEL_ID.to_string(),
        recognizer: Arc::clone(&created),
    });
    Ok(created)
}

fn spawn_caption_loop(app: &AppHandle, state: &AppState, token: WorkToken) {
    let recognizer = match caption_recognizer(state) {
        Ok(recognizer) => recognizer,
        Err(error) => {
            log::warn!("captions unavailable: {error}");
            return;
        }
    };
    let session = recognizer.create_session(None);
    *state
        .caption_stream
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(StreamingPipe {
        token,
        recognizer,
        session,
        watermark: 0,
        total_fed: 0,
        live: false,
        phrase_held: false,
        typed: String::new(),
        dictionary: Vec::new(),
    });
    state.caption_active.store(true, Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            let state = state_from_app(&app);
            if !state.sessions.current(token)
                || !state.caption_active.load(Ordering::SeqCst)
                || !state.user_dictation_active.load(Ordering::SeqCst)
            {
                break;
            }
            let Ok(mut guard) = state.caption_stream.lock() else {
                break;
            };
            let Some(pipe) = guard.as_mut().filter(|p| p.token == token) else {
                break;
            };
            if !state.sessions.current(token) || !state.caption_active.load(Ordering::SeqCst) {
                break;
            }
            let samples = state.recorder.take_since(&mut pipe.watermark);
            pipe.total_fed += samples.len();
            if !samples.is_empty() {
                pipe.recognizer.accept(&pipe.session, &samples);
                pipe.recognizer.drain(&pipe.session);
            }
            let text = pipe.recognizer.result(&pipe.session);
            if !text.is_empty() {
                if let Ok(_commit) = state.sessions.commit_guard(token) {
                    if state.caption_active.load(Ordering::SeqCst) {
                        let _ = app.emit(
                            "partial",
                            serde_json::json!({ "text": text, "streaming": true }),
                        );
                        dock::set_caption(&app, Some(&text));
                    }
                }
            }
            drop(guard);
            std::thread::sleep(Duration::from_millis(100));
        }
        let state = state_from_app(&app);
        if let Ok(mut guard) = state.caption_stream.lock() {
            if guard.as_ref().is_some_and(|p| p.token == token) {
                *guard = None;
                if state.sessions.current(token) {
                    state.caption_active.store(false, Ordering::SeqCst);
                }
            }
        };
    });
}

fn spawn_level_emitter(app: &AppHandle, _state: &AppState, token: WorkToken) {
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            let state = state_from_app(&app);
            {
                let Ok(_commit) = state.sessions.commit_guard(token) else {
                    break;
                };
                if !state.user_dictation_active.load(Ordering::SeqCst) {
                    break;
                }
                let _ = app.emit(
                    "audio-level",
                    serde_json::json!({ "rms": state.recorder.current_rms() }),
                );
            }
            std::thread::sleep(Duration::from_millis(33));
        }
        let state = state_from_app(&app);
        if let Ok(_commit) = state.sessions.commit_guard(token) {
            let _ = app.emit("audio-level", serde_json::json!({ "rms": 0.0 }));
        };
    });
}

fn process_utterance(
    app: &AppHandle,
    state: &AppState,
    audio: &[f32],
    token: WorkToken,
    continuous: bool,
    finish: bool,
) -> Result<TranscriptResult, String> {
    ensure_current(state, token)?;
    let _inference = state.sessions.inference.lock().map_err(|e| e.to_string())?;
    ensure_current(state, token)?;
    let final_audio = speech_audio(state, audio, continuous)?;
    if final_audio.is_empty() {
        return finalize_transcript(app, state, "", 0, token, continuous, finish, "");
    }
    let duration_ms = final_audio.len() as u64 * 1000 / 16_000;
    ensure_current(state, token)?;
    let keep = !continuous
        && token.handsfree_generation.is_none()
        && state.settings.lock().map(|s| s.keep_audio).unwrap_or(false);
    *state.pending_audio.lock().map_err(|e| e.to_string())? =
        keep.then(|| (token, KeptAudio::Samples(final_audio.clone())));
    let raw = transcribe_utterance(state, &final_audio)?;
    finalize_transcript(app, state, &raw, duration_ms, token, continuous, finish, "")
}

fn finish_long_recording(
    app: &AppHandle,
    state: &AppState,
    token: WorkToken,
    long: LongRecording,
    tail: Option<Result<Vec<f32>, String>>,
) -> Result<TranscriptResult, String> {
    let (mut parts, unqueued) = long.finish()?;
    ensure_current(state, token)?;
    if !unqueued.is_empty() {
        decode_part(state, token, &unqueued, &mut parts);
    }
    match tail {
        Some(Ok(audio)) if !audio.is_empty() => decode_part(state, token, &audio, &mut parts),
        Some(Err(error)) => parts.add_result(Err(error)),
        _ => {}
    }
    ensure_current(state, token)?;

    if !state.settings.lock().map(|s| s.keep_audio).unwrap_or(false) {
        parts.audio = None;
        parts.audio_failure = None;
    }
    if let Some(error) = parts.audio_failure {
        log::warn!("could not keep the long recording: {error}");
        let _ = app.emit(
            "dictation-error",
            serde_json::json!({
                "message": "Could not keep the recording audio."
            }),
        );
    }

    if let Some(error) = parts.failure {
        let _commit = state.sessions.commit_guard(token)?;
        ensure_current(state, token)?;
        if parts.text.is_empty() && parts.audio.is_none() {
            return Err(format!("Transcription failed: {error}"));
        }
        // A transcript with gaps may change the meaning of a voice command.
        // Keep it in History for review without inserting or executing it.
        let recovered_text = !parts.text.is_empty();
        let history_id = insert_history_entry(
            app,
            state,
            HistoryEntry {
                id: 0,
                text: parts.text,
                created_at: db::now_timestamp(),
                duration_ms: parts.duration_ms,
                source: "hotkey".into(),
                has_audio: false,
            },
        )?;
        let kept_audio = parts.audio.is_some_and(|audio| {
            match save_history_audio(app, state, history_id, KeptAudio::Long(audio)) {
                Ok(kept) => kept,
                Err(error) => {
                    log::warn!("could not keep the long recording: {error}");
                    false
                }
            }
        });
        return Err(if recovered_text {
            format!("Transcription was incomplete. The recovered text is in History: {error}")
        } else if kept_audio {
            format!("Transcription failed. Reprocess the recording in History: {error}")
        } else {
            format!("Transcription failed: {error}")
        });
    }

    let _inference = state.sessions.inference.lock().map_err(|e| e.to_string())?;
    if let Some(audio) = parts.audio {
        let _commit = state.sessions.commit_guard(token)?;
        *state.pending_audio.lock().map_err(|e| e.to_string())? =
            Some((token, KeptAudio::Long(audio)));
    }
    let result = finalize_transcript(
        app,
        state,
        &parts.text,
        parts.duration_ms,
        token,
        false,
        true,
        "",
    );
    // Commands, silence and failed commits may leave the temporary audio unused.
    if let Ok(mut pending) = state.pending_audio.lock() {
        if pending.as_ref().is_some_and(|(owner, _)| *owner == token) {
            *pending = None;
        }
    }
    result
}

/// The speech in an utterance, trimmed by VAD. A manual recording in which
/// VAD hears nothing is kept whole, in case it held speech too quiet to
/// meter; a continuous one is dropped.
fn speech_audio(state: &AppState, audio: &[f32], continuous: bool) -> Result<Vec<f32>, String> {
    let speech = run_vad(state, audio).map_err(|e| e.to_string())?;
    Ok(if speech.has_speech {
        speech.trimmed_audio
    } else if !continuous && audio.len() >= 2400 {
        let trimmed = opendictate_core::audio::vad::apply_energy_vad_with_config(
            audio,
            &opendictate_core::audio::vad::VadConfig {
                energy_threshold: 0.0005,
                frame_size: 480,
                min_speech_frames: 1,
                hangover_frames: 15,
            },
        );
        if trimmed.has_speech {
            trimmed.trimmed_audio
        } else {
            audio.to_vec()
        }
    } else {
        Vec::new()
    })
}

/// Decodes a complete utterance with the selected model. Handsfree buffers
/// whole utterances even when that model is a streaming one, and a streaming
/// model cannot be loaded by the offline engine.
fn transcribe_utterance(state: &AppState, audio: &[f32]) -> Result<String, String> {
    let hotwords = dictionary_hotwords(&dictionary_terms(state));
    if models::is_streaming_model(&selected_model_id(state)) {
        let recognizer = warmup_streaming(state)?;
        let session = recognizer.create_session_with_language(
            hotwords.as_deref(),
            streaming_language(state).as_deref(),
        );
        recognizer.accept(&session, audio);
        recognizer.finish(&session);
        return Ok(recognizer.result(&session));
    }
    load_engine(state)?
        .transcribe(audio, hotwords.as_deref())
        .map_err(|e| e.to_string())
}

fn normalize_transcript(raw: &str, punctuation: bool, dictionary: &[String]) -> String {
    let mapped = if punctuation {
        opendictate_core::text::map_spoken_punctuation(raw)
    } else {
        raw.to_string()
    };
    opendictate_core::text::correct_dictionary_terms(&inject::clean_text(&mapped), dictionary)
}

#[derive(Debug, PartialEq, Eq)]
struct SnippetCommand {
    name: String,
    tail: String,
}

struct PreparedTranscript {
    text: String,
    action: Option<opendictate_core::text::VoiceAction>,
    snippet: Option<SnippetCommand>,
}

fn split_snippet_payload(payload: &str) -> Option<SnippetCommand> {
    let mut parts = payload.trim().splitn(2, char::is_whitespace);
    // The recognizer ends a sentence right after the name: "Insert snippet sig."
    let name = parts
        .next()
        .unwrap_or("")
        .trim_end_matches(['.', ',', '!', '?', ';', ':', '\u{2026}']);
    if name.is_empty() {
        return None;
    }
    Some(SnippetCommand {
        name: name.to_string(),
        tail: parts.next().unwrap_or("").trim().to_string(),
    })
}

fn prepare_transcript(
    raw: &str,
    punctuation: bool,
    dictionary: &[String],
    actions_enabled: bool,
) -> PreparedTranscript {
    let original = raw.trim();
    let action = if actions_enabled {
        opendictate_core::text::parse_voice_action(original)
    } else {
        None
    };
    let snippet = match &action {
        Some(opendictate_core::text::VoiceAction::InsertSnippet(payload)) => {
            split_snippet_payload(payload)
        }
        _ => None,
    };
    // Punctuation mapping, sentence capitalization and dictionary correction
    // apply only to prose. Running them before command matching can mutate a
    // case-sensitive URL/path or turn literal payload words into punctuation.
    let text = if action.is_some() || snippet.is_some() {
        original.to_string()
    } else {
        normalize_transcript(original, punctuation, dictionary)
    };
    PreparedTranscript {
        text,
        action,
        snippet,
    }
}

/// "go to sleep" only means something to the Handsfree listener. In an explicit
/// recording it is dictated text, not a command that silently discards it.
fn action_applies(action: &opendictate_core::text::VoiceAction, handsfree: bool) -> bool {
    handsfree || *action != opendictate_core::text::VoiceAction::Sleep
}

/// Whether a Handsfree transcript is only a wake phrase repeated while already
/// awake. Typing it would put the wake phrase into the user's document.
fn is_wake_phrase_echo(raw: &str, wake_words: &str) -> bool {
    let key = |value: &str| opendictate_core::text::command_key(value).replace(',', "");
    let spoken = key(raw);
    !spoken.is_empty() && wake_words.split(',').any(|phrase| key(phrase) == spoken)
}

/// "switch to" and "open app" can only be commands. "open x", "focus x" and
/// "go to x" can also be sentences, so those stay dictation when the named
/// application is not available.
fn is_explicit_app_switch(text: &str) -> bool {
    let text = text.trim_start().to_lowercase();
    text.starts_with("switch to") || text.starts_with("open app")
}

/// `typed` is what a streaming phrase already typed while the user spoke
/// (see `type_live`); it is empty everywhere else.
#[allow(clippy::too_many_arguments)]
fn finalize_transcript(
    app: &AppHandle,
    state: &AppState,
    raw: &str,
    duration_ms: u64,
    token: WorkToken,
    continuous: bool,
    finish: bool,
    typed: &str,
) -> Result<TranscriptResult, String> {
    ensure_current(state, token)?;
    let dictionary = dictionary_terms(state);
    let (punctuation, actions_enabled, wake_words) = state
        .settings
        .lock()
        .map(|s| {
            (
                s.spoken_punctuation,
                s.voice_actions_enabled,
                s.wake_words.clone(),
            )
        })
        .unwrap_or((false, true, String::new()));
    if !typed.is_empty() {
        // Part of the phrase is in the application already, so it is prose:
        // it began like no command, and live typing is off under AI polish.
        // Only the end that was held back, or that changed, is typed now.
        let text = normalize_transcript(raw.trim(), punctuation, &dictionary);
        let _commit = state.sessions.commit_guard(token)?;
        ensure_current(state, token)?;
        commit_phrase_locked(
            app,
            state,
            &text,
            duration_ms,
            token,
            continuous,
            finish,
            typed,
        )?;
        return Ok(TranscriptResult { text, duration_ms });
    }
    let handsfree = token.handsfree_generation.is_some();
    if handsfree && is_wake_phrase_echo(raw, &wake_words) {
        return Ok(TranscriptResult {
            text: String::new(),
            duration_ms,
        });
    }
    let mut prepared = prepare_transcript(raw, punctuation, &dictionary, actions_enabled);
    if prepared
        .action
        .as_ref()
        .is_some_and(|action| !action_applies(action, handsfree))
    {
        prepared.action = None;
        prepared.text = normalize_transcript(raw.trim(), punctuation, &dictionary);
    }
    let was_command = prepared.action.is_some() || prepared.snippet.is_some();
    let text = prepared.text.clone();
    if text.is_empty() {
        let _commit = state.sessions.commit_guard(token)?;
        if finish {
            restore_dock(app, state);
            if !continuous {
                notify::notify("No speech detected", "Try again or check your microphone");
            }
        }
        return Ok(TranscriptResult { text, duration_ms });
    }
    let active_app = detect_active_app(state);
    if let Some(instruction) = edit_instruction(state, raw, active_app.as_ref()) {
        let terminal = inject::uses_terminal_shortcuts(app).unwrap_or(false)
            || active_app.as_ref().is_some_and(is_terminal_app);
        if let Some(text) = edit_selection(
            app,
            state,
            &instruction,
            terminal,
            duration_ms,
            token,
            continuous,
            finish,
        )? {
            return Ok(TranscriptResult { text, duration_ms });
        }
    }
    if let Some(text) = handle_voice_action_or_snippet(app, state, &prepared, token)? {
        return Ok(TranscriptResult { text, duration_ms });
    }
    // A command that could not run falls through as the sentence it also was;
    // it needs the prose normalization that command matching skipped.
    let text = if was_command {
        normalize_transcript(raw.trim(), punctuation, &dictionary)
    } else {
        text
    };
    ensure_current(state, token)?;
    let mode = active_app
        .as_ref()
        .and_then(|active| matching_mode(state, active));
    let text = opendictate_core::text::correct_dictionary_terms(
        &apply_voice_polish(app, state, &text, mode.as_ref(), active_app.as_ref()),
        &dictionary,
    );
    let send = mode.as_ref().is_some_and(|m| m.press_enter) && !continuous;
    if send {
        let inserted = submit_after_insert(
            || commit_text(app, state, &text, duration_ms, token, false, false),
            || {
                std::thread::sleep(Duration::from_millis(60));
                inject::press_enter()
            },
        )?;
        *state.continuous_tail.lock().map_err(|e| e.to_string())? = None;
        if inserted {
            if let Ok(_commit) = state.sessions.commit_guard(token) {
                show_completed(app, state, token, "✓ Sent");
            }
        }
    } else {
        commit_text(app, state, &text, duration_ms, token, continuous, finish)?;
    }
    Ok(TranscriptResult { text, duration_ms })
}

/// Transcribes a kept recording again, with `model_id` or the selected
/// model, then applies the dictionary and AI voice polish. Nothing is
/// inserted.
pub fn transcribe_again(
    app: &AppHandle,
    state: &AppState,
    audio: &[f32],
    model_id: Option<&str>,
) -> Result<String, String> {
    let selected = selected_model_id(state);
    let model = model_id
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(&selected)
        .to_string();
    if models::speech_engine_key(&model).is_none() {
        return Err(format!("'{model}' is not a speech model"));
    }
    if !models::is_model_installed(&model) {
        return Err(format!("'{model}' is not downloaded"));
    }
    let dictionary = dictionary_terms(state);
    let (punctuation, language) = state
        .settings
        .lock()
        .map(|s| (s.spoken_punctuation, s.language.clone()))
        .map_err(|e| e.to_string())?;
    let raw = {
        // One decode at a time, dictations included.
        let _inference = state.sessions.inference.lock().map_err(|e| e.to_string())?;
        if model == selected {
            transcribe_utterance(state, audio)?
        } else if models::is_streaming_model(&model) {
            return Err("Pick this model in the Models tab to transcribe with it.".into());
        } else {
            // Loaded for this one recording, so the dictation model stays loaded.
            let engine = SttEngine::new_with_provider(
                &models::model_dir_for(&model),
                models::engine_kind(&model),
                Some(models::effective_language(&model, &language)),
                desired_provider(state),
            )
            .map_err(|e| e.to_string())?;
            engine
                .transcribe(audio, dictionary_hotwords(&dictionary).as_deref())
                .map_err(|e| e.to_string())?
        }
    };
    let text = normalize_transcript(raw.trim(), punctuation, &dictionary);
    if text.is_empty() {
        return Err("No speech was recognized in this recording.".into());
    }
    Ok(opendictate_core::text::correct_dictionary_terms(
        &apply_voice_polish(app, state, &text, None, None),
        &dictionary,
    ))
}

/// The application the dictation goes into, when a mode or editing by
/// voice needs it. Remembered for the Modes settings.
fn detect_active_app(state: &AppState) -> Option<opendictate_core::text::ActiveApp> {
    let needed = state
        .settings
        .lock()
        .map(|s| s.edit_by_voice || s.modes.iter().any(|m| m.enabled))
        .unwrap_or(false);
    if !needed {
        return None;
    }
    let (name, title) = crate::active_app::active_app()?;
    let active = opendictate_core::text::ActiveApp { name, title };
    if let Ok(mut last) = state.last_active_app.lock() {
        *last = Some(active.clone());
    }
    Some(active)
}

fn matching_mode(
    state: &AppState,
    active: &opendictate_core::text::ActiveApp,
) -> Option<opendictate_core::text::Mode> {
    let settings = state.settings.lock().ok()?;
    let mode = opendictate_core::text::match_mode(&settings.modes, active)?.clone();
    log::debug!("matched dictation mode");
    Some(mode)
}

/// Copying the selection presses Ctrl+C, which stops the running program in
/// a terminal.
fn is_terminal_app(active: &opendictate_core::text::ActiveApp) -> bool {
    crate::inject::is_terminal_app_name(&active.name)
}

/// The spoken instruction when the user asked to change the selected text
/// ("make this more formal") and editing by voice can run here.
fn edit_instruction(
    state: &AppState,
    raw: &str,
    active: Option<&opendictate_core::text::ActiveApp>,
) -> Option<String> {
    let enabled = state
        .settings
        .lock()
        .map(|s| s.edit_by_voice && s.polish_provider != "off" && s.input_target != "terminal")
        .unwrap_or(false);
    if !enabled || active.is_some_and(is_terminal_app) {
        return None;
    }
    opendictate_core::text::parse_edit_instruction(raw)
}

/// Rewrites the selected text as `instruction` asks and pastes the result
/// over it. `None` when nothing is selected: the words are then dictated as
/// usual.
fn edit_selection(
    app: &AppHandle,
    state: &AppState,
    instruction: &str,
    terminal: bool,
    duration_ms: u64,
    token: WorkToken,
    continuous: bool,
    finish: bool,
) -> Result<Option<String>, String> {
    ensure_current(state, token)?;
    let selection = match inject::copy_selection(app, terminal) {
        Ok(Some(selection)) => selection,
        Ok(None) => return Ok(None),
        Err(error) => {
            log::warn!("could not read the selection: {error}");
            return Ok(None);
        }
    };
    dock::set_caption(app, Some("Editing the selection…"));
    let config = polish_config(state, None, None, None);
    let edited =
        match config.map(|c| opendictate_core::text::edit_text(&selection, instruction, &c)) {
            Some(Ok(edited)) => edited,
            Some(Err(error)) => {
                let _commit = state.sessions.commit_guard(token)?;
                notify::notify("Selection not changed", &error.to_string());
                if finish {
                    restore_dock(app, state);
                }
                return Ok(Some(String::new()));
            }
            None => return Ok(None),
        };
    ensure_current(state, token)?;
    // The selection is still selected: the paste replaces it.
    commit_text(app, state, &edited, duration_ms, token, continuous, finish)?;
    Ok(Some(edited))
}

/// The polish settings, with a mode's style and context. `None` when polish
/// is off.
fn polish_config(
    state: &AppState,
    mode: Option<&opendictate_core::text::Mode>,
    active: Option<&opendictate_core::text::ActiveApp>,
    clipboard: Option<String>,
) -> Option<opendictate_core::text::PolishConfig> {
    use opendictate_core::text::{ModeStyle, PolishContext, PolishMode, PolishProvider};
    let settings = state.settings.lock().ok()?.clone();
    let provider = match settings.polish_provider.as_str() {
        "groq" => PolishProvider::Groq,
        "local_server" => PolishProvider::LocalServer,
        "built_in" => PolishProvider::BuiltIn,
        _ => return None,
    };
    let default_mode = match settings.polish_mode.as_str() {
        "bullets" => PolishMode::Bullets,
        _ => PolishMode::Clean,
    };
    let (polish_mode, custom_prompt) = match mode.map(|m| (m.style, m.prompt.trim())) {
        Some((ModeStyle::Clean, _)) => (PolishMode::Clean, None),
        Some((ModeStyle::Bullets, _)) => (PolishMode::Bullets, None),
        Some((ModeStyle::Custom, prompt)) if !prompt.is_empty() => {
            (default_mode, Some(prompt.to_string()))
        }
        _ => (default_mode, None),
    };
    let context = if custom_prompt.is_some() {
        PolishContext {
            app: active.map(|a| a.label()),
            clipboard,
        }
    } else {
        PolishContext::default()
    };
    Some(opendictate_core::text::PolishConfig {
        provider,
        mode: polish_mode,
        groq_api_key: settings.groq_api_key,
        groq_model: settings.groq_model,
        local_url: Some(settings.local_polish_url),
        local_model: Some(settings.local_polish_model),
        builtin_model: Some(settings.builtin_polish_model),
        custom_prompt,
        context,
    })
}

/// Applies AI Voice Polish (Groq, a local server or the built-in model) if
/// configured in Settings, in the style of the matching mode.
fn apply_voice_polish(
    app: &AppHandle,
    state: &AppState,
    text: &str,
    mode: Option<&opendictate_core::text::Mode>,
    active: Option<&opendictate_core::text::ActiveApp>,
) -> String {
    if mode.is_some_and(|m| m.style == opendictate_core::text::ModeStyle::Raw) {
        return text.to_string();
    }
    // The clipboard is read before the paste replaces it.
    let clipboard = mode
        .filter(|m| m.use_clipboard && m.style == opendictate_core::text::ModeStyle::Custom)
        .and_then(|_| inject::user_clipboard(app));
    let Some(config) = polish_config(state, mode, active, clipboard) else {
        return text.to_string();
    };
    match opendictate_core::text::polish_text(text, &config) {
        Ok(polished) => polished,
        Err(e) => {
            log::warn!("voice polish failed: {e}; using raw text");
            crate::notify::notify("Polish skipped", &e.to_string());
            text.to_string()
        }
    }
}

fn run_vad(
    state: &AppState,
    audio: &[f32],
) -> Result<opendictate_core::audio::vad::VadResult, opendictate_core::CoreError> {
    let sensitivity = sensitivity(state);
    let vad_path = models::vad_model_path();
    let silero = if models::is_vad_ready() {
        let threshold = sensitivity_to_silero_threshold(sensitivity);
        let mut cache = state.vad.lock().map_err(|_| {
            opendictate_core::CoreError::Audio("VAD cache lock poisoned".to_string())
        })?;
        if let Some(cached) = cache.as_ref() {
            if (cached.sensitivity - sensitivity).abs() < f32::EPSILON {
                Some(Arc::clone(&cached.detector))
            } else {
                let detector = Arc::new(SileroVad::with_threshold(&vad_path, threshold)?);
                *cache = Some(crate::state::CachedVad {
                    sensitivity,
                    detector: Arc::clone(&detector),
                });
                Some(detector)
            }
        } else {
            let detector = Arc::new(SileroVad::with_threshold(&vad_path, threshold)?);
            *cache = Some(crate::state::CachedVad {
                sensitivity,
                detector: Arc::clone(&detector),
            });
            Some(detector)
        }
    } else {
        None
    };
    Ok(apply_vad(audio, silero.as_deref(), sensitivity))
}

fn dictionary_terms(state: &AppState) -> Vec<String> {
    state
        .db
        .lock()
        .ok()
        .and_then(|conn| db::get_dictionary(&conn).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.word)
        .collect()
}

fn dictionary_hotwords(terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        None
    } else {
        Some(terms.join("\n"))
    }
}

fn insert_mode(state: &AppState) -> String {
    state
        .settings
        .lock()
        .map(|s| s.insert_mode.clone())
        .unwrap_or_else(|_| "auto".to_string())
}

pub fn load_engine(state: &AppState) -> Result<Arc<SttEngine>, String> {
    let (model_id, language) = {
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        (
            if settings.stt_model.is_empty() {
                models::STT_MODEL_ID.to_string()
            } else {
                settings.stt_model.clone()
            },
            settings.language.clone(),
        )
    };
    let language_key = language.clone();
    {
        let cache = state.stt_engine.lock().map_err(|e| e.to_string())?;
        if let Some(cached) = cache.as_ref() {
            if cached.model_id == model_id && cached.language == language_key {
                log::debug!("offline engine cache hit for {}", model_id);
                return Ok(Arc::clone(&cached.engine));
            }
        }
    }
    if !models::is_model_installed(&model_id) {
        return Err(format!(
            "Download '{model_id}' from the Models tab before dictating."
        ));
    }
    let dir = models::model_dir_for(&model_id);
    let kind: ModelKind = models::engine_kind(&model_id);
    // A stop during warmup waits for that load instead of building a second copy
    // of the model at the same time, which would slow both.
    let _loading = state.stt_engine_load.lock().map_err(|e| e.to_string())?;
    {
        let cache = state.stt_engine.lock().map_err(|e| e.to_string())?;
        if let Some(cached) = cache.as_ref() {
            if cached.model_id == model_id && cached.language == language_key {
                return Ok(Arc::clone(&cached.engine));
            }
        }
    }
    let load_started = Instant::now();
    let provider = desired_provider(state);
    let engine = Arc::new({
        let language = models::effective_language(&model_id, &language);
        SttEngine::new_with_provider(&dir, kind, Some(language), provider)
            .map_err(|e| e.to_string())?
    });
    let mut cache = state.stt_engine.lock().map_err(|e| e.to_string())?;
    *cache = Some(crate::state::CachedSttEngine {
        model_id,
        language: language_key,
        engine: Arc::clone(&engine),
    });
    log::info!(
        "offline engine ready in {} ms",
        load_started.elapsed().as_millis()
    );
    drop(cache);
    emit_models_status_changed();
    Ok(engine)
}

static STATUS_APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

/// Lets engine loads, which only see the state, notify the UI.
pub fn init_status_events(app: &AppHandle) {
    let _ = STATUS_APP.set(app.clone());
}

/// Tells the UI to fetch `models_status` again: an engine was loaded or
/// dropped, so `active_provider` / `gpu_active` changed.
pub fn emit_models_status_changed() {
    if let Some(app) = STATUS_APP.get() {
        let _ = app.emit("models-status-changed", serde_json::json!({}));
    }
}

/// An install can replace files under the same ID. Existing sessions keep
/// their Arc, but the next recording must open the new files. Wait for a
/// concurrent load so it cannot repopulate the cache after invalidation.
pub fn invalidate_model_cache(state: &AppState, id: &str) {
    match id {
        models::CAPTION_MODEL_ID => {
            *state
                .caption_engine
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
        }
        models::KWS_MODEL_ID => {
            *state.kws_engine.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        models::VAD_MODEL_ID => {
            *state.vad.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        _ if models::is_streaming_model(id) => {
            let mut cache = state
                .streaming_engine
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if cache.as_ref().is_some_and(|c| c.model_id == id) {
                *cache = None;
            }
        }
        _ if models::speech_engine_key(id).is_some() => {
            if models::speech_engine_key(id) == Some("tinyasr") {
                let mut cache = state
                    .streaming_engine
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if cache.as_ref().is_some_and(|c| c.model_id == id) {
                    *cache = None;
                }
            }
            let _loading = state
                .stt_engine_load
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut cache = state.stt_engine.lock().unwrap_or_else(|e| e.into_inner());
            if cache.as_ref().is_some_and(|c| c.model_id == id) {
                *cache = None;
            }
        }
        _ => return,
    }
    emit_models_status_changed();
}

/// The provider the requested model actually uses after fallback, or
/// `None` while that model is not loaded.
pub fn active_provider(state: &AppState, model_id: &str) -> Option<String> {
    if uses_live_model(state, model_id) {
        let cache = state.streaming_engine.lock().ok()?;
        cache
            .as_ref()
            .filter(|cached| cached.model_id == model_id)
            .map(|cached| cached.recognizer.provider.to_string())
    } else {
        let cache = state.stt_engine.lock().ok()?;
        cache
            .as_ref()
            .filter(|cached| cached.model_id == model_id)
            .map(|cached| cached.engine.provider.to_string())
    }
}

/// Whether a spoken terminal command also presses Enter. Only read-only commands
/// run at once, and only in the Terminal input target: a misheard "git push"
/// must not change a repository, and Enter means something else in a document.
/// Otherwise the command is only typed, and saying "send" runs it.
fn terminal_command_runs_at_once(command: &str, terminal_target: bool) -> bool {
    terminal_target && matches!(command, "git status" | "git diff" | "git log" | "clear")
}

/// Actions delivered as keystrokes to whichever window holds the focus.
fn sends_editing_keys(action: &opendictate_core::text::VoiceAction) -> bool {
    use opendictate_core::text::VoiceAction::*;
    matches!(
        action,
        Undo | DeleteWord
            | DeleteLine
            | ClearAll
            | NewLine
            | NewParagraph
            | Tab
            | Submit
            | Interrupt
            | NextTab
            | PrevTab
            | NewTab
            | CloseTab
            | ScrollDown
            | ScrollUp
    )
}

fn handle_voice_action_or_snippet(
    app: &AppHandle,
    state: &AppState,
    prepared: &PreparedTranscript,
    token: WorkToken,
) -> Result<Option<String>, String> {
    use opendictate_core::text::VoiceAction;
    let _commit = state.sessions.commit_guard(token)?;
    ensure_current(state, token)?;
    if prepared.snippet.is_some() || prepared.action.is_some() {
        // A command moves the cursor or the focus (Enter, Tab, another app),
        // so the next dictated segment must not be joined to the previous
        // one with a space. Commands that type text record their own end.
        *state.continuous_tail.lock().map_err(|e| e.to_string())? = None;
    }
    if let Some(snippet) = prepared.snippet.as_ref() {
        let result = handle_snippet_command_locked(app, state, snippet, token)?;
        if result.is_none() {
            notify::notify(
                "Snippet not found",
                &format!(
                    "No snippet named \"{}\". Inserted your words as text.",
                    snippet.name
                ),
            );
        }
        return Ok(result);
    }
    let action = prepared.action.clone();
    if action.as_ref().is_some_and(sends_editing_keys) {
        // These keystrokes would edit OpenDictate's own fields, for example
        // "clear all" while the Settings window is focused.
        inject::require_external_focus(app)?;
    }
    let label = match action {
        Some(VoiceAction::Undo) => {
            inject::undo_in_target(app)?;
            // The insertion has been undone: the UI must not offer another
            // Undo for it, or a second press would remove an earlier
            // insertion.
            *state.last_inserted.lock().map_err(|e| e.to_string())? = None;
            let _ = app.emit("last-insert-undone", serde_json::json!({}));
            "Undo".to_string()
        }
        Some(VoiceAction::DeleteWord) => {
            inject::delete_word_in_target(app)?;
            "Delete Word".to_string()
        }
        Some(VoiceAction::DeleteLine) => {
            inject::press_delete_line(app)?;
            "Delete Line".to_string()
        }
        Some(VoiceAction::ClearAll) => {
            inject::clear_all_in_target(app)?;
            "Clear All".to_string()
        }
        Some(VoiceAction::NewLine) => {
            inject::press_new_line()?;
            "New Line".to_string()
        }
        Some(VoiceAction::NewParagraph) => {
            inject::press_new_paragraph()?;
            "New Paragraph".to_string()
        }
        Some(VoiceAction::Tab) => {
            inject::press_tab()?;
            "Tab".to_string()
        }
        Some(VoiceAction::BulletPoint) => {
            commit_text_locked(app, state, "• ", 0, token, false, true)?;
            return Ok(Some("• ".to_string()));
        }
        Some(
            VoiceAction::AllCaps(phrase)
            | VoiceAction::CamelCase(phrase)
            | VoiceAction::SnakeCase(phrase)
            | VoiceAction::TitleCase(phrase),
        ) => {
            commit_text_locked(app, state, &phrase, 0, token, false, true)?;
            return Ok(Some(phrase));
        }
        Some(VoiceAction::TerminalCommand(text))
            if !terminal_command_runs_at_once(&text, inject::uses_terminal_shortcuts(app)?) =>
        {
            commit_text_locked(app, state, &text, 0, token, false, true)?;
            return Ok(Some(text));
        }
        Some(VoiceAction::PromptAndSend(text) | VoiceAction::TerminalCommand(text)) => {
            let inserted = submit_after_insert(
                || commit_text_locked(app, state, &text, 0, token, false, false),
                || {
                    std::thread::sleep(Duration::from_millis(60));
                    inject::press_enter()
                },
            )?;
            // Enter started a new line or sent the prompt.
            *state.continuous_tail.lock().map_err(|e| e.to_string())? = None;
            if inserted {
                show_completed(app, state, token, "✓ Sent");
            }
            return Ok(Some(text));
        }
        Some(VoiceAction::Submit) => {
            inject::press_enter()?;
            "Sent".to_string()
        }
        Some(VoiceAction::Interrupt) => {
            inject::press_interrupt()?;
            "Stopped (Ctrl+C)".to_string()
        }
        Some(VoiceAction::SwitchApp(name)) => {
            if let Err(error) = inject::switch_to_app(&name) {
                if is_explicit_app_switch(&prepared.text) {
                    return Err(error);
                }
                log::info!("treating as dictation: {error}");
                return Ok(None);
            }
            format!("Switched to {name}")
        }
        Some(VoiceAction::NextTab) => {
            inject::press_next_tab()?;
            "Next Tab".to_string()
        }
        Some(VoiceAction::PrevTab) => {
            inject::press_prev_tab()?;
            "Previous Tab".to_string()
        }
        Some(VoiceAction::NewTab) => {
            inject::press_new_tab()?;
            "New Tab".to_string()
        }
        Some(VoiceAction::CloseTab) => {
            inject::press_close_tab()?;
            "Close Tab".to_string()
        }
        Some(VoiceAction::ScrollDown) => {
            inject::press_scroll_down()?;
            "Scroll Down".to_string()
        }
        Some(VoiceAction::ScrollUp) => {
            inject::press_scroll_up()?;
            "Scroll Up".to_string()
        }
        Some(VoiceAction::WebSearch(query)) => {
            inject::open_browser_search(&query)?;
            format!("Search: {query}")
        }
        Some(VoiceAction::OpenUrl(url)) => {
            inject::open_browser_url(&url)?;
            format!("Opened {url}")
        }
        // Valid snippet payloads were handled above.
        Some(VoiceAction::InsertSnippet(_)) => return Ok(None),
        Some(VoiceAction::Sleep) => {
            state.handsfree_awake.store(false, Ordering::SeqCst);
            state.handsfree_speaking.store(false, Ordering::SeqCst);
            restore_dock(app, state);
            play_sound(state, crate::audio::SoundEvent::Sleeping);
            return Ok(Some("✓ Sleeping".to_string()));
        }
        None => return Ok(None),
    };
    let label = format!("✓ {label}");
    show_completed(app, state, token, &label);
    Ok(Some(label))
}

fn handle_snippet_command_locked(
    app: &AppHandle,
    state: &AppState,
    command: &SnippetCommand,
    token: WorkToken,
) -> Result<Option<String>, String> {
    let name = command.name.as_str();
    let tail = command.tail.as_str();
    let list = {
        let conn = state.db.lock().map_err(|e| e.to_string())?;
        db::list_snippets(&conn).map_err(|e| e.to_string())?
    };
    let triggers = list
        .iter()
        .filter(|s| opendictate_core::text::is_single_word(&s.trigger))
        .map(|s| s.trigger.clone())
        .collect::<Vec<_>>();
    let Some(snippet) = opendictate_core::text::fuzzy_match_trigger(name, &triggers, 0.6)
        .and_then(|(trigger, _)| list.into_iter().find(|s| s.trigger == trigger))
    else {
        return Ok(None);
    };
    let clipboard = inject::user_clipboard(app);
    let expanded =
        opendictate_core::text::expand_snippet_template(&snippet.text, clipboard.as_deref());
    let text = if tail.is_empty() {
        expanded
    } else {
        format!("{} {tail}", expanded.trim())
    };
    *state.last_inserted.lock().map_err(|e| e.to_string())? = None;
    let mode = insert_mode(state);
    if let Err(error) = inject::inject_text(app, &text, &mode) {
        let _ = app.emit(
            "transcript",
            serde_json::json!({
                "text": text,
                "injected": false,
                "error": error,
                "duration_ms": 0,
            }),
        );
        return Err(format!("Failed to insert snippet: {error}"));
    }
    let inserted = mode != "clipboard";
    if inserted {
        *state.last_inserted.lock().map_err(|e| e.to_string())? = Some(text.clone());
    }
    *state.continuous_tail.lock().map_err(|e| e.to_string())? =
        (inserted && needs_separator_after(&text)).then_some(token);
    let _ = app.emit(
        "transcript",
        serde_json::json!({
            "text": text,
            "injected": inserted,
            "copied": !inserted,
            "duration_ms": 0,
        }),
    );
    show_completed(
        app,
        state,
        token,
        &if inserted {
            pill_text(&text)
        } else {
            "Copied to clipboard".into()
        },
    );
    Ok(Some(text))
}

/// What to type for one continuous segment: a separating space first when the
/// previous segment of the same session ended without whitespace, unless this
/// one starts with whitespace or closing punctuation of its own.
fn segment_text(text: &str, pending_space: bool) -> std::borrow::Cow<'_, str> {
    let attached = text.starts_with(|c: char| {
        c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | ')' | ']' | '}')
    });
    if pending_space && !attached && !text.is_empty() {
        std::borrow::Cow::Owned(format!(" {text}"))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// Whether the next segment typed after `text` needs a separating space.
fn needs_separator_after(text: &str) -> bool {
    !text.is_empty() && !text.ends_with(char::is_whitespace)
}

fn pill_text(text: &str) -> String {
    let mut label: String = text.trim().chars().take(48).collect();
    if text.trim().chars().count() > 48 {
        label.push('…');
    }
    label
}

fn restore_dock(app: &AppHandle, state: &AppState) {
    let awake = state.handsfree_awake.load(Ordering::SeqCst);
    if state.user_dictation_active.load(Ordering::SeqCst) || awake {
        if awake && state.handsfree_speaking.load(Ordering::SeqCst) {
            // Do not show "listening" over an utterance still in progress.
            dock::set_state(app, "recording", None);
            dock::set_caption(app, Some("Recording…"));
            return;
        }
        dock::set_state(app, "listening", None);
        dock::set_caption(app, Some("Listening…"));
    } else {
        dock::set_state(app, "hidden", None);
        if state.handsfree_active.load(Ordering::SeqCst) {
            dock::set_caption(app, Some("Handsfree: Sleeping"));
        } else {
            dock::set_caption(app, None);
        }
    }
}

fn show_completed(app: &AppHandle, state: &AppState, token: WorkToken, label: &str) {
    dock::set_state(app, "inserted", None);
    dock::set_caption(app, Some(label));
    play_sound(state, crate::audio::SoundEvent::Inserted);
    restore_dock_after(app, token, Duration::from_millis(1500));
}

fn commit_text(
    app: &AppHandle,
    state: &AppState,
    text: &str,
    duration_ms: u64,
    token: WorkToken,
    continuous: bool,
    finish: bool,
) -> Result<bool, String> {
    let _commit = state.sessions.commit_guard(token)?;
    ensure_current(state, token)?;
    commit_text_locked(app, state, text, duration_ms, token, continuous, finish)
}

/// The caller holds the session's commit guard through persistence, actual
/// insertion and optional Enter. A failed insert remains recoverable in history.
fn commit_text_locked(
    app: &AppHandle,
    state: &AppState,
    text: &str,
    duration_ms: u64,
    token: WorkToken,
    continuous: bool,
    finish: bool,
) -> Result<bool, String> {
    commit_phrase_locked(app, state, text, duration_ms, token, continuous, finish, "")
}

/// [`commit_text_locked`] for a phrase that already typed `typed` while the
/// user spoke: it is saved whole, and only what the application is missing
/// is inserted, after erasing any typed end the finished phrase changed.
#[allow(clippy::too_many_arguments)]
fn commit_phrase_locked(
    app: &AppHandle,
    state: &AppState,
    text: &str,
    duration_ms: u64,
    token: WorkToken,
    continuous: bool,
    finish: bool,
    typed: &str,
) -> Result<bool, String> {
    if text.is_empty() {
        // Words typed live that the finished phrase dropped, such as a
        // repetition or a sound tag, come back out.
        inject::erase_chars(app, typed.chars().count())?;
        if finish {
            restore_dock(app, state);
        }
        return Ok(false);
    }
    *state.last_inserted.lock().map_err(|e| e.to_string())? = None;
    let mode = insert_mode(state);
    // Preserve spacing between continuous phrases and reset it after spoken Enter.
    let pending_space = *state.continuous_tail.lock().map_err(|e| e.to_string())? == Some(token);
    let history_id = insert_history_entry(
        app,
        state,
        HistoryEntry {
            id: 0,
            text: text.to_string(),
            created_at: db::now_timestamp(),
            duration_ms,
            source: if continuous {
                "continuous".into()
            } else {
                "hotkey".into()
            },
            has_audio: false,
        },
    )?;
    let to_insert = if continuous && mode != "clipboard" {
        segment_text(text, pending_space)
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let injected = if typed.is_empty() {
        inject::inject_text(app, &to_insert, &mode)
    } else {
        let (erase, rest) = live_correction(typed, &to_insert);
        inject::erase_chars(app, erase).and_then(|()| {
            if rest.is_empty() {
                Ok(())
            } else {
                inject::inject_text(app, rest, &mode)
            }
        })
    };
    keep_recording(app, state, token, history_id);
    if let Err(error) = injected {
        *state.continuous_tail.lock().map_err(|e| e.to_string())? = None;
        let _ = app.emit(
            "transcript",
            serde_json::json!({
                "text": text,
                "injected": false,
                "error": error,
                "duration_ms": duration_ms,
            }),
        );
        return Err(format!("Failed to insert text (saved in History): {error}"));
    }
    let inserted = mode != "clipboard";
    if inserted {
        *state.last_inserted.lock().map_err(|e| e.to_string())? = Some(text.to_string());
    }
    *state.continuous_tail.lock().map_err(|e| e.to_string())? =
        (inserted && needs_separator_after(text)).then_some(token);
    let _ = app.emit(
        "transcript",
        serde_json::json!({
            "text": text,
            "injected": inserted,
            "copied": !inserted,
            "duration_ms": duration_ms,
        }),
    );
    if finish || !continuous {
        let label = if inserted {
            pill_text(text)
        } else {
            "Copied to clipboard".into()
        };
        notify::notify(if inserted { "Inserted" } else { "Copied" }, &label);
        show_completed(app, state, token, &label);
    } else {
        restore_dock(app, state);
        play_sound(state, crate::audio::SoundEvent::Inserted);
    }
    Ok(inserted)
}

fn insert_history_entry(
    app: &AppHandle,
    state: &AppState,
    mut entry: HistoryEntry,
) -> Result<i64, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    let id =
        db::insert_history(&conn, &entry).map_err(|e| format!("failed to save transcript: {e}"))?;
    entry.id = id;
    let _ = app.emit("history-updated", HistoryChange::Inserted { entry });
    Ok(id)
}

static AUDIO_SAVE_WORKERS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

pub fn finish_audio_saves() {
    let workers = {
        let mut jobs = AUDIO_SAVE_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *jobs)
    };
    for worker in workers {
        if worker.join().is_err() {
            log::warn!("recording save worker panicked");
        }
    }
}

/// Saves the audio of this session's utterance with its history entry, when
/// the user keeps recordings.
fn keep_recording(app: &AppHandle, state: &AppState, token: WorkToken, history_id: i64) {
    let audio = match state.pending_audio.lock() {
        Ok(mut pending) => match pending.take() {
            Some((owner, audio)) if owner == token => audio,
            other => {
                *pending = other;
                return;
            }
        },
        Err(_) => return,
    };
    let app = app.clone();
    let mut workers = AUDIO_SAVE_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    workers.retain(|worker| !worker.is_finished());
    match std::thread::Builder::new()
        .name("opendictate-save-audio".into())
        .spawn(move || {
            let state = state_from_app(&app);
            if let Err(error) = save_history_audio(&app, &state, history_id, audio) {
                log::warn!("could not keep the recording: {error}");
            }
        }) {
        Ok(worker) => workers.push(worker),
        Err(error) => log::warn!("could not start recording save worker: {error}"),
    }
}

fn save_history_audio(
    app: &AppHandle,
    state: &AppState,
    history_id: i64,
    audio: KeptAudio,
) -> std::io::Result<bool> {
    let mut published = false;
    crate::recordings::save_with(
        &state.recordings_dir,
        history_id,
        |file| match audio {
            KeptAudio::Samples(samples) => crate::recordings::write_samples(file, &samples),
            KeptAudio::Long(mut audio) => audio.write_to(file),
        },
        |partial, target| {
            // Delete/clear share this lock. A recording finishing late
            // must not bring back a file for an entry they removed.
            let conn = state
                .db
                .lock()
                .map_err(|e| std::io::Error::other(e.to_string()))?;
            if !db::history_exists(&conn, history_id).map_err(std::io::Error::other)? {
                return match std::fs::remove_file(partial) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    result => result,
                };
            }
            std::fs::rename(partial, target)?;
            published = true;
            let _ = app.emit("history-updated", HistoryChange::Audio { id: history_id });
            Ok(())
        },
    )?;
    Ok(published)
}

pub fn ensure_kws_spotter(
    state: &AppState,
) -> Result<Arc<opendictate_core::stt::kws::Spotter>, String> {
    // Settings are read before the cache lock; settings application never nests
    // those locks in the inverse order.
    let wake_words = state
        .settings
        .lock()
        .map_err(|e| e.to_string())?
        .wake_words
        .clone();
    let mut cache = state.kws_engine.lock().map_err(|e| e.to_string())?;
    if let Some(existing) = cache.as_ref().filter(|c| c.wake_words == wake_words) {
        return Ok(Arc::clone(&existing.spotter));
    }
    if !models::is_kws_ready() {
        return Err("Download the wake word model in Settings → Handsfree.".into());
    }
    let keywords = wake_words
        .split(',')
        .map(|w| w.trim().to_lowercase())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>();
    let spotter = Arc::new(
        opendictate_core::stt::kws::Spotter::new(&models::kws_model_dir(), &keywords, 0.25)
            .map_err(|e| e.to_string())?,
    );
    *cache = Some(crate::state::CachedKwsEngine {
        wake_words,
        spotter: Arc::clone(&spotter),
    });
    Ok(spotter)
}

pub fn start_handsfree(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _transition = state
        .sessions
        .transition
        .lock()
        .map_err(|e| e.to_string())?;
    start_handsfree_locked(app, state)
}

pub(crate) fn start_handsfree_locked(app: &AppHandle, state: &AppState) -> Result<(), String> {
    if state.handsfree_active.load(Ordering::SeqCst) {
        return Ok(());
    }
    let spotter = ensure_kws_spotter(state)?;
    let settings = state.settings.lock().map_err(|e| e.to_string())?.clone();
    let started_capture = !state.recorder.is_recording();
    if started_capture {
        start_capture(state)?;
    }
    let generation = state.sessions.restart_handsfree();
    state.handsfree_awake.store(false, Ordering::SeqCst);
    // Keep the child behind a startup latch until spawning succeeds and the
    // service is published as active. Startup failure never leaves active=true.
    let (ready_tx, ready_rx) = mpsc::sync_channel::<()>(0);
    let worker_app = app.clone();
    let worker = std::thread::Builder::new()
        .name("opendictate-handsfree".into())
        .spawn(move || {
            if ready_rx.recv().is_err() {
                return;
            }
            let app = worker_app;
            let state = state_from_app(&app);
            let mut keyword_session = spotter.create_session();
            let mut watermark = state.recorder.sample_position();
            let mut boundary = state.sessions.token().generation;
            let mut was_explicit = false;
            let mut speech = SpeechBuffer::new(15 * 16_000, 8_000);
            let mut frames: VecDeque<bool> = VecDeque::with_capacity(8);
            let mut silent_since = Instant::now();
            let mut last_awake_activity = Instant::now();
            let mut noise_gate = NoiseGate::default();
            let mut next_mic_attempt = Instant::now();
            let mut mic_lost = false;
            let mut silero_sensitivity = settings.vad_sensitivity;
            let mut silero = if models::is_vad_ready() {
                SileroVad::with_threshold(
                    &models::vad_model_path(),
                    sensitivity_to_silero_threshold(settings.vad_sensitivity),
                )
                .inspect_err(|error| {
                    log::warn!("handsfree: Silero VAD unavailable, using energy: {error}")
                })
                .ok()
            } else {
                None
            };
            while state.sessions.handsfree_current(generation)
                && state.handsfree_active.load(Ordering::SeqCst)
            {
                std::thread::sleep(Duration::from_millis(60));
                let Ok(transition) = state.sessions.transition.lock() else {
                    break;
                };
                if !state.sessions.handsfree_current(generation)
                    || !state.handsfree_active.load(Ordering::SeqCst)
                {
                    break;
                }
                let explicit = state.user_dictation_active.load(Ordering::SeqCst);
                let current_boundary = state.sessions.token().generation;
                if explicit || was_explicit || boundary != current_boundary {
                    speech.take();
                    frames.clear();
                    keyword_session = spotter.create_session();
                    if let Some(ref detector) = silero {
                        detector.reset();
                    }
                    state.handsfree_speaking.store(false, Ordering::SeqCst);
                    let was_awake = state.handsfree_awake.swap(false, Ordering::SeqCst);
                    if was_awake && !explicit {
                        // A cancellation showed the dock for the awake state
                        // that has just ended.
                        restore_dock(&app, &state);
                    }
                    watermark = state.recorder.sample_position();
                    boundary = current_boundary;
                    was_explicit = explicit;
                    if explicit {
                        continue;
                    }
                }
                if !state.recorder.is_recording() {
                    // A microphone can disappear and come back (a USB or
                    // Bluetooth headset). Keep retrying instead of leaving
                    // Handsfree off while Settings still shows it as active.
                    if Instant::now() < next_mic_attempt {
                        continue;
                    }
                    next_mic_attempt = Instant::now() + MIC_RETRY_INTERVAL;
                    match start_capture(&state) {
                        Ok(()) => {
                            watermark = state.recorder.sample_position();
                            if mic_lost {
                                mic_lost = false;
                                notify::notify("Handsfree resumed", "The microphone is back.");
                            }
                        }
                        Err(error) => {
                            if !mic_lost {
                                mic_lost = true;
                                speech.take();
                                frames.clear();
                                state.handsfree_awake.store(false, Ordering::SeqCst);
                                restore_dock(&app, &state);
                                notify::notify(
                                    "Handsfree paused",
                                    &format!("Waiting for the microphone: {error}"),
                                );
                            }
                            continue;
                        }
                    }
                }
                let token = state.sessions.handsfree_token();
                let samples = state.recorder.take_since(&mut watermark);
                drop(transition);
                if samples.is_empty() {
                    continue;
                }
                let rms =
                    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
                let peak = samples.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
                // Read live: moving the sensitivity slider must not restart the
                // listener or put it back to sleep.
                let current_sensitivity = sensitivity(&state);
                let base_threshold = sensitivity_to_energy_threshold(current_sensitivity);
                if !state.handsfree_awake.load(Ordering::SeqCst) {
                    state.handsfree_speaking.store(false, Ordering::SeqCst);
                    speech.take();
                    frames.clear();
                    noise_gate.classify(rms, peak, false, base_threshold);
                    if let Some(keyword) = spotter.process_samples(&keyword_session, &samples) {
                        if let Ok(_commit) = state.sessions.commit_guard(token) {
                            if !work_current(&state, token) {
                                continue;
                            }
                            state.handsfree_awake.store(true, Ordering::SeqCst);
                            last_awake_activity = Instant::now();
                            silent_since = Instant::now();
                            keyword_session = spotter.create_session();
                            if let Some(ref detector) = silero {
                                detector.reset();
                            }
                            restore_dock(&app, &state);
                            notify::notify("Handsfree awake", &format!("Detected {keyword}"));
                            play_sound(&state, crate::audio::SoundEvent::Listening);
                        }
                    }
                    continue;
                }
                // Swap detectors between utterances; a new one has no memory of
                // the speech in progress.
                if silero.is_some()
                    && !speech.active
                    && (silero_sensitivity - current_sensitivity).abs() > f32::EPSILON
                {
                    silero_sensitivity = current_sensitivity;
                    match SileroVad::with_threshold(
                        &models::vad_model_path(),
                        sensitivity_to_silero_threshold(current_sensitivity),
                    ) {
                        Ok(detector) => silero = Some(detector),
                        Err(error) => {
                            log::warn!("handsfree: keeping the previous VAD threshold: {error}")
                        }
                    }
                }
                let is_speech = if let Some(ref detector) = silero {
                    detector.accept_streaming(&samples)
                } else {
                    noise_gate.classify(rms, peak, speech.active, base_threshold)
                };
                frames.push_back(is_speech);
                if frames.len() > 8 {
                    frames.pop_front();
                }
                let silence_confirmed =
                    frames.len() == 8 && frames.iter().filter(|&&s| !s).count() >= 7;
                if is_speech {
                    last_awake_activity = Instant::now();
                }
                if is_speech || !silence_confirmed {
                    silent_since = Instant::now();
                }
                let was_active = speech.active;
                let mut completed = speech.push(&samples, is_speech);
                if !was_active && speech.active && work_current(&state, token) {
                    state.handsfree_speaking.store(true, Ordering::SeqCst);
                    restore_dock(&app, &state);
                }
                if speech.active
                    && silence_confirmed
                    && silent_since.elapsed() >= Duration::from_millis(500)
                {
                    let audio = speech.take();
                    state.handsfree_speaking.store(false, Ordering::SeqCst);
                    if audio.len() >= 6400 {
                        completed.push(audio);
                    } else if work_current(&state, token) {
                        restore_dock(&app, &state);
                    }
                    frames.clear();
                }
                for audio in completed {
                    if !work_current(&state, token) {
                        break;
                    }
                    dock::set_state(&app, "transcribing", None);
                    dock::set_caption(&app, Some("transcribing…"));
                    match process_utterance(&app, &state, &audio, token, true, false) {
                        Err(error) => report_error(&app, &state, token, &error),
                        // Silence, noise, or a repeated wake phrase: nothing
                        // was inserted that would have updated the dock.
                        Ok(result) if result.text.is_empty() => {
                            if let Ok(_commit) = state.sessions.commit_guard(token) {
                                if work_current(&state, token) {
                                    restore_dock(&app, &state);
                                }
                            }
                        }
                        Ok(_) => {}
                    }
                    last_awake_activity = Instant::now();
                }
                // Read live: moving the timeout slider must not restart the
                // listener or put it back to sleep.
                let silence_timeout = state
                    .settings
                    .lock()
                    .map(|s| s.handsfree_silence_timeout_sec)
                    .unwrap_or(settings.handsfree_silence_timeout_sec);
                if !speech.active
                    && last_awake_activity.elapsed() > Duration::from_secs(silence_timeout as u64)
                {
                    if let Ok(_commit) = state.sessions.commit_guard(token) {
                        if work_current(&state, token) {
                            state.handsfree_awake.store(false, Ordering::SeqCst);
                            speech.take();
                            frames.clear();
                            keyword_session = spotter.create_session();
                            if let Some(ref detector) = silero {
                                detector.reset();
                            }
                            restore_dock(&app, &state);
                            play_sound(&state, crate::audio::SoundEvent::Sleeping);
                        }
                    }
                }
            }
        });
    if let Err(error) = worker {
        if started_capture && !state.user_dictation_active.load(Ordering::SeqCst) {
            let _ = state.recorder.cancel();
        }
        return Err(format!("failed to start handsfree worker: {error}"));
    }
    state.handsfree_active.store(true, Ordering::SeqCst);
    if ready_tx.send(()).is_err() {
        state.handsfree_active.store(false, Ordering::SeqCst);
        if started_capture {
            let _ = state.recorder.cancel();
        }
        return Err("handsfree worker exited during startup".into());
    }
    if !state.user_dictation_active.load(Ordering::SeqCst) {
        restore_dock(app, state);
    }
    Ok(())
}

pub(crate) fn stop_handsfree_locked(app: &AppHandle, state: &AppState) -> Result<(), String> {
    state.sessions.restart_handsfree();
    state.handsfree_active.store(false, Ordering::SeqCst);
    state.handsfree_awake.store(false, Ordering::SeqCst);
    state.handsfree_speaking.store(false, Ordering::SeqCst);
    if !state.user_dictation_active.load(Ordering::SeqCst) {
        cancel_capture(state)?;
        restore_dock(app, state);
    }
    Ok(())
}

#[cfg(test)]
mod session_regressions {
    use super::*;

    #[test]
    fn terminal_app_names_include_modern_terminal_ids() {
        for name in [
            "kgx",
            "org.gnome.Console",
            "WindowsTerminal",
            "pwsh",
            "Alacritty",
        ] {
            assert!(inject::is_terminal_app_name(name), "{name}");
        }
        assert!(!inject::is_terminal_app_name("Code"));
        assert!(!inject::is_terminal_app_name("Firefox"));
    }

    #[test]
    fn microphone_test_needs_only_audio_and_does_not_return_recognized_actions() {
        let result = microphone_test_result(&vec![0.2; 16_000]);
        assert_eq!(result.text, "Microphone detected audio");
        assert_eq!(result.duration_ms, 1000);
        assert!(microphone_test_result(&[0.0; 160]).text.is_empty());
    }

    #[test]
    fn prepared_url_action_preserves_path_extension_and_query_case() {
        use opendictate_core::text::VoiceAction;
        let url = "https://Example.com/file.json?Token=AbC&key=a.b!";
        for punctuation in [false, true] {
            let prepared = prepare_transcript(
                &format!("OPEN URL {url}"),
                punctuation,
                &["JSON".into()],
                true,
            );
            assert_eq!(prepared.action, Some(VoiceAction::OpenUrl(url.into())));
        }
    }

    #[test]
    fn prepared_prompt_payload_is_not_spoken_punctuation_or_prose() {
        use opendictate_core::text::VoiceAction;
        let payload = "Explain period comma and question mark in file.json?";
        let prepared = prepare_transcript(&format!("ASK CLAUDE {payload}"), true, &[], true);
        assert_eq!(
            prepared.action,
            Some(VoiceAction::PromptAndSend(payload.into()))
        );
    }

    #[test]
    fn prepared_snippet_preserves_original_mixed_case_suffix() {
        let prepared = prepare_transcript(
            "Insert Snippet SiG KeepCase and file.json?Token=AbC",
            true,
            &[],
            true,
        );
        assert_eq!(
            prepared.snippet,
            Some(SnippetCommand {
                name: "SiG".into(),
                tail: "KeepCase and file.json?Token=AbC".into()
            })
        );
    }

    #[test]
    fn prepared_snippet_alias_keeps_unicode_and_literal_payload_words() {
        let prepared =
            prepare_transcript("PASTE SNIPPET MySig KeepCase Café period?", true, &[], true);
        assert_eq!(
            prepared.snippet,
            Some(SnippetCommand {
                name: "MySig".into(),
                tail: "KeepCase Café period?".into()
            })
        );
    }

    #[test]
    fn disabling_voice_commands_also_disables_snippet_expansion() {
        for raw in ["Insert snippet sig.", "Paste snippet sig."] {
            let prepared = prepare_transcript(raw, false, &[], false);
            assert!(prepared.action.is_none() && prepared.snippet.is_none());
            assert_eq!(prepared.text, raw);
        }
    }

    #[test]
    fn disabling_voice_actions_keeps_commands_out_of_the_action_dispatcher() {
        let prepared =
            prepare_transcript("OPEN URL https://example.com/file.json", true, &[], false);
        assert!(prepared.action.is_none());
        assert!(prepared.snippet.is_none());
    }

    #[test]
    fn snippet_name_drops_the_sentence_punctuation_after_it() {
        let prepared = prepare_transcript("Insert snippet sig.", true, &[], true);
        assert_eq!(
            prepared.snippet,
            Some(SnippetCommand {
                name: "sig".into(),
                tail: String::new()
            })
        );
    }

    #[test]
    fn consecutive_segments_are_separated_without_a_trailing_space() {
        // "Hello there." then "How are you?" in one continuous session.
        let first = segment_text("Hello there.", false);
        assert_eq!(first, "Hello there.");
        assert!(needs_separator_after(&first));
        let second = segment_text("How are you?", needs_separator_after("Hello there."));
        assert_eq!(format!("{first}{second}"), "Hello there. How are you?");
        // Nothing is left after the last segment, so a following "send"
        // submits no stray space.
        assert!(!second.ends_with(' '));
        // No double spaces, and punctuation stays attached.
        assert_eq!(segment_text("Hi", needs_separator_after("Bullet: ")), "Hi");
        assert_eq!(segment_text(", and more", true), ", and more");
        assert_eq!(segment_text("", true), "");
    }

    #[test]
    fn sleep_is_a_command_only_for_the_handsfree_listener() {
        use opendictate_core::text::VoiceAction;
        assert!(action_applies(&VoiceAction::Sleep, true));
        assert!(!action_applies(&VoiceAction::Sleep, false));
        assert!(action_applies(&VoiceAction::Undo, false));
    }

    #[test]
    fn repeated_wake_phrase_is_recognized_but_sentences_containing_it_are_not() {
        let words = "hey dictate, computer";
        assert!(is_wake_phrase_echo("Hey, dictate.", words));
        assert!(is_wake_phrase_echo("COMPUTER!", words));
        assert!(!is_wake_phrase_echo("Computer science is fun.", words));
        assert!(!is_wake_phrase_echo("...", words));
    }

    #[test]
    fn only_unambiguous_app_commands_report_a_missing_application() {
        assert!(is_explicit_app_switch("Switch to Slack."));
        assert!(is_explicit_app_switch("open app chrome"));
        assert!(!is_explicit_app_switch("Open calculator"));
        assert!(!is_explicit_app_switch("Go to market"));
    }

    #[test]
    fn only_read_only_commands_run_at_once_and_only_in_a_terminal() {
        assert!(terminal_command_runs_at_once("git status", true));
        assert!(terminal_command_runs_at_once("clear", true));
        assert!(!terminal_command_runs_at_once("git push", true));
        assert!(!terminal_command_runs_at_once("git pull", true));
        assert!(!terminal_command_runs_at_once("git status", false));
    }

    #[test]
    fn keystroke_actions_are_guarded_but_app_and_browser_actions_are_not() {
        use opendictate_core::text::VoiceAction;
        assert!(sends_editing_keys(&VoiceAction::ClearAll));
        assert!(sends_editing_keys(&VoiceAction::Undo));
        assert!(!sends_editing_keys(&VoiceAction::SwitchApp("code".into())));
        assert!(!sends_editing_keys(&VoiceAction::OpenUrl("a.io".into())));
        assert!(!sends_editing_keys(&VoiceAction::Sleep));
    }

    #[test]
    fn hotwords_preserve_phrase_boundaries_without_fake_score_tokens() {
        assert_eq!(
            dictionary_hotwords(&["New York".into(), "GitHub".into()]),
            Some("New York\nGitHub".into())
        );
    }

    #[test]
    fn common_cleanup_preserves_canonical_dictionary_case() {
        assert_eq!(
            prepare_transcript("github is great", false, &["GitHub".into()], true).text,
            "GitHub is great"
        );
    }

    #[test]
    fn common_cleanup_maps_punctuation_before_dictionary() {
        assert_eq!(
            prepare_transcript("hello comma github", true, &["GitHub".into()], true).text,
            "Hello, GitHub"
        );
    }

    #[test]
    fn long_recording_keeps_text_before_and_after_a_failed_part() {
        let mut parts = EarlierParts::default();
        parts.add_result(Ok((" First part. ".into(), 1000)));
        parts.add_result(Err("decoder failed".into()));
        parts.add_result(Ok((" ".into(), 0)));
        parts.add_result(Ok((" Final part. ".into(), 2000)));
        assert_eq!(parts.text, "First part. Final part.");
        assert_eq!(parts.duration_ms, 3000);
        assert_eq!(parts.failure.as_deref(), Some("decoder failed"));
    }

    fn test_state() -> AppState {
        AppState {
            sessions: Arc::new(crate::session::SessionControl::default()),
            recording_token: Arc::new(std::sync::Mutex::new(None)),
            continuous_queue: Arc::new(std::sync::Mutex::new(None)),
            long_recording: Arc::new(std::sync::Mutex::new(None)),
            recorder: Arc::new(opendictate_core::audio::capture::AudioRecorder::new()),
            test_mode: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            db: Arc::new(std::sync::Mutex::new(
                rusqlite::Connection::open_in_memory().unwrap(),
            )),
            settings: Arc::new(std::sync::Mutex::new(crate::state::Settings {
                stt_model: "nonexistent-model-id".into(),
                ..Default::default()
            })),
            hotkey: Arc::new(std::sync::Mutex::new(None)),
            continuous: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            stream: Arc::new(std::sync::Mutex::new(None)),
            stream_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            last_inserted: Arc::new(std::sync::Mutex::new(None)),
            stt_engine: Arc::new(std::sync::Mutex::new(None)),
            stt_engine_load: Arc::new(std::sync::Mutex::new(())),
            streaming_engine: Arc::new(std::sync::Mutex::new(None)),
            caption_engine: Arc::new(std::sync::Mutex::new(None)),
            caption_stream: Arc::new(std::sync::Mutex::new(None)),
            caption_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            kws_engine: Arc::new(std::sync::Mutex::new(None)),
            handsfree_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            handsfree_awake: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            handsfree_speaking: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            user_dictation_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            streaming_rtf_x100: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            vad: Arc::new(std::sync::Mutex::new(None)),
            active_downloads: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            continuous_tail: Arc::new(std::sync::Mutex::new(None)),
            last_active_app: Arc::new(std::sync::Mutex::new(None)),
            pending_audio: Arc::new(std::sync::Mutex::new(None)),
            recordings_dir: std::env::temp_dir().join("opendictate-test-recordings"),
        }
    }

    #[test]
    fn tiny_live_preference_is_scoped_to_dual_mode_packs() {
        let state = test_state();
        let id = "tinyasr-hi-mr-ur";
        assert!(!uses_live_model(&state, id));
        state.settings.lock().unwrap().tinyasr_live = true;
        assert!(uses_live_model(&state, id));
        assert!(!uses_live_model(&state, models::STT_MODEL_ID));
        state.settings.lock().unwrap().tinyasr_live = false;
        assert!(uses_live_model(&state, models::PARAKEET_STREAMING_MODEL_ID));
    }

    #[test]
    fn warmup_current_model_handles_missing_safely() {
        let state = test_state();
        warmup_current_model(&state);
        assert!(state.stt_engine.lock().unwrap().is_none());
    }

    #[test]
    #[ignore = "requires the default speech model"]
    fn switching_models_does_not_report_the_previous_gpu() {
        let state = test_state();
        state.settings.lock().unwrap().stt_model = models::STT_MODEL_ID.into();
        drop(load_engine(&state).unwrap());
        // Simulate a GPU provider without requiring accelerator hardware.
        {
            let mut cache = state.stt_engine.lock().unwrap();
            Arc::get_mut(&mut cache.as_mut().unwrap().engine)
                .unwrap()
                .provider = "cuda";
        }
        drop(load_engine(&state).unwrap());
        assert!(crate::commands::read_models_status(&state).gpu_active);
        state.settings.lock().unwrap().stt_model = "whisper-base".into();
        let status = crate::commands::read_models_status(&state);
        assert!(status.active_provider.is_none());
        assert!(!status.gpu_active);
    }

    #[test]
    #[ignore = "requires the default speech model"]
    fn model_file_changes_only_evict_the_affected_cached_engine() {
        let state = test_state();
        state.settings.lock().unwrap().stt_model = models::STT_MODEL_ID.into();
        let engine = load_engine(&state).unwrap();
        invalidate_model_cache(&state, models::WHISPER_BASE_MODEL_ID);
        assert!(Arc::ptr_eq(&engine, &load_engine(&state).unwrap()));
        invalidate_model_cache(&state, models::STT_MODEL_ID);
        assert!(state.stt_engine.lock().unwrap().is_none());
    }

    #[test]
    fn live_typing_holds_back_the_last_two_words() {
        assert_eq!(settled_prefix(""), None);
        assert_eq!(settled_prefix("hello there"), None);
        assert_eq!(settled_prefix("hello there how"), Some(("hello", 1)));
        assert_eq!(
            settled_prefix("  hello  there how are you "),
            Some(("hello  there how", 3))
        );
    }

    #[test]
    fn live_typing_types_only_what_continues_the_typed_text() {
        assert_eq!(live_increment("", "Hello there"), Some("Hello there"));
        assert_eq!(
            live_increment("Hello there", "Hello there how"),
            Some(" how")
        );
        assert_eq!(live_increment("Hello there", "Hello there"), None);
        // A revised word is no continuation: the end of the phrase fixes it.
        assert_eq!(live_increment("Hello their", "Hello there how"), None);
    }

    #[test]
    fn a_finished_phrase_erases_only_the_typed_end_it_changed() {
        assert_eq!(
            live_correction(" Hello there how", " Hello there, how are you?"),
            (4, ", how are you?")
        );
        assert_eq!(live_correction("Hello there", "Hello there."), (0, "."));
        assert_eq!(live_correction("Hello there", "Hello there"), (0, ""));
        assert_eq!(live_correction("Hello their", "Hello there"), (2, "re"));
        // Characters, not bytes, are erased.
        assert_eq!(live_correction("Café olé", "Café au lait"), (3, "au lait"));
    }

    #[test]
    fn live_text_is_prepared_like_the_finished_phrase() {
        // Capitals and spacing of the settled words match what the end of the
        // phrase inserts, so it continues the typed text instead of erasing it.
        let settled = normalize_transcript("hello there how", false, &[]);
        let finished = normalize_transcript("hello there how are you", false, &[]);
        assert!(finished.starts_with(&settled));
        assert_eq!(segment_text(&settled, true), " Hello there how");
    }

    #[test]
    fn a_phrase_long_enough_to_type_live_is_no_whole_phrase_command() {
        // Commands that must be the whole phrase are at most four words, and a
        // phrase starts typing at five (three settled plus two held back).
        assert!(LIVE_MIN_WORDS + LIVE_HOLDBACK_WORDS > 4);
        assert!(opendictate_core::text::parse_voice_action("switch to previous tab").is_some());
        assert!(
            opendictate_core::text::parse_voice_action("switch to previous tab please now")
                .is_none()
        );
    }
}
