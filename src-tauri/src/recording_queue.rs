use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

const MEMORY_PARTS: usize = 2;

/// A FIFO of captured chunks. Once memory fills, new chunks go to an
/// anonymous file until the decoder catches up.
#[derive(Default)]
pub(crate) struct RecordingQueue {
    memory: VecDeque<Vec<f32>>,
    spill: Option<Spill>,
}

impl RecordingQueue {
    /// On failure, returns the unqueued audio so it can be finalized with
    /// the microphone's remaining tail.
    pub fn push(&mut self, audio: Vec<f32>) -> Result<(), (io::Error, Vec<f32>)> {
        if self.spill.is_none() && self.memory.len() < MEMORY_PARTS {
            self.memory.push_back(audio);
            return Ok(());
        }
        if let Err(error) = self.write_spill(&audio) {
            return Err((error, audio));
        }
        Ok(())
    }

    fn write_spill(&mut self, audio: &[f32]) -> io::Result<()> {
        if self.spill.is_none() {
            self.spill = Some(Spill {
                file: tempfile::tempfile()?,
                read: 0,
                written: 0,
            });
        }
        let spill = self.spill.as_mut().unwrap();
        let mut bytes = Vec::with_capacity(4 + std::mem::size_of_val(audio));
        bytes.extend_from_slice(&(audio.len() as u32).to_le_bytes());
        for sample in audio {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        spill.file.seek(SeekFrom::Start(spill.written))?;
        spill.file.write_all(&bytes)?;
        // A partial write is never published to the reader.
        spill.written += bytes.len() as u64;
        Ok(())
    }

    pub fn pop(&mut self) -> io::Result<Option<Vec<f32>>> {
        if let Some(audio) = self.memory.pop_front() {
            return Ok(Some(audio));
        }
        let Some(spill) = self.spill.as_mut() else {
            return Ok(None);
        };
        if spill.read == spill.written {
            self.spill = None;
            return Ok(None);
        }

        spill.file.seek(SeekFrom::Start(spill.read))?;
        let mut length = [0; 4];
        spill.file.read_exact(&mut length)?;
        let byte_len = u64::from(u32::from_le_bytes(length)) * 4;
        if byte_len > (spill.written - spill.read).saturating_sub(4) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid audio chunk size",
            ));
        }
        let mut bytes = vec![0; byte_len as usize];
        spill.file.read_exact(&mut bytes)?;
        spill.read += 4 + byte_len;
        if spill.read == spill.written {
            self.spill = None;
        }
        Ok(Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .collect(),
        ))
    }
}

struct Spill {
    file: File,
    read: u64,
    written: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spill_preserves_order_while_memory_slots_open_up() {
        let mut queue = RecordingQueue::default();
        for sample in [1.0, 2.0, 3.0] {
            queue.push(vec![sample]).unwrap();
        }
        assert!(queue.spill.is_some());
        assert_eq!(queue.pop().unwrap(), Some(vec![1.0]));
        queue.push(vec![4.0]).unwrap();
        assert_eq!(queue.memory.len(), 1);
        for sample in [2.0, 3.0, 4.0] {
            assert_eq!(queue.pop().unwrap(), Some(vec![sample]));
        }
        assert!(queue.spill.is_none());
        assert_eq!(queue.pop().unwrap(), None);
    }
}
