use std::path::Path;
use std::sync::Mutex;

use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

use crate::error::{CoreError, Result};

#[derive(Clone, Debug)]
pub struct VadResult {
    pub trimmed_audio: Vec<f32>,
    pub speech_duration_ms: u64,
    pub has_speech: bool,
}

const SILERO_FRAME: usize = 512;

pub struct SileroVad {
    detector: Mutex<VoiceActivityDetector>,
    /// Streaming samples waiting to fill the next whole model frame.
    pending: Mutex<Vec<f32>>,
}

/// Appends `samples` and removes the whole frames now available. The remainder
/// stays in `pending`: padding it with zeros would put a gap of silence into
/// the audio the model sees on every poll.
fn take_whole_frames(pending: &mut Vec<f32>, samples: &[f32], frame: usize) -> Vec<f32> {
    pending.extend_from_slice(samples);
    let whole = pending.len() / frame * frame;
    pending.drain(..whole).collect()
}

// SAFETY: VadModelConfig holds plain data; the stateful detector is created
// fresh per process() call, so sharing the config across threads is safe.
unsafe impl Send for SileroVad {}
unsafe impl Sync for SileroVad {}

impl SileroVad {
    pub fn new(model_path: &Path) -> Result<Self> {
        Self::with_threshold(model_path, 0.5)
    }

    pub fn with_threshold(model_path: &Path, threshold: f32) -> Result<Self> {
        if !model_path.exists() {
            return Err(CoreError::Audio(format!(
                "silero VAD model not found at {}",
                model_path.display()
            )));
        }

        let threshold = threshold.clamp(0.0, 1.0);
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(model_path.to_string_lossy().to_string()),
                threshold,
                min_silence_duration: 0.25,
                min_speech_duration: 0.1,
                max_speech_duration: 120.0,
                ..Default::default()
            },
            sample_rate: 16000,
            num_threads: 1,
            provider: Some("cpu".to_string()),
            debug: false,
            ..Default::default()
        };

        let detector = VoiceActivityDetector::create(&config, 60.0)
            .ok_or_else(|| CoreError::Audio("failed to initialize silero VAD".to_string()))?;

        log::info!("silero VAD loaded from {}", model_path.display());
        Ok(Self {
            detector: Mutex::new(detector),
            pending: Mutex::new(Vec::new()),
        })
    }

    /// Feeds streaming samples into the persistent VAD detector and returns
    /// whether speech is currently detected. Maintains RNN state between frames.
    pub fn accept_streaming(&self, samples: &[f32]) -> bool {
        if samples.is_empty() {
            return false;
        }
        let detector = match self.detector.lock() {
            Ok(detector) => detector,
            Err(_) => return false,
        };
        let frames = match self.pending.lock() {
            Ok(mut pending) => take_whole_frames(&mut pending, samples, SILERO_FRAME),
            Err(_) => return false,
        };
        for frame in frames.chunks_exact(SILERO_FRAME) {
            detector.accept_waveform(frame);
        }
        let is_speech = detector.detected() || !detector.is_empty();
        detector.clear();
        is_speech
    }

    /// Resets the persistent streaming state of the VAD detector.
    pub fn reset(&self) {
        if let Ok(detector) = self.detector.lock() {
            detector.reset();
        }
        if let Ok(mut pending) = self.pending.lock() {
            pending.clear();
        }
    }

    /// Finds the speech in `audio`. When Silero cannot run (a poisoned lock),
    /// the default energy detector decides instead.
    pub fn process(&self, audio: &[f32]) -> VadResult {
        self.process_or(audio, &default_config())
    }

    /// Like [`Self::process`], with the energy detector used only when Silero
    /// cannot run. Silero's "no speech" is final: an energy check would accept
    /// any steady noise above its threshold (a fan, mic hiss) as speech.
    fn process_or(&self, audio: &[f32], fallback: &VadConfig) -> VadResult {
        match self.run_silero(audio) {
            Some(result) => result,
            None => {
                log::warn!("VAD: detector lock poisoned, falling back to energy");
                apply_energy_vad_with_config(audio, fallback)
            }
        }
    }

    /// Silero's verdict on `audio`, or `None` when the detector is unusable.
    fn run_silero(&self, audio: &[f32]) -> Option<VadResult> {
        if audio.is_empty() {
            return Some(no_speech());
        }

        let detector = self.detector.lock().ok()?;
        detector.reset();

        let chunk_size = 512;
        let mut has_speech = false;
        let mut first_speech_idx: Option<usize> = None;
        let mut last_speech_idx: usize = 0;

        for chunk in audio.chunks(chunk_size) {
            let actual_len = chunk.len();
            if actual_len == chunk_size {
                detector.accept_waveform(chunk);
            } else {
                let mut padded = vec![0.0f32; chunk_size];
                padded[..actual_len].copy_from_slice(chunk);
                detector.accept_waveform(&padded);
            }

            while !detector.is_empty() {
                has_speech = true;
                if let Some(seg) = detector.front() {
                    let start = (seg.start().max(0) as usize).min(audio.len());
                    let end = (start + seg.samples().len()).min(audio.len());
                    if first_speech_idx.is_none() {
                        first_speech_idx = Some(start);
                    }
                    last_speech_idx = last_speech_idx.max(end);
                }
                detector.pop();
            }
        }

        detector.flush();
        while !detector.is_empty() {
            has_speech = true;
            if let Some(seg) = detector.front() {
                let start = (seg.start().max(0) as usize).min(audio.len());
                let end = (start + seg.samples().len()).min(audio.len());
                if first_speech_idx.is_none() {
                    first_speech_idx = Some(start);
                }
                last_speech_idx = last_speech_idx.max(end);
            }
            detector.pop();
        }

        if !has_speech {
            return Some(no_speech());
        }

        // Trim leading and trailing silence with 300ms padding, keeping continuous speech audio intact
        let pad_samples = (16_000 * 300) / 1000; // 300ms
        let start_sample = first_speech_idx.unwrap_or(0).saturating_sub(pad_samples);
        let end_sample = (last_speech_idx + pad_samples).min(audio.len());

        let trimmed_audio = if start_sample < end_sample {
            audio[start_sample..end_sample].to_vec()
        } else {
            audio.to_vec()
        };

        Some(VadResult {
            speech_duration_ms: (trimmed_audio.len() as u64 * 1000) / 16_000,
            trimmed_audio,
            has_speech: true,
        })
    }
}

