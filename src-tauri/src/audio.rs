use rodio::{buffer::SamplesBuffer, OutputStream, Sink};

/// Audio cues for dictation state, synthesized at runtime (no bundled
/// assets). Each cue is a small piece of music rather than a beep:
///
/// - Listening: two soft electric-piano tines rising a fifth (E5 to B5).
/// - Sleeping: the same pair falling, darker and slower, so the two are easy
///   to tell apart.
/// - Inserted: one bright tine (E6) over a quiet octave below.
/// - Error: two muted wooden notes stepping down (Eb4 to Bb3), the second
///   sagging slightly in pitch. Low and woody, so it never reads as success.
///
/// Every note fades in over a few milliseconds (no click), decays
/// exponentially, and the cue passes through a short room before it plays.
/// Playback runs on a detached thread and fails silently.
#[derive(Debug, Clone, Copy)]
pub enum SoundEvent {
    Listening,
    Inserted,
    Error,
    Sleeping,
}

const SAMPLE_RATE: u32 = 48_000;
const SR: f64 = SAMPLE_RATE as f64;
const TAU: f64 = std::f64::consts::TAU;

/// The loudest sample at full volume. Puts the cues within about 1 dB of the
/// old beeps' loudness, so existing volume settings still fit.
const PEAK: f32 = 0.7;

fn len(seconds: f64) -> usize {
    (seconds * SR) as usize
}

/// A raised-cosine fade-in over `attack` seconds, then exponential decay.
fn envelope(t: f64, attack: f64, tau: f64) -> f64 {
    let rise = if t < attack {
        0.5 - 0.5 * (std::f64::consts::PI * t / attack).cos()
    } else {
        1.0
    };
    rise * (-t / tau).exp()
}

/// Fades the last 20 ms of a note to silence, so a note that is still
/// ringing when it ends does not click.
fn release(mut note: Vec<f64>) -> Vec<f64> {
    let n = note.len();
    let fade = len(0.02).min(n);
    for (j, s) in note[n - fade..].iter_mut().enumerate() {
        *s *= 0.5 + 0.5 * (std::f64::consts::PI * (j + 1) as f64 / fade as f64).cos();
    }
    note
}

/// A soft electric-piano tine: 1:1 FM whose brightness dies within ~50 ms,
/// a quiet second harmonic, and a brief struck partial for the attack.
fn tine(freq: f64, seconds: f64, bright: f64, tau: f64, sparkle: f64) -> Vec<f64> {
    release(
        (0..len(seconds))
            .map(|i| {
                let t = i as f64 / SR;
                let phase = TAU * freq * t;
                let index = bright * (-t / 0.045).exp();
                let mut y = (phase + index * phase.sin()).sin();
                y += 0.18 * (2.0 * phase).sin() * (-t / (tau * 0.5)).exp();
                y += sparkle * (4.2 * phase).sin() * (-t / 0.018).exp();
                y * envelope(t, 0.003, tau)
            })
            .collect(),
    )
}

/// A muted wooden bar: marimba-like modal partials (1, 3.93, 9.2) whose
/// overtones die fast. `droop` bends the pitch down by that many semitones.
fn mallet(freq: f64, seconds: f64, tau: f64, droop: f64) -> Vec<f64> {
    let mut phase = 0.0;
    release(
        (0..len(seconds))
            .map(|i| {
                let t = i as f64 / SR;
                let f = freq * 2f64.powf(-droop * (1.0 - (-t / 0.12).exp()) / 12.0);
                phase += TAU * f / SR;
                let mut y = phase.sin();
                y += 0.22 * (3.93 * phase).sin() * (-t / 0.025).exp();
                y += 0.06 * (9.2 * phase).sin() * (-t / 0.008).exp();
                y * envelope(t, 0.003, tau)
            })
            .collect(),
    )
}

/// Mixes notes, each `(start seconds, gain, samples)`, into one buffer.
fn place(notes: &[(f64, f64, Vec<f64>)], seconds: f64) -> Vec<f64> {
    let mut out = vec![0.0; len(seconds)];
    for (start, gain, note) in notes {
        let offset = len(*start);
        for (slot, sample) in out.iter_mut().skip(offset).zip(note) {
            *slot += gain * sample;
        }
    }
    out
}

/// A small room: Freeverb's four damped combs into two allpasses, with the
/// delays scaled to 48 kHz, mixed in under the dry sound.
fn room(dry: &[f64]) -> Vec<f64> {
    const FEEDBACK: f64 = 0.72;
    const DAMP: f64 = 0.45;
    const INPUT: f64 = 0.015;
    const WET: f64 = 1.12;
    let scale = SR / 44_100.0;
    let mut wet = vec![0.0; dry.len()];
    for delay in [1116.0, 1188.0, 1277.0, 1356.0] {
        let mut buf = vec![0.0; (delay * scale) as usize];
        let (mut store, mut k) = (0.0, 0);
        for (i, x) in dry.iter().enumerate() {
            let out = buf[k];
            store = out * (1.0 - DAMP) + store * DAMP;
            buf[k] = x * INPUT + store * FEEDBACK;
            wet[i] += out;
            k = (k + 1) % buf.len();
        }
    }
    for delay in [556.0, 441.0] {
        let mut buf = vec![0.0; (delay * scale) as usize];
        let mut k = 0;
        for w in wet.iter_mut() {
            let b = buf[k];
            let input = *w;
            *w = -input + b;
            buf[k] = input + b * 0.5;
            k = (k + 1) % buf.len();
        }
    }
    dry.iter().zip(&wet).map(|(d, w)| d + WET * w).collect()
}

