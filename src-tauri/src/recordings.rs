//! The audio of dictations, kept next to the database when the user asks for
//! it, so a dictation can be played back or transcribed again.
//!
//! Each recording is `<history id>.wav`: 16 kHz, mono, 16-bit PCM.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SAMPLE_RATE: u32 = 16_000;

pub fn path(dir: &Path, id: i64) -> PathBuf {
    dir.join(format!("{id}.wav"))
}

pub fn exists(dir: &Path, id: i64) -> bool {
    path(dir, id).is_file()
}

#[cfg(test)]
pub fn save(dir: &Path, id: i64, samples: &[f32]) -> std::io::Result<()> {
    save_with(
        dir,
        id,
        |file| write_samples(file, samples),
        |from, to| std::fs::rename(from, to),
    )
}

pub(crate) fn save_with(
    dir: &Path,
    id: i64,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let target = path(dir, id);
    // Written under another name first, so a crash never leaves half a file
    // under the real one.
    let partial = target.with_extension("wav.part");
    let result = (|| {
        write(&mut File::create(&partial)?)?;
        publish(&partial, &target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(partial);
    }
    result
}

pub(crate) fn write_samples(file: &mut File, samples: &[f32]) -> std::io::Result<()> {
    file.write_all(&encode_wav(samples))
}

/// Long recordings are written a chunk at a time to keep audio memory bounded.
pub struct LongAudio {
    file: File,
    data_len: u32,
}

impl LongAudio {
    pub fn new() -> io::Result<Self> {
        let mut file = tempfile::tempfile()?;
        file.write_all(&wav_header(0))?;
        Ok(Self { file, data_len: 0 })
    }

    pub fn append(&mut self, samples: &[f32]) -> io::Result<()> {
        let bytes = pcm_bytes(samples);
        let data_len = u32::try_from(u64::from(self.data_len) + bytes.len() as u64)
            .ok()
            .filter(|len| *len <= u32::MAX - 36)
            .ok_or_else(|| io::Error::other("recording exceeds the WAV size limit"))?;
        self.file.write_all(&bytes)?;
        self.data_len = data_len;
        Ok(())
    }

    #[cfg(test)]
    pub fn save(mut self, dir: &Path, id: i64) -> std::io::Result<()> {
        save_with(
            dir,
            id,
            |file| self.write_to(file),
            |from, to| std::fs::rename(from, to),
        )
    }

    pub(crate) fn write_to(&mut self, file: &mut File) -> std::io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&wav_header(self.data_len))?;
        self.file.seek(SeekFrom::Start(0))?;
        io::copy(&mut self.file, file)?;
        Ok(())
    }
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

fn remove_if_present(file: &Path) -> io::Result<()> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn remove(dir: &Path, id: i64) -> io::Result<()> {
    remove_if_present(&path(dir, id))
}

/// Only the names created by `save_with` belong to history.
pub fn remove_all(dir: &Path) -> io::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    for entry in entries {
        let file = entry?.path();
        let Some(name) = file.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem = name
            .strip_suffix(".wav")
            .or_else(|| name.strip_suffix(".wav.part"));
        if stem.is_some_and(|s| {
            s.parse::<i64>()
                .is_ok_and(|id| id > 0 && id.to_string() == s)
        }) {
            remove_if_present(&file)?;
        }
    }
    Ok(())
}

fn encode_wav(samples: &[f32]) -> Vec<u8> {
    let bytes = pcm_bytes(samples);
    let mut out = wav_header(bytes.len() as u32);
    out.extend(bytes);
    out
}

fn wav_header(data_len: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(44);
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
    out
}

fn pcm_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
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
    fn long_recording_wav_contains_every_chunk_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut audio = LongAudio::new().unwrap();
        audio.append(&[-0.5, 0.0]).unwrap();
        audio.append(&[0.5, 1.0]).unwrap();
        audio.save(dir.path(), 1).unwrap();
        assert_eq!(
            read_bytes(dir.path(), 1).unwrap(),
            encode_wav(&[-0.5, 0.0, 0.5, 1.0])
        );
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
    fn clearing_recordings_preserves_unrelated_audio_and_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["sample.wav", "other.part", "1.wav", "2.wav.part"] {
            std::fs::write(dir.path().join(name), "test").unwrap();
        }
        remove_all(dir.path()).unwrap();
        for name in ["sample.wav", "other.part"] {
            assert!(dir.path().join(name).exists(), "{name}");
        }
        for name in ["1.wav", "2.wav.part"] {
            assert!(!dir.path().join(name).exists(), "{name}");
        }
    }

    #[test]
    fn recording_cleanup_reports_io_failures_but_tolerates_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        remove_all(&dir.path().join("missing")).unwrap();
        std::fs::create_dir(path(dir.path(), 1)).unwrap();
        assert!(remove(dir.path(), 1).is_err());
        assert!(remove_all(dir.path()).is_err());
    }

    #[test]
    fn files_are_saved_loaded_and_removed() {
        let dir = std::env::temp_dir().join(format!("opendictate-rec-{}", std::process::id()));
        save(&dir, 7, &[0.25; 320]).unwrap();
        assert!(exists(&dir, 7));
        assert_eq!(load(&dir, 7).unwrap().len(), 320);
        remove(&dir, 7).unwrap();
        assert!(!exists(&dir, 7));
        remove(&dir, 7).unwrap(); // already gone: no error
        save(&dir, 8, &[0.0; 10]).unwrap();
        std::fs::write(dir.join("keep.txt"), "x").unwrap();
        remove_all(&dir).unwrap();
        assert!(!exists(&dir, 8));
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