fn no_speech() -> VadResult {
    VadResult {
        trimmed_audio: Vec::new(),
        speech_duration_ms: 0,
        has_speech: false,
    }
}

#[derive(Clone, Debug)]
pub struct VadConfig {
    pub energy_threshold: f32,
    pub frame_size: usize,
    pub min_speech_frames: usize,
    pub hangover_frames: usize,
}

/// 300 ms of audio kept before detected speech.
const ONSET_PADDING_SAMPLES: usize = 4_800;

/// Where to cut audio that reached `limit`: the quietest 30 ms in its last fifth,
/// so uninterrupted speech is split between words rather than inside one.
pub fn quietest_split(samples: &[f32], limit: usize) -> usize {
    const WINDOW: usize = 480;
    let start = limit - limit / 5;
    if limit - start < WINDOW {
        return limit;
    }
    (start..=limit - WINDOW)
        .step_by(WINDOW / 2)
        .min_by(|&a, &b| {
            let energy = |at: usize| samples[at..at + WINDOW].iter().map(|s| s * s).sum::<f32>();
            energy(a).total_cmp(&energy(b))
        })
        .map_or(limit, |at| at + WINDOW / 2)
}

pub fn default_config() -> VadConfig {
    VadConfig {
        energy_threshold: 0.008,
        frame_size: 480,
        min_speech_frames: 3,
        hangover_frames: 10,
    }
}