/// Fades the last 30 ms out (so the room never cuts off) and scales the
/// loudest sample to 1.
fn finish(mut x: Vec<f64>) -> Vec<f32> {
    let fade = len(0.03).min(x.len());
    let n = x.len();
    for (j, s) in x[n - fade..].iter_mut().enumerate() {
        let g = 1.0 - j as f64 / fade as f64;
        *s *= g * g;
    }
    let peak = x.iter().fold(0.0f64, |m, s| m.max(s.abs())).max(1e-9);
    x.into_iter().map(|s| (s / peak) as f32).collect()
}

const E5: f64 = 659.26;
const B5: f64 = 987.77;
const E6: f64 = 1318.51;
const EB4: f64 = 311.13;
const BB3: f64 = 233.08;

/// The cue for `event`, at 48 kHz mono with its peak at 1.0.
pub fn render(event: SoundEvent) -> Vec<f32> {
    let dry = match event {
        SoundEvent::Listening => place(
            &[
                (0.0, 0.75, tine(E5, 0.6, 1.0, 0.22, 0.10)),
                (0.07, 1.0, tine(B5, 0.6, 1.0, 0.22, 0.10)),
            ],
            0.75,
        ),
        SoundEvent::Sleeping => place(
            &[
                (0.0, 0.9, tine(B5, 0.6, 0.6, 0.22, 0.10)),
                (0.11, 0.85, tine(E5, 0.7, 0.5, 0.28, 0.10)),
            ],
            0.9,
        ),
        SoundEvent::Inserted => place(
            &[
                (0.0, 1.0, tine(E6, 0.45, 0.8, 0.16, 0.06)),
                (0.0, 0.32, tine(E5, 0.45, 0.3, 0.14, 0.0)),
            ],
            0.5,
        ),
        SoundEvent::Error => place(
            &[
                (0.0, 1.0, mallet(EB4, 0.3, 0.09, 0.0)),
                (0.12, 1.0, mallet(BB3, 0.5, 0.14, 0.3)),
            ],
            0.65,
        ),
    };
    finish(room(&dry))
}

pub fn play_event(volume: f32, event: SoundEvent) {
    let volume = volume.clamp(0.0, 1.0);
    if volume <= 0.0 {
        return;
    }
    std::thread::spawn(move || {
        let gain = PEAK * volume;
        let samples: Vec<f32> = render(event).into_iter().map(|s| s * gain).collect();
        let (_stream, stream_handle) = match OutputStream::try_default() {
            Ok(output) => output,
            Err(e) => {
                log::warn!("audio feedback: no output device: {e}");
                return;
            }
        };
        let sink = match Sink::try_new(&stream_handle) {
            Ok(sink) => sink,
            Err(e) => {
                log::warn!("audio feedback: failed to create sink: {e}");
                return;
            }
        };
        sink.append(SamplesBuffer::new(1, SAMPLE_RATE, samples));
        sink.sleep_until_end();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [SoundEvent; 4] = [
        SoundEvent::Listening,
        SoundEvent::Inserted,
        SoundEvent::Error,
        SoundEvent::Sleeping,
    ];

    #[test]
    fn cues_are_short_normalized_and_click_free() {
        for event in ALL {
            let x = render(event);
            let seconds = x.len() as f64 / SR;
            assert!(
                (0.3..=1.0).contains(&seconds),
                "{event:?} lasts {seconds} s"
            );
            let peak = x.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((peak - 1.0).abs() < 1e-4, "{event:?} peak {peak}");
            assert!(
                x.iter().all(|s| s.is_finite()),
                "{event:?} has a non-finite sample"
            );
            // Starts from silence and ends in silence: no click either side.
            assert!(x[0].abs() < 1e-3, "{event:?} starts at {}", x[0]);
            assert!(
                x[x.len() - 1].abs() < 1e-3,
                "{event:?} ends at {}",
                x[x.len() - 1]
            );
            // The first half millisecond is still rising, not a hard edge.
            let onset = x[..24].iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(onset < 0.2, "{event:?} jumps to {onset} in 0.5 ms");
        }
    }

    #[test]
    fn notes_end_in_silence() {
        for note in [
            tine(E5, 0.6, 1.0, 0.22, 0.1),
            mallet(EB4, 0.3, 0.09, 0.0),
            mallet(BB3, 0.5, 0.14, 0.3),
        ] {
            assert!(
                note[note.len() - 1].abs() < 1e-6,
                "note ends at {}",
                note[note.len() - 1]
            );
        }
    }

    /// Writes each cue to `$OPENDICTATE_SOUND_DIR/<event>.wav` (32-bit float)
    /// for listening or measuring. Skipped unless the variable is set.
    #[test]
    fn export_cues_when_asked() {
        let Ok(dir) = std::env::var("OPENDICTATE_SOUND_DIR") else {
            return;
        };
        std::fs::create_dir_all(&dir).unwrap();
        for event in ALL {
            let x = render(event);
            let data = (x.len() * 4) as u32;
            let mut wav = Vec::with_capacity(44 + data as usize);
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + data).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            wav.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
            wav.extend_from_slice(&(SAMPLE_RATE * 4).to_le_bytes());
            wav.extend_from_slice(&4u16.to_le_bytes());
            wav.extend_from_slice(&32u16.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&data.to_le_bytes());
            for s in &x {
                wav.extend_from_slice(&(s * PEAK).to_le_bytes());
            }
            let name = format!("{event:?}").to_lowercase();
            std::fs::write(format!("{dir}/{name}.wav"), wav).unwrap();
        }
    }
}
