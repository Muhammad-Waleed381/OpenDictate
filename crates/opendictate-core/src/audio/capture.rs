use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::error::{CoreError, Result};

pub const SAMPLE_RATE: u32 = 16_000;
pub const MAX_RECORDING_SECS: u64 = 120;
pub const MAX_RECORDING_SAMPLES: usize = (SAMPLE_RATE * MAX_RECORDING_SECS as u32) as usize;

pub(crate) const STATE_IDLE: u8 = 0;
const STATE_RECORDING: u8 = 1;
pub(crate) const STATE_FAILED: u8 = 2;

/// Which capture backend is currently driving the shared buffer.
enum CaptureHandle {
    /// cpal/ALSA capture stream (kept alive for its Drop impl).
    Alsa(#[allow(dead_code)] cpal::Stream),
    /// PulseAudio capture thread (Linux only).
    #[cfg(target_os = "linux")]
    Pulse(std::thread::JoinHandle<()>),
    None,
}

// SAFETY: cpal::Stream is !Send+!Sync as a conservative platform marker. The
// underlying capture handles are safe to move between threads when access is
// serialized through the Mutex, and the stream is only ever dropped from the
// thread that holds the lock.
#[repr(transparent)]
struct SharedCaptureHandle(Mutex<CaptureHandle>);
unsafe impl Send for SharedCaptureHandle {}
unsafe impl Sync for SharedCaptureHandle {}

/// Shared capture buffer with a monotonic base offset.
///
/// `base` counts the samples that have been dropped from the front of
/// `samples` — either evicted to enforce `MAX_RECORDING_SAMPLES` or discarded
/// by `clear_buffer()`. Consumers track an *absolute* watermark (total samples
/// ever appended) which maps to a buffer index as `watermark - base`, so
/// watermarks stay valid across front-evictions and buffer clears.
#[derive(Default)]
pub(crate) struct SharedBuffer {
    /// Live samples, oldest first. A deque keeps the front eviction that
    /// enforces `MAX_RECORDING_SAMPLES` O(1); a `Vec` drain would memmove up
    /// to 7.68 MB while the realtime capture callback holds this buffer.
    pub(crate) samples: std::collections::VecDeque<f32>,
    pub(crate) base: u64,
}

impl SharedBuffer {
    /// Appends samples, evicting from the front when the recording cap would
    /// be exceeded. Advances `base` by the number of evicted samples.
    pub(crate) fn push(&mut self, new_samples: &[f32]) {
        let to_add = new_samples.len();
        if self.samples.len() + to_add > MAX_RECORDING_SAMPLES {
            let excess = (self.samples.len() + to_add).saturating_sub(MAX_RECORDING_SAMPLES);
            let drain_len = excess.min(self.samples.len());
            for _ in 0..drain_len {
                self.samples.pop_front();
            }
            self.base += drain_len as u64;
        }
        self.samples.extend(new_samples.iter().copied());
    }

    /// Drops samples while retaining absolute consumer positions.
    pub(crate) fn clear(&mut self) {
        self.base += self.samples.len() as u64;
        self.samples.clear();
    }

    fn drain(&mut self) -> Vec<f32> {
        self.base += self.samples.len() as u64;
        self.samples.drain(..).collect()
    }

    /// Takes the samples before a quiet moment near `limit` and leaves the
    /// rest buffered, so a long recording can be decoded in parts without a
    /// word split across two of them. Empty while fewer than `limit` samples
    /// are buffered.
    pub(crate) fn take_front_at_quiet(&mut self, limit: usize) -> Vec<f32> {
        if limit == 0 || self.samples.len() < limit {
            return Vec::new();
        }
        let at = crate::audio::vad::quietest_split(self.samples.make_contiguous(), limit);
        self.base += at as u64;
        self.samples.drain(..at).collect()
    }

