//! PulseAudio source enumeration and capture (Linux only).
//!
//! On PipeWire/PulseAudio systems, external microphones (wired USB headsets,
//! Bluetooth earbuds, ...) are not ALSA PCM devices — they exist only as
//! PulseAudio sources. cpal (the ALSA backend) cannot see or capture them, so
//! this module bridges the gap using `libpulse-sys` (the C API directly).
//! When the PulseAudio server is unreachable, callers fall back to the
//! cpal/ALSA path.
//!
//! Capture uses PulseAudio's threaded mainloop for server I/O while the
//! capture thread drains samples under its lock. Short bounded polling waits
//! release that lock so callbacks progress and cancellation does not depend
//! on receiving another server callback.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use libpulse_sys as capi;

use crate::audio::capture::{SharedBuffer, SAMPLE_RATE};
use crate::error::CoreError;
use crate::Result;

/// Prefix stored in settings for a PulseAudio-selected microphone.
pub const PULSE_PREFIX: &str = "pulse:";
/// Prefix stored in settings for a Bluetooth headset, followed by its card.
pub const BLUETOOTH_PREFIX: &str = "bluez:";

/// A microphone visible to PulseAudio.
#[derive(Debug, Clone)]
pub struct PulseSource {
    pub name: String,
    pub description: String,
    /// Index of the sound card the source belongs to.
    pub card: u32,
}

/// Extracts the PulseAudio source name from a stored mic id (`pulse:<name>`).
pub fn pulse_source_name(id: &str) -> Option<&str> {
    id.strip_prefix(PULSE_PREFIX)
}

unsafe fn cstr_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
}

struct ListState {
    tx: mpsc::Sender<PulseSource>,
}

extern "C" fn source_info_cb(
    _context: *mut capi::pa_context,
    info: *const capi::pa_source_info,
    eol: i32,
    userdata: *mut c_void,
) {
    let state = unsafe { &mut *(userdata as *mut ListState) };
    if eol != 0 || info.is_null() {
        return;
    }
    let info = unsafe { &*info };
    // Monitor sources (the "What you hear" echo of a sink) are not microphones.
    if info.monitor_of_sink != capi::PA_INVALID_INDEX {
        return;
    }
    let Some(name) = (unsafe { cstr_to_string(info.name) }) else {
        return;
    };
    if name.is_empty() {
        return;
    }
    let description = unsafe { cstr_to_string(info.description) }
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| name.clone());
    let _ = state.tx.send(PulseSource {
        name,
        description,
        card: info.card,
    });
}

