//! The audio of dictations, kept next to the database when the user asks for
//! it, so a dictation can be played back or transcribed again.
//!
//! Each recording is `<history id>.wav`: 16 kHz, mono, 16-bit PCM.

use std::path::{Path, PathBuf};

const SAMPLE_RATE: u32 = 16_000;

pub fn path(dir: &Path, id: i64) -> PathBuf {
    dir.join(format!("{id}.wav"))
}

pub fn exists(dir: &Path, id: i64) -> bool {
    path(dir, id).is_file()
}

pub fn save(dir: &Path, id: i64, samples: &[f32]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let target = path(dir, id);
    // Written under another name first, so a crash never leaves half a file
    // under the real one.
    let partial = target.with_extension("wav.part");
    std::fs::write(&partial, encode_wav(samples))?;
    std::fs::rename(partial, target)
}

pub fn load(dir: &Path, id: i64) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path(dir, id))
        .map_err(|e| format!("the recording of this dictation was not kept: {e}"))?;
    decode_wav(&bytes)
}

pub fn read_bytes(dir: &Path, id: i64) -> Result<Vec<u8>, String> {
    std::fs::read(path(dir, id))
        .map_err(|e| format!("the recording of this dictation was not kept: {e}"))
}

pub fn remove(dir: &Path, id: i64) {
    let file = path(dir, id);
    if let Err(error) = std::fs::remove_file(&file) {
        if error.kind() != std::io::ErrorKind::NotFound {
            log::warn!("could not delete {}: {error}", file.display());
        }
    }
}

/// Deletes every kept recording.
pub fn remove_all(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.path();
        let is_recording = file
            .extension()
            .is_some_and(|ext| ext == "wav" || ext == "part");
        if is_recording {
            if let Err(error) = std::fs::remove_file(&file) {
                log::warn!("could not delete {}: {error}", file.display());
            }
        }
    }
}

fn encode_wav(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Reads the format `encode_wav` writes: 16 kHz mono 16-bit PCM.
fn decode_wav(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let invalid = || "the kept recording is damaged".to_string();
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(invalid());
    }
    let mut format_ok = false;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len =
            u32::from_le_bytes(bytes[at + 4..at + 8].try_into().map_err(|_| invalid())?) as usize;
        let body = bytes.get(at + 8..at + 8 + len).ok_or_else(invalid)?;
        if id == b"fmt " {
            if body.len() < 16 {
                return Err(invalid());
            }
            let pcm = u16::from_le_bytes([body[0], body[1]]) == 1;
            let channels = u16::from_le_bytes([body[2], body[3]]);
            let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            format_ok = pcm && channels == 1 && rate == SAMPLE_RATE && bits == 16;
        } else if id == b"data" {
            if !format_ok {
                return Err("the kept recording is not 16 kHz mono audio".into());
            }
            return Ok(body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| i16::from_le_bytes(*pair) as f32 / i16::MAX as f32)
                .collect());
        }
        // Chunks are padded to an even length.
        at += 8 + len + (len & 1);
    }
    Err(invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_survives_a_round_trip() {
        let samples: Vec<f32> = (0..1600).map(|i| ((i as f32) / 40.0).sin() * 0.5).collect();
        let decoded = decode_wav(&encode_wav(&samples)).unwrap();
        assert_eq!(decoded.len(), samples.len());
        for (a, b) in samples.iter().zip(&decoded) {
            assert!((a - b).abs() < 1.0 / 16_000.0, "{a} vs {b}");
        }
    }

    #[test]
    fn loud_samples_are_clipped() {
        let decoded = decode_wav(&encode_wav(&[2.0, -2.0])).unwrap();
        assert_eq!(decoded, vec![1.0, -1.0]);
    }

    #[test]
    fn other_files_are_refused() {
        assert!(decode_wav(b"not a wav file").is_err());
        let mut stereo = encode_wav(&[0.0; 4]);
        stereo[22] = 2; // channels
        assert!(decode_wav(&stereo).is_err());
        let truncated = &encode_wav(&[0.1; 100])[..60];
        assert!(decode_wav(truncated).is_err());
    }

    #[test]
    fn files_are_saved_loaded_and_removed() {
        let dir = std::env::temp_dir().join(format!("opendictate-rec-{}", std::process::id()));
        save(&dir, 7, &[0.25; 320]).unwrap();
        assert!(exists(&dir, 7));
        assert_eq!(load(&dir, 7).unwrap().len(), 320);
        remove(&dir, 7);
        assert!(!exists(&dir, 7));
        remove(&dir, 7); // already gone: no error
        save(&dir, 8, &[0.0; 10]).unwrap();
        std::fs::write(dir.join("keep.txt"), "x").unwrap();
        remove_all(&dir);
        assert!(!exists(&dir, 8));
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