    /// Copies the samples from `start` (a buffer index) to the end.
    pub(crate) fn tail_from(&self, start: usize) -> Vec<f32> {
        self.samples.iter().skip(start).copied().collect()
    }
}

pub struct AudioRecorder {
    state: Arc<AtomicU8>,
    buffer: Arc<Mutex<SharedBuffer>>,
    stop_signal: Arc<AtomicBool>,
    stream: Arc<SharedCaptureHandle>,
    started_at: Arc<Mutex<Option<Instant>>>,
    capture_error: Arc<Mutex<Option<String>>>,
    lifecycle: Mutex<()>,
    /// Set while a Bluetooth headset is switched to its microphone profile.
    #[cfg(target_os = "linux")]
    headset: Mutex<Option<crate::audio::pulse::ProfileRestore>>,
}

impl Default for AudioRecorder {
    fn default() -> Self {
        Self::new()
    }
}

/// ALSA plugin/remap PCM names that cpal exposes as "input devices" but that
/// are not real microphones (rate converters, mixers, routing endpoints, ...).
const ALSA_PLUGIN_NAMES: &[&str] = &[
    "a52",
    "adsrs",
    "alaw",
    "asym",
    "autoconvert",
    "ctl",
    "dav",
    "dboss",
    "dshare",
    "dsnoop",
    "dsp",
    "dtable",
    "dup",
    "empty",
    "extplug",
    "file",
    "files",
    "hooks",
    "hw",
    "ioplug",
    "jack",
    "ladspa",
    "lfloat",
    "linear",
    "loop",
    "maflo",
    "mchmap",
    "mix",
    "mulaw",
    "multi",
    "null",
    "oss",
    "pipewire",
    "plug",
    "pulse",
    "rate",
    "route",
    "share",
    "shm",
    "softvol",
    "speex",
    "speexrate",
    "samplerate",
    "lavrate",
    "tee",
    "upmix",
    "usbstream",
    "vdownmix",
    "dmix",
    "sysdefault",
];

const NON_INPUT_PREFIXES: &[&str] = &[
    "dsnoop",
    "surround",
    "front",
    "rear",
    "center_lfe",
    "side",
    "dmix",
    "hw:",
    "plughw",
    "iec958",
    "null",
    "jack",
    "multi",
    "usbstream",
    "sysdefault",
];

pub fn is_usable_mic_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && !n.contains(':')
        && !n.contains('=')
        && !ALSA_PLUGIN_NAMES.contains(&n)
        && !NON_INPUT_PREFIXES.iter().any(|p| n.starts_with(p))
}

impl AudioRecorder {
    pub fn new() -> Self {
        Self {
            state: Arc::new(AtomicU8::new(STATE_IDLE)),
            buffer: Arc::new(Mutex::new(SharedBuffer::default())),
            stop_signal: Arc::new(AtomicBool::new(false)),
            stream: Arc::new(SharedCaptureHandle(Mutex::new(CaptureHandle::None))),
            started_at: Arc::new(Mutex::new(None)),
            capture_error: Arc::new(Mutex::new(None)),
            lifecycle: Mutex::new(()),
            #[cfg(target_os = "linux")]
            headset: Mutex::new(None),
        }
    }

    pub fn start(&self) -> Result<()> {
        let host = cpal::default_host();
        let device = host.default_input_device().ok_or_else(|| {
            CoreError::Audio("no microphone found; connect one and try again".to_string())
        })?;
        self.start_with_device(device)
    }