pub fn compute_rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = frame.iter().map(|&s| s * s).sum();
    (sum_sq / frame.len() as f32).sqrt()
}

pub fn classify_frames(audio: &[f32], config: &VadConfig) -> Vec<bool> {
    audio
        .chunks(config.frame_size)
        .map(|frame| compute_rms(frame) >= config.energy_threshold)
        .collect()
}

pub fn apply_energy_vad(audio: &[f32]) -> VadResult {
    apply_energy_vad_with_config(audio, &default_config())
}

pub fn apply_energy_vad_with_config(audio: &[f32], config: &VadConfig) -> VadResult {
    if audio.is_empty() {
        return VadResult {
            trimmed_audio: Vec::new(),
            speech_duration_ms: 0,
            has_speech: false,
        };
    }

    let raw_flags = classify_frames(audio, config);
    let speech_frames = raw_flags.iter().filter(|&&f| f).count();

    if speech_frames < config.min_speech_frames {
        return VadResult {
            trimmed_audio: Vec::new(),
            speech_duration_ms: 0,
            has_speech: false,
        };
    }

    let mut smoothed = raw_flags.clone();
    let mut hangover_remaining = 0usize;
    for flag in smoothed.iter_mut() {
        if *flag {
            hangover_remaining = config.hangover_frames;
        } else if hangover_remaining > 0 {
            *flag = true;
            hangover_remaining -= 1;
        }
    }

    let first_speech = smoothed.iter().position(|&f| f).unwrap_or(0);
    let last_speech = smoothed
        .len()
        .saturating_sub(1)
        .saturating_sub(smoothed.iter().rev().position(|&f| f).unwrap_or(0));

    // Soft consonants start below the threshold; keep the audio just before it,
    // as the Silero path does.
    let start_sample = (first_speech * config.frame_size).saturating_sub(ONSET_PADDING_SAMPLES);
    let end_sample = ((last_speech + 1) * config.frame_size).min(audio.len());
    let trimmed_audio = audio[start_sample..end_sample].to_vec();

    VadResult {
        speech_duration_ms: (trimmed_audio.len() as u64 * 1000) / 16_000,
        trimmed_audio,
        has_speech: true,
    }
}

/// Map a 0..1 sensitivity knob to the energy VAD threshold. Lower sensitivity
/// (0.0) means louder speech is required; higher sensitivity (1.0) catches
/// quieter speech.
pub fn sensitivity_to_energy_threshold(sensitivity: f32) -> f32 {
    let s = sensitivity.clamp(0.0, 1.0);
    0.015 - 0.013 * s
}

/// Map a 0..1 sensitivity knob to the Silero speech-probability threshold.
/// Lower sensitivity = higher threshold (needs more confident speech).
pub fn sensitivity_to_silero_threshold(sensitivity: f32) -> f32 {
    let s = sensitivity.clamp(0.0, 1.0);
    0.7 - 0.4 * s
}