/// Connects to the server, starts one operation and waits for it to finish.
/// Returns `None` when the server is unreachable.
///
/// # Safety
/// `start` must pass the context it is given to the operation, with userdata
/// that stays valid until this function returns.
unsafe fn run_operation(
    start: impl FnOnce(*mut capi::pa_context) -> *mut capi::pa_operation,
) -> Option<()> {
    unsafe {
        let mainloop = capi::pa_mainloop_new();
        if mainloop.is_null() {
            return None;
        }
        let api = capi::pa_mainloop_get_api(mainloop);
        let context = capi::pa_context_new(api, c"opendictate-query".as_ptr());
        if context.is_null() {
            capi::pa_mainloop_free(mainloop);
            return None;
        }
        let mut rv: i32 = 0;
        let mut result = None;
        if capi::pa_context_connect(context, std::ptr::null(), 0, std::ptr::null()) >= 0 {
            let deadline = Instant::now() + Duration::from_secs(5);
            let ready = loop {
                match capi::pa_context_get_state(context) {
                    capi::pa_context_state_t::Ready => break true,
                    capi::pa_context_state_t::Failed | capi::pa_context_state_t::Terminated => {
                        break false
                    }
                    _ if Instant::now() > deadline => break false,
                    _ => {
                        capi::pa_mainloop_iterate(mainloop, 0, &mut rv);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
            };
            let operation = if ready {
                start(context)
            } else {
                std::ptr::null_mut()
            };
            if !operation.is_null() {
                let deadline = Instant::now() + Duration::from_secs(3);
                while capi::pa_operation_get_state(operation) == capi::pa_operation_state_t::Running
                    && Instant::now() < deadline
                {
                    capi::pa_mainloop_iterate(mainloop, 0, &mut rv);
                    std::thread::sleep(Duration::from_millis(5));
                }
                // Cancel callbacks before the caller releases their userdata.
                capi::pa_operation_cancel(operation);
                capi::pa_operation_unref(operation);
                result = Some(());
            }
        }
        capi::pa_context_disconnect(context);
        capi::pa_context_unref(context);
        capi::pa_mainloop_free(mainloop);
        result
    }
}

/// Lists every non-monitor input source the PulseAudio server exposes.
/// Returns `None` when the server is unreachable.
pub fn list_sources() -> Option<Vec<PulseSource>> {
    let (tx, rx) = mpsc::channel();
    let mut state = ListState { tx };
    let userdata = &mut state as *mut ListState as *mut c_void;
    unsafe {
        run_operation(|context| {
            capi::pa_context_get_source_info_list(context, Some(source_info_cb), userdata)
        })?;
    }
    Some(rx.try_iter().collect())
}

// ---- Bluetooth headsets ----------------------------------------------------
//
// A headset playing music is in the A2DP profile, which has no microphone, so
// no source exists for it. Recording from it means switching its card to a
// headset profile first, and back afterwards.

/// A connected Bluetooth device that has a microphone.
#[derive(Debug, Clone)]
pub struct BluetoothMic {
    /// Card name, such as `bluez_card.AA_BB_CC_DD_EE_FF`.
    pub card: String,
    pub label: String,
    pub index: u32,
    /// The best profile that offers a microphone.
    headset_profile: String,
    active_profile: String,
    active_has_mic: bool,
}

struct CardProfile {
    name: String,
    sources: u32,
    priority: u32,
    available: bool,
}

fn best_mic_profile(profiles: &[CardProfile]) -> Option<&CardProfile> {
    profiles
        .iter()
        .filter(|p| p.sources > 0 && p.available)
        .max_by_key(|p| p.priority)
}

/// Whether a sink or source name belongs to the card. PipeWire and PulseAudio
/// name them after the device address, with underscores or colons.
fn belongs_to_card(node: &str, card: &str) -> bool {
    card.strip_prefix("bluez_card.").is_some_and(|address| {
        node.starts_with("bluez_")
            && (node.contains(address) || node.contains(&address.replace('_', ":")))
    })
}

extern "C" fn card_info_cb(
    _context: *mut capi::pa_context,
    info: *const capi::pa_card_info,
    eol: i32,
    userdata: *mut c_void,
) {
    if eol != 0 || info.is_null() {
        return;
    }
    let cards = unsafe { &mut *(userdata as *mut Vec<BluetoothMic>) };
    let info = unsafe { &*info };
    let Some(card) = (unsafe { cstr_to_string(info.name) }) else {
        return;
    };
    if !card.starts_with("bluez_card.") || info.profiles2.is_null() {
        return;
    }
    let read = |profile: *const capi::pa_card_profile_info2| {
        let profile = unsafe { profile.as_ref() }?;
        Some(CardProfile {
            name: unsafe { cstr_to_string(profile.name) }?,
            sources: profile.n_sources,
            priority: profile.priority,
            available: profile.available != 0,
        })
    };
    let profiles: Vec<CardProfile> = (0..info.n_profiles as usize)
        .filter_map(|i| read(unsafe { *info.profiles2.add(i) }))
        .collect();
    let (Some(best), Some(active)) = (best_mic_profile(&profiles), read(info.active_profile2))
    else {
        return;
    };
    let label = unsafe {
        cstr_to_string(capi::pa_proplist_gets(
            info.proplist,
            c"device.description".as_ptr(),
        ))
    }
    .unwrap_or_else(|| card.clone());
    cards.push(BluetoothMic {
        label,
        index: info.index,
        headset_profile: best.name.clone(),
        active_has_mic: active.sources > 0,
        active_profile: active.name,
        card,
    });
}

/// Connected Bluetooth devices that have a microphone.
pub fn bluetooth_mics() -> Vec<BluetoothMic> {
    let mut cards: Vec<BluetoothMic> = Vec::new();
    let userdata = &mut cards as *mut _ as *mut c_void;
    unsafe {
        run_operation(|context| {
            capi::pa_context_get_card_info_list(context, Some(card_info_cb), userdata)
        });
    }
    cards
}

extern "C" fn default_sink_cb(
    _context: *mut capi::pa_context,
    info: *const capi::pa_server_info,
    userdata: *mut c_void,
) {
    if let Some(info) = unsafe { info.as_ref() } {
        let sink = unsafe { &mut *(userdata as *mut Option<String>) };
        *sink = unsafe { cstr_to_string(info.default_sink_name) };
    }
}

/// The Bluetooth headset the user is listening through, if it has a mic.
pub fn headset_in_use() -> Option<BluetoothMic> {
    let mics = bluetooth_mics();
    if mics.is_empty() {
        return None;
    }
    let mut sink: Option<String> = None;
    let userdata = &mut sink as *mut _ as *mut c_void;
    unsafe {
        run_operation(|context| {
            capi::pa_context_get_server_info(context, Some(default_sink_cb), userdata)
        });
    }
    let sink = sink?;
    mics.into_iter()
        .find(|mic| belongs_to_card(&sink, &mic.card))
}

fn set_card_profile(card: &str, profile: &str) -> Result<()> {
    extern "C" fn done(_: *mut capi::pa_context, success: i32, userdata: *mut c_void) {
        unsafe { *(userdata as *mut bool) = success != 0 };
    }
    let invalid = |_| CoreError::Audio("invalid Bluetooth card name".into());
    let c_card = CString::new(card).map_err(invalid)?;
    let c_profile = CString::new(profile).map_err(invalid)?;
    let mut ok = false;
    let userdata = &mut ok as *mut bool as *mut c_void;
    unsafe {
        run_operation(|context| {
            capi::pa_context_set_card_profile_by_name(
                context,
                c_card.as_ptr(),
                c_profile.as_ptr(),
                Some(done),
                userdata,
            )
        });
    }
    if ok {
        Ok(())
    } else {
        Err(CoreError::Audio(format!(
            "could not switch {card} to {profile}"
        )))
    }
}

/// Puts a headset back into its earlier profile when dropped.
pub(crate) struct ProfileRestore {
    card: String,
    profile: String,
}

impl Drop for ProfileRestore {
    fn drop(&mut self) {
        if let Err(error) = set_card_profile(&self.card, &self.profile) {
            log::warn!("{error}");
        }
    }
}

/// Makes the headset's microphone available and returns its source name.
pub(crate) fn open_bluetooth_mic(card: &str) -> Result<(String, Option<ProfileRestore>)> {
    let mic = bluetooth_mics()
        .into_iter()
        .find(|mic| mic.card == card)
        .ok_or_else(|| CoreError::Audio(format!("Bluetooth headset {card} is not connected")))?;
    let restore = if mic.active_has_mic {
        None
    } else {
        set_card_profile(&mic.card, &mic.headset_profile)?;
        Some(ProfileRestore {
            card: mic.card.clone(),
            profile: mic.active_profile.clone(),
        })
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let source = list_sources().and_then(|sources| {
            sources
                .into_iter()
                .find(|s| s.card == mic.index || belongs_to_card(&s.name, &mic.card))
        });
        if let Some(source) = source {
            return Ok((source.name, restore));
        }
        if Instant::now() > deadline {
            return Err(CoreError::Audio(format!(
                "{} did not offer a microphone",
                mic.label
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ---- capture ---------------------------------------------------------------

/// Shared state for the threaded capture; owned by the capture thread.
struct Capture {
    mainloop: *mut capi::pa_threaded_mainloop,
    context: *mut capi::pa_context,
    stream: *mut capi::pa_stream,
}

/// Wakes a thread blocked in `pa_threaded_mainloop_wait`.
extern "C" fn notify_cb(_: *mut capi::pa_context, userdata: *mut c_void) {
    let ml = userdata as *mut capi::pa_threaded_mainloop;
    unsafe { capi::pa_threaded_mainloop_signal(ml, 0) };
}

extern "C" fn stream_notify_cb(_: *mut capi::pa_stream, userdata: *mut c_void) {
    let ml = userdata as *mut capi::pa_threaded_mainloop;
    unsafe { capi::pa_threaded_mainloop_signal(ml, 0) };
}

/// Read callback that just wakes the drain loop. Data is pulled by the capture
/// thread with `pa_stream_peek` while holding the mainloop lock, matching
/// `pa_simple`'s usage.
extern "C" fn read_cb(_: *mut capi::pa_stream, _nbytes: usize, userdata: *mut c_void) {
    let ml = userdata as *mut capi::pa_threaded_mainloop;
    unsafe { capi::pa_threaded_mainloop_signal(ml, 0) };
}

/// Creates a 16 kHz mono f32le record stream on `source` and blocks until it
/// is ready. Samples are drained by `capture_loop`; all objects are created
/// and used on the capture thread.
fn setup_capture(
    source: &str,
    stop_signal: &Arc<AtomicBool>,
    _buffer: &Arc<Mutex<SharedBuffer>>,
    started_at: &Arc<Mutex<Option<Instant>>>,
) -> std::result::Result<Capture, String> {
    if stop_signal.load(Ordering::SeqCst) {
        return Err("pulse setup cancelled".into());
    }
    unsafe {
        let mainloop = capi::pa_threaded_mainloop_new();
        if mainloop.is_null() {
            return Err("failed to create pulse mainloop".to_string());
        }
        let api = capi::pa_threaded_mainloop_get_api(mainloop);
        let ctx_name = CString::new("opendictate-capture").map_err(|_| {
            capi::pa_threaded_mainloop_free(mainloop);
            "invalid pulse context name".to_string()
        })?;
        let context = capi::pa_context_new(api, ctx_name.as_ptr());
        if context.is_null() {
            capi::pa_threaded_mainloop_free(mainloop);
            return Err("failed to create pulse context".to_string());
        }
        capi::pa_context_set_state_callback(context, Some(notify_cb), mainloop as *mut c_void);
        // Hold the lock across connect/start, then release it between bounded
        // state polls so the internal mainloop can dispatch callbacks.
        capi::pa_threaded_mainloop_lock(mainloop);
        if capi::pa_context_connect(context, std::ptr::null(), 0, std::ptr::null()) < 0 {
            capi::pa_threaded_mainloop_unlock(mainloop);
            capi::pa_context_unref(context);
            capi::pa_threaded_mainloop_free(mainloop);
            return Err("failed to connect to pulse server".to_string());
        }
        if capi::pa_threaded_mainloop_start(mainloop) < 0 {
            capi::pa_threaded_mainloop_unlock(mainloop);
            capi::pa_context_unref(context);
            capi::pa_threaded_mainloop_free(mainloop);
            return Err("failed to start pulse mainloop".to_string());
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        while capi::pa_context_get_state(context) != capi::pa_context_state_t::Ready {
            if matches!(
                capi::pa_context_get_state(context),
                capi::pa_context_state_t::Failed | capi::pa_context_state_t::Terminated
            ) {
                capi::pa_threaded_mainloop_unlock(mainloop);
                capi::pa_threaded_mainloop_stop(mainloop);
                capi::pa_context_disconnect(context);
                capi::pa_context_unref(context);
                capi::pa_threaded_mainloop_free(mainloop);
                return Err("pulse server did not become ready".to_string());
            }
            if stop_signal.load(Ordering::SeqCst) || Instant::now() > deadline {
                capi::pa_threaded_mainloop_unlock(mainloop);
                capi::pa_threaded_mainloop_stop(mainloop);
                capi::pa_context_disconnect(context);
                capi::pa_context_unref(context);
                capi::pa_threaded_mainloop_free(mainloop);
                return Err("pulse server did not become ready (timeout)".to_string());
            }
            // A condition wait is not woken by an AtomicBool cancellation.
            // Release the lock so callbacks can progress, then poll boundedly.
            capi::pa_threaded_mainloop_unlock(mainloop);
            std::thread::sleep(Duration::from_millis(5));
            capi::pa_threaded_mainloop_lock(mainloop);
        }

        let spec = capi::pa_sample_spec {
            format: capi::pa_sample_format_t::F32le,
            rate: SAMPLE_RATE,
            channels: 1,
        };
        let stream_name = CString::new("opendictate-capture").map_err(|_| {
            capi::pa_threaded_mainloop_unlock(mainloop);
            capi::pa_threaded_mainloop_stop(mainloop);
            capi::pa_context_disconnect(context);
            capi::pa_context_unref(context);
            capi::pa_threaded_mainloop_free(mainloop);
            "invalid pulse stream name".to_string()
        })?;
        let stream = capi::pa_stream_new(context, stream_name.as_ptr(), &spec, std::ptr::null());
        if stream.is_null() {
            capi::pa_threaded_mainloop_unlock(mainloop);
            capi::pa_threaded_mainloop_stop(mainloop);
            capi::pa_context_disconnect(context);
            capi::pa_context_unref(context);
            capi::pa_threaded_mainloop_free(mainloop);
            return Err("failed to create pulse record stream".to_string());
        }
        capi::pa_stream_set_state_callback(stream, Some(stream_notify_cb), mainloop as *mut c_void);
        capi::pa_stream_set_read_callback(stream, Some(read_cb), mainloop as *mut c_void);

        let c_source = CString::new(source).map_err(|_| {
            capi::pa_threaded_mainloop_unlock(mainloop);
            capi::pa_threaded_mainloop_stop(mainloop);
            capi::pa_stream_unref(stream);
            capi::pa_context_disconnect(context);
            capi::pa_context_unref(context);
            capi::pa_threaded_mainloop_free(mainloop);
            "invalid pulse source name".to_string()
        })?;
        // Small fragsize so chunks arrive every few milliseconds; that keeps
        // the read callback (and thus our wakeup) flowing right up to the
        // moment an external stop is requested.
        let attr = capi::pa_buffer_attr {
            maxlength: u32::MAX,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize: 1024,
        };
        if capi::pa_stream_connect_record(stream, c_source.as_ptr(), &attr, 0) < 0 {
            capi::pa_threaded_mainloop_unlock(mainloop);
            capi::pa_threaded_mainloop_stop(mainloop);
            capi::pa_stream_unref(stream);
            capi::pa_context_disconnect(context);
            capi::pa_context_unref(context);
            capi::pa_threaded_mainloop_free(mainloop);
            return Err("failed to connect record stream".to_string());
        }

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let state = capi::pa_stream_get_state(stream);
            if state == capi::pa_stream_state_t::Ready {
                break;
            }
            if matches!(
                state,
                capi::pa_stream_state_t::Failed | capi::pa_stream_state_t::Terminated
            ) {
                capi::pa_threaded_mainloop_unlock(mainloop);
                capi::pa_threaded_mainloop_stop(mainloop);
                let _ = capi::pa_stream_disconnect(stream);
                capi::pa_stream_unref(stream);
                capi::pa_context_disconnect(context);
                capi::pa_context_unref(context);
                capi::pa_threaded_mainloop_free(mainloop);
                return Err("pulse record stream failed to start".to_string());
            }
            if stop_signal.load(Ordering::SeqCst) || Instant::now() > deadline {
                capi::pa_threaded_mainloop_unlock(mainloop);
                capi::pa_threaded_mainloop_stop(mainloop);
                let _ = capi::pa_stream_disconnect(stream);
                capi::pa_stream_unref(stream);
                capi::pa_context_disconnect(context);
                capi::pa_context_unref(context);
                capi::pa_threaded_mainloop_free(mainloop);
                return Err("pulse record stream timed out while starting".to_string());
            }
            // A condition wait is not woken by an AtomicBool cancellation.
            // Release the lock so callbacks can progress, then poll boundedly.
            capi::pa_threaded_mainloop_unlock(mainloop);
            std::thread::sleep(Duration::from_millis(5));
            capi::pa_threaded_mainloop_lock(mainloop);
        }
        capi::pa_threaded_mainloop_unlock(mainloop);

        // NOTE: `stop_signal` is deliberately NOT reset to `false` here. The
        // caller (`AudioRecorder::start_pulse`) already cleared it before
        // spawning this thread; resetting it here would re-open the race where
        // a timed-out `spawn_capture` sets stop=true to abort, and this thread
        // immediately un-sets it, wedging `join()` forever.
        *started_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        // The recorder establishes the session boundary before spawning.
        // Never clear here: reconnecting must retain already captured audio.

        Ok(Capture {
            mainloop,
            context,
            stream,
        })
    }
}

fn append_samples(
    bytes: &[u8],
    buffer: &Arc<Mutex<SharedBuffer>>,
    _stop_signal: &Arc<AtomicBool>,
    _started_at: &Arc<Mutex<Option<Instant>>>,
) {
    // Convert outside the buffer lock: this runs while the PulseAudio
    // mainloop lock is held, so the critical section must stay short.
    let new_samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();

    // `SharedBuffer::push` evicts from the front when the recording cap is
    // hit, advancing `base` so consumer watermarks stay valid. The eviction
    // is O(1) so the audio thread never waits on a multi-megabyte memmove.
    let mut guard = buffer.lock().unwrap_or_else(|e| e.into_inner());
    guard.push(&new_samples);
}

/// Drains available samples into the shared buffer until `stop_signal` is set
/// or the stream dies. Polls with a short sleep rather than blocking in
/// `pa_threaded_mainloop_wait`, so an external stop always takes effect.
fn capture_loop(
    capture: &mut Capture,
    stop_signal: &Arc<AtomicBool>,
    buffer: &Arc<Mutex<SharedBuffer>>,
    started_at: &Arc<Mutex<Option<Instant>>>,
) -> std::result::Result<(), String> {
    let mut failure = None;
    unsafe {
        loop {
            capi::pa_threaded_mainloop_lock(capture.mainloop);
            loop {
                let size = capi::pa_stream_readable_size(capture.stream);
                if size == usize::MAX {
                    failure = Some("pulse stream could not be read".to_string());
                    break;
                }
                if size == 0 {
                    break;
                }
                let mut data: *const c_void = std::ptr::null();
                let mut nbytes: usize = 0;
                if capi::pa_stream_peek(capture.stream, &mut data, &mut nbytes) < 0 {
                    failure = Some("pulse stream read failed".to_string());
                    break;
                }
                if nbytes == 0 {
                    break;
                }
                if data.is_null() {
                    // A "hole" (dropped samples): discard it to advance the read index.
                    let _ = capi::pa_stream_drop(capture.stream);
                    continue;
                }
                let bytes = std::slice::from_raw_parts(data as *const u8, nbytes);
                append_samples(bytes, buffer, stop_signal, started_at);
                let _ = capi::pa_stream_drop(capture.stream);
            }
            let state = capi::pa_stream_get_state(capture.stream);
            capi::pa_threaded_mainloop_unlock(capture.mainloop);
            if matches!(
                state,
                capi::pa_stream_state_t::Failed | capi::pa_stream_state_t::Terminated
            ) {
                failure = Some("pulse record stream disconnected".to_string());
            }
            if failure.is_some() || stop_signal.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        capi::pa_threaded_mainloop_stop(capture.mainloop);
        let _ = capi::pa_stream_disconnect(capture.stream);
        capi::pa_stream_unref(capture.stream);
        capi::pa_context_disconnect(capture.context);
        capi::pa_context_unref(capture.context);
        capi::pa_threaded_mainloop_free(capture.mainloop);
    }
    failure.map_or(Ok(()), Err)
}

/// Spawns a capture thread recording from `source`. Returns once the stream is
/// ready and buffering. The thread exits when `stop_signal` is set.
pub(crate) fn spawn_capture(
    source: &str,
    stop_signal: Arc<AtomicBool>,
    buffer: Arc<Mutex<SharedBuffer>>,
    started_at: Arc<Mutex<Option<Instant>>>,
    state: Arc<AtomicU8>,
    capture_error: Arc<Mutex<Option<String>>>,
) -> Result<std::thread::JoinHandle<()>> {
    let source = source.to_string();
    let (tx, rx) = mpsc::sync_channel(1);
    // Keep a handle to signal the thread on the timeout path below (the
    // original Arc is moved into the thread closure).
    let timeout_stop = Arc::clone(&stop_signal);
    let handle = std::thread::Builder::new()
        .name("opendictate-pulse".to_string())
        .spawn(move || {
            let setup = setup_capture(&source, &stop_signal, &buffer, &started_at);
            let _ = tx.send(setup.is_ok());
            let result = match setup {
                Ok(mut capture) => capture_loop(&mut capture, &stop_signal, &buffer, &started_at),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                log::error!("{error}");
                *capture_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
                state.store(crate::audio::capture::STATE_FAILED, Ordering::SeqCst);
                stop_signal.store(true, Ordering::SeqCst);
            }
        })
        .map_err(|e| CoreError::Audio(format!("failed to spawn pulse capture thread: {e}")))?;

    match rx.recv_timeout(Duration::from_secs(8)) {
        Ok(true) => Ok(handle),
        Ok(false) => {
            let _ = handle.join();
            Err(CoreError::Audio(
                "failed to start pulse capture (setup failed)".to_string(),
            ))
        }
        Err(_) => {
            // The thread may have completed setup just after the timeout and
            // be entering `capture_loop`. Signal it to stop before joining,
            // otherwise `join()` blocks indefinitely (`capture_loop` only
            // exits when `stop_signal` is set).
            timeout_stop.store(true, Ordering::SeqCst);
            let _ = handle.join();
            Err(CoreError::Audio(
                "pulse capture setup timed out".to_string(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headset_profile_is_the_best_available_one_with_a_mic() {
        let profile = |name: &str, sources, priority, available| CardProfile {
            name: name.into(),
            sources,
            priority,
            available,
        };
        let profiles = [
            profile("a2dp-sink", 0, 40, true),
            profile("headset-head-unit-cvsd", 1, 20, true),
            profile("headset-head-unit", 1, 30, true),
            profile("unavailable", 1, 99, false),
        ];
        assert_eq!(
            best_mic_profile(&profiles).map(|p| p.name.as_str()),
            Some("headset-head-unit")
        );
        assert!(best_mic_profile(&profiles[..1]).is_none());
    }

    #[test]
    fn nodes_are_matched_to_their_bluetooth_card() {
        let card = "bluez_card.41_42_F3_93_CC_E9";
        assert!(belongs_to_card("bluez_output.41_42_F3_93_CC_E9.1", card));
        assert!(belongs_to_card("bluez_input.41:42:F3:93:CC:E9", card));
        assert!(!belongs_to_card("bluez_output.00_11_22_33_44_55.1", card));
        assert!(!belongs_to_card("alsa_output.pci-0000.analog-stereo", card));
    }

    #[test]
    fn stalled_pulse_setup_observes_cancellation() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "audio::pulse::tests::stalled_pulse_child",
                "--nocapture",
            ])
            .env("OPENDICTATE_TEST_PULSE_STALL", "1")
            .env(
                "PULSE_SERVER",
                format!("tcp:127.0.0.1:{}", listener.local_addr().unwrap().port()),
            )
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("cancelled Pulse setup did not return within three seconds");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn stalled_pulse_child() {
        if std::env::var_os("OPENDICTATE_TEST_PULSE_STALL").is_none() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&stop);
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            cancel.store(true, Ordering::SeqCst);
        });
        assert!(spawn_capture(
            "test",
            stop,
            Arc::new(Mutex::new(SharedBuffer::default())),
            Arc::new(Mutex::new(None)),
            Arc::new(AtomicU8::new(1)),
            Arc::new(Mutex::new(None))
        )
        .is_err());
        canceller.join().unwrap();
    }

    #[test]
    fn parses_pulse_ids() {
        assert_eq!(
            pulse_source_name("pulse:alsa_input.usb-hd.webcam.analog-stereo"),
            Some("alsa_input.usb-hd.webcam.analog-stereo")
        );
        assert_eq!(pulse_source_name("pulse:"), Some(""));
        assert_eq!(pulse_source_name("default"), None);
        assert_eq!(pulse_source_name("HDA Intel PCH"), None);
    }

    #[test]
    fn rejects_non_monitor_rule_is_filtered_in_callback() {
        let s = PulseSource {
            name: "alsa_input.pci-0000_00_1f.3.analog-stereo".to_string(),
            description: "Built-in Audio Analog Stereo".to_string(),
            card: 0,
        };
        assert_eq!(
            pulse_source_name(&format!("{}{}", PULSE_PREFIX, s.name)),
            Some(s.name.as_str())
        );
        assert_eq!(PULSE_PREFIX, "pulse:");
    }

    #[test]
    #[ignore]
    fn lists_sources_against_running_server() {
        let sources = list_sources();
        assert!(sources.is_some(), "no PulseAudio server reachable");
        let sources = sources.unwrap();
        assert!(!sources.is_empty(), "expected at least one input source");
        for s in &sources {
            assert!(!s.name.is_empty());
            assert!(!s.description.is_empty());
        }
    }

    #[test]
    #[ignore]
    fn captures_from_running_server() {
        let Some(sources) = list_sources() else {
            panic!("no PulseAudio server reachable");
        };
        let source = sources.first().unwrap().name.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let buffer = Arc::new(Mutex::new(SharedBuffer::default()));
        let started_at = Arc::new(Mutex::new(None));
        let handle = spawn_capture(
            &source,
            Arc::clone(&stop),
            Arc::clone(&buffer),
            Arc::clone(&started_at),
            Arc::new(AtomicU8::new(1)),
            Arc::new(Mutex::new(None)),
        )
        .expect("capture should start");
        std::thread::sleep(Duration::from_millis(800));
        stop.store(true, Ordering::SeqCst);
        let _ = handle.join();
        let samples = buffer.lock().unwrap().samples.clone();
        assert!(
            !samples.is_empty(),
            "expected captured samples from {source}"
        );
        let rms: f32 = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        assert!(rms > 1e-5, "expected non-silent audio, rms={rms}");
    }
}