    /// Starts recording from a stored mic id.
    ///
    ///   - `"default"` / empty → the system default input (cpal/ALSA).
    ///   - `"pulse:<source>"` → that exact PulseAudio source (Linux).
    ///   - `"bluez:<card>"` → that Bluetooth headset (Linux).
    ///   - anything else → a cpal device name, falling back to the default.
    pub fn start_with_name(&self, id: &str) -> Result<()> {
        let trimmed = id.trim();
        if trimmed.is_empty() || trimmed == "default" {
            return self.start();
        }
        #[cfg(target_os = "linux")]
        if let Some(source) = crate::audio::pulse::pulse_source_name(trimmed) {
            if !source.is_empty() {
                // A saved source can disappear (an unplugged headset). Record
                // from the default device instead, as the cpal path does.
                return fall_back_to_default(source, self.start_pulse(source), || self.start());
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(card) = trimmed.strip_prefix(crate::audio::pulse::BLUETOOTH_PREFIX) {
            return fall_back_to_default(card, self.start_bluetooth(card), || self.start());
        }
        #[cfg(any(windows, target_os = "macos"))]
        if crate::audio::headset::is_bluetooth_mic(trimmed) {
            self.start_with_cpal_name(trimmed)?;
            self.wait_for_sound();
            return Ok(());
        }
        self.start_with_cpal_name(trimmed)
    }

    /// A Bluetooth headset delivers silence for a moment after its microphone
    /// is opened. Waits for sound (at most two seconds), so that the app does
    /// not say it is listening before it can hear.
    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    fn wait_for_sound(&self) {
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while Instant::now() < deadline
            && !self
                .buffer
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .samples
                .iter()
                .any(|sample| *sample != 0.0)
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Records from a Bluetooth headset, switching it to a profile with a
    /// microphone until the recording stops.
    #[cfg(target_os = "linux")]
    fn start_bluetooth(&self, card: &str) -> Result<()> {
        let (source, restore) = crate::audio::pulse::open_bluetooth_mic(card)?;
        self.start_pulse(&source)?;
        if let Some(restore) = restore {
            *self.headset.lock().unwrap_or_else(|e| e.into_inner()) = Some(restore);
            self.wait_for_sound();
        }
        Ok(())
    }

    /// PulseAudio capture from a named source (Linux).
    #[cfg(target_os = "linux")]
    pub fn start_pulse(&self, source: &str) -> Result<()> {
        let _lifecycle = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        self.prepare_start()?;
        self.state.store(STATE_RECORDING, Ordering::SeqCst);

        let handle = crate::audio::pulse::spawn_capture(
            source,
            Arc::clone(&self.stop_signal),
            Arc::clone(&self.buffer),
            Arc::clone(&self.started_at),
            Arc::clone(&self.state),
            Arc::clone(&self.capture_error),
        )
        .inspect_err(|_| self.settle_failed_start())?;
        *self.stream.0.lock().unwrap_or_else(|e| e.into_inner()) = CaptureHandle::Pulse(handle);
        log::info!("pulse recording started: {source}");
        Ok(())
    }

    /// Leaves the recorder consistent after a start that never began
    /// recording. Audio kept from an earlier failed session stays under
    /// `STATE_FAILED`, so the next start retains it instead of discarding it;
    /// with nothing buffered there is nothing to retain, and the recorder is
    /// idle. The reason stays readable through [`Self::capture_error`].
    fn settle_failed_start(&self) {
        *self.started_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let state = if self.buffered_samples() == 0 {
            STATE_IDLE
        } else {
            STATE_FAILED
        };
        self.state.store(state, Ordering::SeqCst);
    }

    fn start_with_cpal_name(&self, name: &str) -> Result<()> {
        let host = cpal::default_host();
        let device = host
            .input_devices()
            .map_err(|e| CoreError::Audio(format!("failed to list input devices: {e}")))?
            .find(|d| d.name().is_ok_and(|n| n == name));
        match device {
            Some(device) => match self.start_with_device(device) {
                Ok(()) => Ok(()),
                Err(e) => {
                    log::warn!(
                        "mic '{name}' failed to start ({e}), falling back to default device"
                    );
                    self.start()
                }
            },
            None => {
                log::warn!("mic '{name}' not found, falling back to default device");
                self.start()
            }
        }
    }

    pub fn list_input_devices() -> Vec<String> {
        cpal::default_host()
            .input_devices()
            .map(|devices| {
                devices
                    .filter_map(|d| d.name().ok())
                    .filter(|name| is_usable_mic_name(name))
                    .collect::<Vec<String>>()
            })
            .unwrap_or_default()
    }

    pub fn current_rms(&self) -> f32 {
        let buffer = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        let samples = &buffer.samples;
        if samples.is_empty() {
            return 0.0;
        }
        // The most recent 100 ms, newest samples last. Iterated in reverse so
        // no window copy is needed on the metering path.
        let count = (SAMPLE_RATE as usize / 10).min(samples.len());
        let mut sum_sq = 0.0f32;
        for sample in samples.iter().rev().take(count) {
            sum_sq += sample * sample;
        }
        (sum_sq / count as f32).sqrt()
    }

    /// Returns every sample appended since the given watermark and advances
    /// the watermark to the absolute end of the buffer. Used for streaming ASR,
    /// live captions, and KWS.
    ///
    /// The watermark is an *absolute* sample count (total samples ever
    /// appended), not a buffer index: front-drains and `clear_buffer` shift
    /// the buffer contents, so only the monotonic `SharedBuffer::base` offset
    /// keeps watermarks meaningful. Samples dropped from the front before an
    /// outdated watermark are gone for good; the consumer simply receives
    /// everything still available.
    pub fn take_since(&self, watermark: &mut u64) -> Vec<f32> {
        let buffer = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        let end = buffer.base + buffer.samples.len() as u64;
        let start = (*watermark).min(end).saturating_sub(buffer.base) as usize;
        let out = buffer.tail_from(start);
        *watermark = end;
        out
    }

    fn start_with_device(&self, device: cpal::Device) -> Result<()> {
        let _lifecycle = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        self.prepare_start()?;

        let default_config = device
            .default_input_config()
            .map_err(|e| CoreError::Audio(format!("failed to read input config: {e}")))?;
        let native_rate = default_config.sample_rate().0;
        let native_channels = default_config.channels();
        let config = cpal::StreamConfig {
            channels: native_channels,
            sample_rate: cpal::SampleRate(native_rate),
            buffer_size: cpal::BufferSize::Default,
        };
        // Log which device actually got opened. Several inputs can share a rate
        // and channel count (a USB headset and the built-in mic are both 48 kHz
        // mono here), so without the name the log cannot tell them apart — and
        // "recording from the wrong mic" looks identical to "the model is
        // broken": audio is captured, then the VAD reports no speech.
        let device_name = device
            .name()
            .unwrap_or_else(|_| "<unknown device>".to_string());
        log::info!(
            "capture: '{device_name}' native {native_rate} Hz / {native_channels} ch, target {SAMPLE_RATE} Hz mono"
        );

        let stream = match default_config.sample_format() {
            cpal::SampleFormat::I8 => self.build_typed_stream::<i8>(&device, &config),
            cpal::SampleFormat::I16 => self.build_typed_stream::<i16>(&device, &config),
            cpal::SampleFormat::I32 => self.build_typed_stream::<i32>(&device, &config),
            cpal::SampleFormat::I64 => self.build_typed_stream::<i64>(&device, &config),
            cpal::SampleFormat::U8 => self.build_typed_stream::<u8>(&device, &config),
            cpal::SampleFormat::U16 => self.build_typed_stream::<u16>(&device, &config),
            cpal::SampleFormat::U32 => self.build_typed_stream::<u32>(&device, &config),
            cpal::SampleFormat::U64 => self.build_typed_stream::<u64>(&device, &config),
            cpal::SampleFormat::F32 => self.build_typed_stream::<f32>(&device, &config),
            cpal::SampleFormat::F64 => self.build_typed_stream::<f64>(&device, &config),
            format => {
                return Err(CoreError::Audio(format!(
                    "unsupported microphone sample format: {format}"
                )))
            }
        }?;
        // Set the state before starting callbacks; an immediate error must not
        // be overwritten by a later successful-start assignment.
        self.state.store(STATE_RECORDING, Ordering::SeqCst);
        if let Err(err) = stream.play() {
            self.settle_failed_start();
            return Err(CoreError::Audio(format!("failed to start stream: {err}")));
        }

        *self.stream.0.lock().unwrap_or_else(|e| e.into_inner()) = CaptureHandle::Alsa(stream);
        *self.started_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        log::info!("recording started");
        Ok(())
    }

    fn prepare_start(&self) -> Result<()> {
        let state = self.state.load(Ordering::SeqCst);
        if state == STATE_RECORDING {
            return Err(CoreError::Audio("recording already in progress".into()));
        }
        self.stop_signal.store(true, Ordering::SeqCst);
        self.release_stream();
        // Retain audio from a failed source when reconnecting. A normal stop
        // already drained its session; a normal new start discards ambience.
        if state != STATE_FAILED {
            self.clear_buffer();
        }
        *self.capture_error.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.stop_signal.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn build_typed_stream<T>(
        &self,
        device: &cpal::Device,
        config: &cpal::StreamConfig,
    ) -> Result<cpal::Stream>
    where
        T: cpal::SizedSample,
        f32: cpal::FromSample<T>,
    {
        let buffer = Arc::clone(&self.buffer);
        let err_stop_signal = Arc::clone(&self.stop_signal);
        let state = Arc::clone(&self.state);
        let error = Arc::clone(&self.capture_error);
        let native_rate = config.sample_rate.0;
        let channels = config.channels as usize;
        let mut resampler = Resampler::new(native_rate, SAMPLE_RATE);
        device
            .build_input_stream(
                config,
                move |data: &[T], _: &cpal::InputCallbackInfo| {
                    // Stream destruction stops callbacks. Process a callback already
                    // in flight so stop_since receives the final captured samples.
                    let mono = convert_to_mono(data, channels);
                    let resampled = resampler.process(&mono);
                    buffer
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(&resampled);
                },
                move |err| {
                    let message = format!("audio stream error: {err}");
                    log::error!("{message}");
                    *error.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
                    err_stop_signal.store(true, Ordering::SeqCst);
                    state.store(STATE_FAILED, Ordering::SeqCst);
                },
                None,
            )
            .map_err(|e| CoreError::Audio(format!("failed to build input stream: {e}")))
    }

    /// Stops the active capture backend: drops the cpal stream or joins the
    /// PulseAudio thread. Must only be called after `stop_signal` is set.
    fn release_stream(&self) {
        let mut guard = self.stream.0.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *guard, CaptureHandle::None) {
            CaptureHandle::Alsa(_) => {}
            #[cfg(target_os = "linux")]
            CaptureHandle::Pulse(handle) => {
                let _ = handle.join();
            }
            CaptureHandle::None => {}
        }
    }

    fn stop_capture(&self) -> Result<()> {
        if self.state.load(Ordering::SeqCst) == STATE_IDLE {
            return Err(CoreError::Audio("no recording in progress".into()));
        }
        self.stop_signal.store(true, Ordering::SeqCst);
        self.release_stream();
        // Only after the stream is gone: the headset's source goes with it.
        #[cfg(target_os = "linux")]
        self.headset
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        *self.started_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.state.store(STATE_IDLE, Ordering::SeqCst);
        Ok(())
    }

    pub fn stop(&self) -> Result<Vec<f32>> {
        let _lifecycle = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_capture()?;
        Ok(self.drain_buffer())
    }

    /// Stops and joins the producer before returning the unread final audio.
    pub fn stop_since(&self, watermark: &mut u64) -> Result<Vec<f32>> {
        let _lifecycle = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_capture()?;
        let mut buffer = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        let end = buffer.base + buffer.samples.len() as u64;
        let start = (*watermark).min(end).saturating_sub(buffer.base) as usize;
        let out = buffer.tail_from(start);
        *watermark = end;
        buffer.clear();
        Ok(out)
    }

    /// Atomically takes the current utterance while keeping the microphone open.
    pub fn drain_buffer(&self) -> Vec<f32> {
        self.buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
    }

    /// Takes the front of the buffer, cut at a quiet moment near `limit`
    /// samples, while the microphone keeps recording into the rest.
    pub fn take_front_at_quiet(&self, limit: usize) -> Vec<f32> {
        self.buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take_front_at_quiet(limit)
    }

    pub fn sample_position(&self) -> u64 {
        let buffer = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        buffer.base + buffer.samples.len() as u64
    }

    pub fn buffered_samples(&self) -> usize {
        self.buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .samples
            .len()
    }

    /// Last asynchronous hardware error, retained after stop so callers can report it.
    pub fn capture_error(&self) -> Option<String> {
        self.capture_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn cancel(&self) -> Result<()> {
        let _lifecycle = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_capture()?;
        self.clear_buffer();
        Ok(())
    }

    pub fn is_recording(&self) -> bool {
        self.state.load(Ordering::SeqCst) == STATE_RECORDING
    }

    /// Clears the sample buffer without stopping the hardware stream.
    /// Used when handsfree mode holds the mic open but a new dictation session
    /// needs a clean starting point (discarding ambient audio captured so far).
    ///
    /// Existing watermarks stay valid: `SharedBuffer::clear` treats the dropped
    /// samples as front-drained, so consumers resume from the next appended
    /// sample instead of stalling until the buffer regrows past the old
    /// watermark.
    pub fn clear_buffer(&self) {
        self.buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

/// Returns `attempt` when the saved source started; otherwise logs why and
/// starts the default device. If that fails too, both reasons are reported.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn fall_back_to_default(
    source: &str,
    attempt: Result<()>,
    start_default: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let Err(error) = attempt else {
        return Ok(());
    };
    log::warn!("mic '{source}' failed to start ({error}), falling back to default device");
    start_default().map_err(|fallback| {
        let fallback = match fallback {
            CoreError::Audio(message) => message,
            other => other.to_string(),
        };
        CoreError::Audio(format!(
            "{fallback} (the saved microphone '{source}' also failed: {error})"
        ))
    })
}

/// Streaming sample-rate converter whose state spans capture callbacks.
///
/// Downsampling first removes what the lower rate cannot represent: left in,
/// sibilant energy above 8 kHz would fold into the speech band. The position
/// carries over between buffers, because restarting it would drop samples and
/// jump phase at every callback.
struct Resampler {
    step: f64,
    position: f64,
    previous: Option<f32>,
    taps: Vec<f32>,
    history: Vec<f32>,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        let step = from as f64 / to as f64;
        let taps = if step > 1.0 {
            low_pass_taps(step)
        } else {
            Vec::new()
        };
        Self {
            step,
            position: 0.0,
            previous: None,
            history: vec![0.0; taps.len().saturating_sub(1)],
            taps,
        }
    }

    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.step == 1.0 || input.is_empty() {
            return input.to_vec();
        }
        let filtered = self.filter(input);
        // Index 0 is the last sample of the previous buffer, so the interval
        // between two buffers is interpolated like any other.
        let mut samples = Vec::with_capacity(filtered.len() + 1);
        samples.extend(self.previous);
        samples.extend_from_slice(&filtered);
        let mut out = Vec::with_capacity((samples.len() as f64 / self.step) as usize + 1);
        while (self.position as usize) + 1 < samples.len() {
            let index = self.position as usize;
            let fraction = (self.position - index as f64) as f32;
            out.push(samples[index] * (1.0 - fraction) + samples[index + 1] * fraction);
            self.position += self.step;
        }
        self.position -= (samples.len() - 1) as f64;
        self.previous = samples.last().copied();
        out
    }

    fn filter(&mut self, input: &[f32]) -> Vec<f32> {
        if self.taps.is_empty() {
            return input.to_vec();
        }
        let overlap = self.history.len();
        let mut joined = std::mem::take(&mut self.history);
        joined.extend_from_slice(input);
        let filtered = (0..input.len())
            .map(|i| {
                self.taps
                    .iter()
                    .zip(&joined[i..])
                    .map(|(tap, sample)| tap * sample)
                    .sum()
            })
            .collect();
        self.history = joined[joined.len() - overlap..].to_vec();
        filtered
    }
}

/// Hann-windowed sinc low-pass just under the output Nyquist frequency.
fn low_pass_taps(step: f64) -> Vec<f32> {
    let length = ((step * 16.0) as usize | 1).min(255);
    let middle = (length / 2) as f64;
    let cutoff = 0.45 / step;
    let raw: Vec<f64> = (0..length)
        .map(|i| {
            let x = i as f64 - middle;
            let sinc = if x == 0.0 {
                2.0 * cutoff
            } else {
                (2.0 * std::f64::consts::PI * cutoff * x).sin() / (std::f64::consts::PI * x)
            };
            let window = 0.5 + 0.5 * (std::f64::consts::PI * x / (middle + 1.0)).cos();
            sinc * window
        })
        .collect();
    let gain: f64 = raw.iter().sum();
    raw.iter().map(|tap| (tap / gain) as f32).collect()
}

fn convert_to_mono<T: cpal::Sample>(data: &[T], channels: usize) -> Vec<f32>
where
    f32: cpal::FromSample<T>,
{
    // `chunks_exact(0)` panics and the division yields NaN. A device that
    // reports no channels produces no frames at all.
    if channels == 0 {
        return Vec::new();
    }
    data.chunks_exact(channels)
        .map(|frame| {
            frame
                .iter()
                .map(|&sample| sample.to_sample::<f32>())
                .sum::<f32>()
                / channels as f32
        })
        .collect()
}

impl Drop for AudioRecorder {
    fn drop(&mut self) {
        self.stop_signal.store(true, Ordering::SeqCst);
        self.release_stream();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frequency: f32, rate: u32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as usize)
            .map(|i| (2.0 * std::f32::consts::PI * frequency * i as f32 / rate as f32).sin())
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn resampling_keeps_speech_and_removes_what_would_alias() {
        let mut keep = Resampler::new(48_000, 16_000);
        let speech = keep.process(&tone(1_000.0, 48_000, 1.0));
        assert!(
            (rms(&speech[200..]) - 0.707).abs() < 0.02,
            "{}",
            rms(&speech[200..])
        );
        let mut remove = Resampler::new(48_000, 16_000);
        let sibilant = remove.process(&tone(12_000.0, 48_000, 1.0));
        assert!(rms(&sibilant[200..]) < 0.02, "{}", rms(&sibilant[200..]));
    }

    #[test]
    fn resampling_does_not_depend_on_callback_size() {
        let input = tone(440.0, 44_100, 1.0);
        let whole = Resampler::new(44_100, 16_000).process(&input);
        for size in [80, 256, 1024] {
            let mut resampler = Resampler::new(44_100, 16_000);
            let parts: Vec<f32> = input
                .chunks(size)
                .flat_map(|c| resampler.process(c))
                .collect();
            assert_eq!(parts.len(), whole.len(), "buffer {size}");
            for (a, b) in parts.iter().zip(&whole) {
                assert!((a - b).abs() < 1e-3, "buffer {size}");
            }
        }
    }

    #[test]
    fn upsampling_and_matching_rates_keep_the_expected_length() {
        assert_eq!(
            Resampler::new(16_000, 16_000).process(&[0.1, 0.2]),
            vec![0.1, 0.2]
        );
        let mut up = Resampler::new(8_000, 16_000);
        let total: usize = tone(200.0, 8_000, 1.0)
            .chunks(80)
            .map(|c| up.process(c).len())
            .sum();
        assert!((total as i64 - 16_000).abs() <= 2, "{total}");
    }

    #[test]
    fn integer_pcm_converts_to_normalized_mono() {
        assert_eq!(
            convert_to_mono(&[i16::MIN, i16::MIN, 0, 0], 2),
            vec![-1.0, 0.0]
        );
        assert_eq!(convert_to_mono(&[0u16, 32768u16], 1), vec![-1.0, 0.0]);
        assert_eq!(convert_to_mono(&[0.25f64, 0.75f64], 2), vec![0.5]);
    }

    #[test]
    fn draining_keeps_recording_and_preserves_absolute_positions() {
        let recorder = AudioRecorder::new();
        recorder.state.store(STATE_RECORDING, Ordering::SeqCst);
        recorder.buffer.lock().unwrap().push(&[1.0, 2.0]);
        assert_eq!(recorder.drain_buffer(), vec![1.0, 2.0]);
        assert!(recorder.is_recording());
        let mut watermark = 2;
        recorder.buffer.lock().unwrap().push(&[3.0]);
        assert_eq!(recorder.take_since(&mut watermark), vec![3.0]);
        assert_eq!(watermark, 3);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stop_since_joins_before_reading_final_callback_samples() {
        let recorder = AudioRecorder::new();
        recorder.state.store(STATE_RECORDING, Ordering::SeqCst);
        recorder.buffer.lock().unwrap().push(&[1.0, 2.0]);
        let stop = recorder.stop_signal.clone();
        let buffer = recorder.buffer.clone();
        let producer = std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            buffer.lock().unwrap().push(&[3.0, 4.0]);
        });
        *recorder.stream.0.lock().unwrap() = CaptureHandle::Pulse(producer);
        let mut watermark = 2;
        assert_eq!(recorder.stop_since(&mut watermark).unwrap(), vec![3.0, 4.0]);
        assert_eq!(watermark, 4);
        assert_eq!(recorder.sample_position(), 4);
        assert_eq!(recorder.buffered_samples(), 0);
    }

    #[test]
    fn new_recorder_is_idle() {
        let recorder = AudioRecorder::new();
        assert!(!recorder.is_recording());
        assert!(recorder.stop().is_err());
        assert!(recorder.cancel().is_err());
    }

    #[test]
    fn stop_without_start_errors() {
        let recorder = AudioRecorder::new();
        assert!(recorder.stop().is_err());
    }

    #[test]
    fn take_since_tracks_appends() {
        let recorder = AudioRecorder::new();
        {
            let mut buf = recorder.buffer.lock().unwrap();
            buf.push(&[1.0, 2.0, 3.0]);
        }
        let mut watermark: u64 = 0;
        assert_eq!(recorder.take_since(&mut watermark), vec![1.0, 2.0, 3.0]);
        assert_eq!(watermark, 3);
        // Nothing new → empty.
        assert!(recorder.take_since(&mut watermark).is_empty());
        {
            let mut buf = recorder.buffer.lock().unwrap();
            buf.push(&[4.0, 5.0]);
        }
        assert_eq!(recorder.take_since(&mut watermark), vec![4.0, 5.0]);
    }

    #[test]
    fn take_since_survives_front_drain_at_cap() {
        let recorder = AudioRecorder::new();
        // Fill to the cap so the next push drains from the front.
        let filled: Vec<f32> = (0..MAX_RECORDING_SAMPLES).map(|i| i as f32).collect();
        {
            let mut buf = recorder.buffer.lock().unwrap();
            buf.push(&filled);
        }
        let mut watermark: u64 = MAX_RECORDING_SAMPLES as u64;
        // Buffer is at the cap; push a batch → drains exactly that many from
        // the front. The old (index-based) implementation returned empty
        // forever after this point.
        let batch: Vec<f32> = vec![9.0; 100];
        {
            let mut buf = recorder.buffer.lock().unwrap();
            buf.push(&batch);
        }
        let drained = recorder.take_since(&mut watermark);
        assert_eq!(drained.len(), 100);
        assert_eq!(drained[0], 9.0);
        // Watermark is absolute: cap drained + cap buffered + new batch.
        assert_eq!(watermark, MAX_RECORDING_SAMPLES as u64 + 100);
    }

    #[test]
    fn take_front_at_quiet_cuts_in_the_pause_and_keeps_the_rest() {
        let recorder = AudioRecorder::new();
        // 10 s of speech-like noise with a pause from 8.5 s to 8.7 s.
        let mut audio: Vec<f32> = (0..160_000)
            .map(|i| ((i * 7919) % 200) as f32 / 400.0)
            .collect();
        audio[136_000..139_200].fill(0.0);
        recorder.buffer.lock().unwrap().push(&audio);
        let mut watermark = 0u64;

        assert!(recorder.take_front_at_quiet(200_000).is_empty());
        let front = recorder.take_front_at_quiet(160_000);
        assert!(
            (136_000..=139_200).contains(&front.len()),
            "cut at {}",
            front.len()
        );
        assert_eq!(front[..], audio[..front.len()]);
        // The rest stays buffered, and absolute watermarks still line up.
        assert_eq!(recorder.buffered_samples(), audio.len() - front.len());
        assert_eq!(recorder.take_since(&mut watermark), audio[front.len()..]);
    }

    #[test]
    fn take_since_survives_clear_buffer() {
        let recorder = AudioRecorder::new();
        {
            let mut buf = recorder.buffer.lock().unwrap();
            buf.push(&[1.0, 2.0, 3.0, 4.0]);
        }
        let mut watermark: u64 = 2;
        // clear_buffer with a stale watermark used to stall consumers until
        // the buffer regrew past the old watermark, then skip fresh audio.
        recorder.clear_buffer();
        assert!(recorder.take_since(&mut watermark).is_empty());
        {
            let mut buf = recorder.buffer.lock().unwrap();
            buf.push(&[7.0, 8.0]);
        }
        assert_eq!(recorder.take_since(&mut watermark), vec![7.0, 8.0]);
        assert_eq!(watermark, 6);
    }

    #[test]
    fn cleared_buffer_delivers_samples_appended_before_next_poll() {
        let recorder = AudioRecorder::new();
        recorder.buffer.lock().unwrap().push(&[1.0, 2.0, 3.0, 4.0]);
        let mut watermark = 4;
        recorder.clear_buffer();
        recorder.buffer.lock().unwrap().push(&[7.0, 8.0]);
        assert_eq!(recorder.take_since(&mut watermark), vec![7.0, 8.0]);
        assert_eq!(watermark, 6);
    }

    #[test]
    fn failed_capture_can_be_stopped_without_losing_audio() {
        let recorder = AudioRecorder::new();
        recorder.state.store(STATE_FAILED, Ordering::SeqCst); // asynchronous capture failure
        recorder.buffer.lock().unwrap().push(&[1.0, 2.0]);
        assert!(!recorder.is_recording());
        assert_eq!(recorder.stop().unwrap(), vec![1.0, 2.0]);
        assert_eq!(recorder.buffer.lock().unwrap().base, 2);
    }

    #[test]
    fn take_since_with_future_watermark_returns_empty() {
        let recorder = AudioRecorder::new();
        {
            let mut buf = recorder.buffer.lock().unwrap();
            buf.push(&[1.0]);
        }
        let mut watermark: u64 = 1_000_000;
        assert!(recorder.take_since(&mut watermark).is_empty());
        assert_eq!(watermark, 1);
    }

    #[test]
    fn failed_saved_source_falls_back_to_the_default_device() {
        let mut fallback_ran = false;
        assert!(fall_back_to_default(
            "pulse-source",
            Err(CoreError::Audio("source missing".into())),
            || {
                fallback_ran = true;
                Ok(())
            }
        )
        .is_ok());
        assert!(fallback_ran);

        let mut fallback_ran = false;
        assert!(fall_back_to_default("pulse-source", Ok(()), || {
            fallback_ran = true;
            Ok(())
        })
        .is_ok());
        assert!(!fallback_ran, "a source that started needs no fallback");

        let error = fall_back_to_default(
            "pulse-source",
            Err(CoreError::Audio("source missing".into())),
            || Err(CoreError::Audio("no microphone found".into())),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("no microphone found"), "{error}");
        assert!(error.contains("pulse-source"), "{error}");
        assert!(error.contains("source missing"), "{error}");
    }

    #[test]
    fn failed_start_leaves_an_idle_recorder_or_keeps_retained_audio() {
        // Nothing buffered: the failed attempt never recorded, so the
        // recorder is idle and the next start begins cleanly.
        let recorder = AudioRecorder::new();
        recorder.state.store(STATE_RECORDING, Ordering::SeqCst);
        *recorder.started_at.lock().unwrap() = Some(Instant::now());
        recorder.settle_failed_start();
        assert!(!recorder.is_recording());
        assert_eq!(recorder.state.load(Ordering::SeqCst), STATE_IDLE);
        assert!(recorder.started_at.lock().unwrap().is_none());
        assert!(recorder.prepare_start().is_ok());

        // Audio retained from an earlier failed session survives the failed
        // attempt and the fallback start that follows it.
        let recorder = AudioRecorder::new();
        recorder.buffer.lock().unwrap().push(&[1.0, 2.0]);
        recorder.state.store(STATE_RECORDING, Ordering::SeqCst);
        recorder.settle_failed_start();
        assert_eq!(recorder.state.load(Ordering::SeqCst), STATE_FAILED);
        assert!(recorder.prepare_start().is_ok());
        assert_eq!(recorder.buffered_samples(), 2);
    }

    /// Runs a Pulse start against an unreachable server in a child process,
    /// so the server address does not leak into other tests.
    #[cfg(target_os = "linux")]
    #[test]
    fn unreachable_pulse_source_leaves_the_recorder_ready_to_fall_back() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "audio::capture::tests::unreachable_pulse_source_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("OPENDICTATE_TEST_PULSE_MISSING", "1")
            .env("PULSE_SERVER", format!("tcp:127.0.0.1:{port}"))
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unreachable_pulse_source_child() {
        if std::env::var_os("OPENDICTATE_TEST_PULSE_MISSING").is_none() {
            return;
        }
        let recorder = AudioRecorder::new();
        assert!(recorder.start_pulse("opendictate-missing-source").is_err());
        assert!(!recorder.is_recording());
        assert_eq!(recorder.state.load(Ordering::SeqCst), STATE_IDLE);
        assert!(matches!(
            *recorder.stream.0.lock().unwrap(),
            CaptureHandle::None
        ));
        assert!(recorder.capture_error().is_some());
        // The default-device start that follows begins from a clean state.
        assert!(recorder.prepare_start().is_ok());
        assert!(recorder.capture_error().is_none());
        assert!(!recorder.stop_signal.load(Ordering::SeqCst));
    }

    #[test]
    fn rejects_alsa_plugin_junk() {
        for junk in [
            "lavrate",
            "samplerate",
            "speexrate",
            "pipewire",
            "pulse",
            "speex",
            "upmix",
            "vdownmix",
            "dsnoop:CARD=PCH,DEV=0",
            "hw:0,0",
            "surround21",
            "dmix",
            "sysdefault",
            "jack",
            "multi",
            "usbstream",
            "plughw:0",
        ] {
            assert!(!is_usable_mic_name(junk), "{junk} should be rejected");
        }
    }

    #[test]
    fn accepts_real_mics_and_default() {
        for mic in [
            "default",
            "HDA Intel PCH",
            "USB Audio",
            "HD Webcam C270",
            "Jabra Evolve 20",
            "sof-hda-dsp",
            "Built-in Microphone",
        ] {
            assert!(is_usable_mic_name(mic), "{mic} should be accepted");
        }
    }
}