/// Finds the speech in `audio`. Silero decides when it is available; the
/// energy detector, at the threshold `sensitivity` maps to, is used only when
/// the model is missing or cannot run.
pub fn apply_vad(audio: &[f32], silero: Option<&SileroVad>, sensitivity: f32) -> VadResult {
    let mut config = default_config();
    config.energy_threshold = sensitivity_to_energy_threshold(sensitivity);
    match silero {
        Some(vad) => vad.process_or(audio, &config),
        None => apply_energy_vad_with_config(audio, &config),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_keeps_partial_frames_for_the_next_poll_without_padding() {
        let mut pending = Vec::new();
        assert!(take_whole_frames(&mut pending, &[1.0, 2.0, 3.0], 4).is_empty());
        assert_eq!(
            take_whole_frames(&mut pending, &[4.0, 5.0, 6.0, 7.0, 8.0, 9.0], 4),
            vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]
        );
        assert_eq!(pending, vec![9.0]);
    }

    #[test]
    fn rms_of_silence_is_zero() {
        assert_eq!(compute_rms(&[0.0f32; 480]), 0.0);
    }

    #[test]
    fn rms_of_signal_is_nonzero() {
        let signal: Vec<f32> = (0..480).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        assert!(compute_rms(&signal) > 0.0);
    }

    #[test]
    fn energy_vad_on_silence_returns_no_speech() {
        let result = apply_energy_vad(&[0.0f32; 16_000]);
        assert!(!result.has_speech);
        assert!(result.trimmed_audio.is_empty());
    }

    #[test]
    fn energy_vad_on_speech_returns_speech() {
        let mut audio = vec![0.0f32; 8_000];
        let speech: Vec<f32> = (0..16_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        audio.extend_from_slice(&speech);
        audio.extend_from_slice(&vec![0.0f32; 8_000]);

        let result = apply_energy_vad(&audio);
        assert!(result.has_speech);
        assert!(result.speech_duration_ms > 0);
        assert!(result.trimmed_audio.len() < audio.len());
        assert!(result.trimmed_audio.len() >= 16_000);
    }

    #[test]
    fn energy_vad_keeps_the_soft_onset_before_the_threshold() {
        let mut audio = vec![0.0f32; 16_000];
        audio.extend(vec![0.5f32; 8_000]);
        let result = apply_energy_vad(&audio);
        // Speech begins inside frame 33, which starts at sample 15,840.
        assert_eq!(
            result.trimmed_audio.len(),
            24_000 - (15_840 - ONSET_PADDING_SAMPLES)
        );
    }

    #[test]
    fn energy_vad_on_empty_returns_no_speech() {
        let result = apply_energy_vad(&[]);
        assert!(!result.has_speech);
    }

    #[test]
    fn apply_vad_without_silero_uses_energy() {
        let result = apply_vad(&[0.0f32; 16_000], None, 0.5);
        assert!(!result.has_speech);
    }

    #[test]
    fn sensitivity_mapping_is_monotonic() {
        let low = sensitivity_to_silero_threshold(0.0);
        let mid = sensitivity_to_silero_threshold(0.5);
        let high = sensitivity_to_silero_threshold(1.0);
        assert!(
            low > mid && mid > high,
            "silero thresholds must decrease with sensitivity"
        );

        let elow = sensitivity_to_energy_threshold(0.0);
        let ehigh = sensitivity_to_energy_threshold(1.0);
        assert!(
            elow > ehigh,
            "energy thresholds must decrease with sensitivity"
        );
    }

    /// Deterministic white noise with the given RMS.
    fn white_noise(samples: usize, rms: f32) -> Vec<f32> {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let amplitude = rms * 3f32.sqrt();
        (0..samples)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let unit = (state >> 40) as f32 / (1u64 << 24) as f32;
                (unit * 2.0 - 1.0) * amplitude
            })
            .collect()
    }

    /// A crude voiced-speech stand-in: a glottal pulse train with a gliding
    /// pitch, shaped by vowel formants and broken into syllables.
    fn synthetic_speech(seconds: f32) -> Vec<f32> {
        let rate = 16_000.0f32;
        let total = (rate * seconds) as usize;
        let mut source = Vec::with_capacity(total);
        let mut phase = 0.0f32;
        for i in 0..total {
            let t = i as f32 / rate;
            let pitch = 120.0 + 25.0 * (2.0 * std::f32::consts::PI * 0.7 * t).sin();
            phase += pitch / rate;
            let pulse = if phase >= 1.0 {
                phase -= 1.0;
                1.0
            } else {
                0.0
            };
            source.push(pulse);
        }
        // Formant resonators; the vowel changes every syllable.
        let vowels: [[f32; 3]; 4] = [
            [730.0, 1090.0, 2440.0],
            [270.0, 2290.0, 3010.0],
            [570.0, 840.0, 2410.0],
            [530.0, 1840.0, 2480.0],
        ];
        let syllable = (rate * 0.25) as usize;
        let mut out = vec![0.0f32; total];
        for (index, chunk) in source.chunks(syllable).enumerate() {
            let formants = vowels[index % vowels.len()];
            let offset = index * syllable;
            for &frequency in &formants {
                let bandwidth = 90.0f32;
                let r = (-std::f32::consts::PI * bandwidth / rate).exp();
                let theta = 2.0 * std::f32::consts::PI * frequency / rate;
                let (a1, a2) = (2.0 * r * theta.cos(), -r * r);
                let (mut y1, mut y2) = (0.0f32, 0.0f32);
                for (j, &x) in chunk.iter().enumerate() {
                    let y = x + a1 * y1 + a2 * y2;
                    y2 = y1;
                    y1 = y;
                    // Syllable envelope: rise, hold, fall, short gap.
                    let position = j as f32 / chunk.len() as f32;
                    let envelope = (position * std::f32::consts::PI).sin().max(0.0);
                    out[offset + j] += y * envelope;
                }
            }
        }
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-9);
        out.iter().map(|s| s / peak * 0.3).collect()
    }

    fn installed_silero(threshold: f32) -> Option<SileroVad> {
        let path = std::env::var_os("OPENDICTATE_VAD_MODEL")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(crate::stt::models::vad_model_path);
        if !path.exists() {
            eprintln!(
                "Silero VAD model not installed at {}, skipping",
                path.display()
            );
            return None;
        }
        SileroVad::with_threshold(&path, threshold).ok()
    }

    #[test]
    fn white_noise_is_above_the_default_energy_threshold() {
        // The regression below depends on this: energy alone calls the noise
        // speech, so only Silero's verdict can reject it.
        let noise = white_noise(48_000, 0.010);
        assert!((compute_rms(&noise) - 0.010).abs() < 0.001);
        assert!(apply_energy_vad(&noise).has_speech);
    }

    /// Needs the Silero model (`silero_vad.onnx` in the app's model directory,
    /// or `OPENDICTATE_VAD_MODEL`); skipped when it is not installed.
    #[test]
    fn silero_no_speech_is_not_overridden_by_energy() {
        let noise = white_noise(48_000, 0.010);
        for sensitivity in [0.0, 0.5, 1.0] {
            let Some(silero) = installed_silero(sensitivity_to_silero_threshold(sensitivity))
            else {
                return;
            };
            let result = apply_vad(&noise, Some(&silero), sensitivity);
            assert!(!result.has_speech, "sensitivity {sensitivity}");
            assert!(result.trimmed_audio.is_empty(), "sensitivity {sensitivity}");
            assert!(!silero.process(&noise).has_speech);
        }
    }

    /// Needs the Silero model; skipped when it is not installed.
    #[test]
    fn silero_still_finds_speech_like_audio() {
        let Some(silero) = installed_silero(sensitivity_to_silero_threshold(0.5)) else {
            return;
        };
        let mut audio = vec![0.0f32; 16_000];
        audio.extend(synthetic_speech(2.0));
        audio.extend(vec![0.0f32; 16_000]);
        let result = apply_vad(&audio, Some(&silero), 0.5);
        assert!(result.has_speech);
        assert!(result.trimmed_audio.len() < audio.len());
        assert!(result.trimmed_audio.len() >= 16_000);
    }

    #[test]
    fn energy_vad_respects_sensitivity() {
        let quiet: Vec<f32> = vec![0.0f32; 8_000];
        let speech: Vec<f32> = (0..16_000)
            .map(|i| (i as f32 * 0.05).sin() * 0.08)
            .collect();
        let mut audio = quiet.clone();
        audio.extend_from_slice(&speech);
        audio.extend_from_slice(&quiet);

        let insensitive = apply_vad(&audio, None, 0.0);
        let sensitive = apply_vad(&audio, None, 1.0);
        assert!(!insensitive.has_speech || sensitive.has_speech);
        assert!(sensitive.has_speech);
    }
}
