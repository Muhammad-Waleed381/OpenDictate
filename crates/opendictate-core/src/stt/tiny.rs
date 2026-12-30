use crate::error::{CoreError, Result};
use std::{
    path::Path,
    sync::{mpsc, Arc, Mutex},
};
use tinyasr::{Event, Models, Session, Transcription, Word, DEFAULT_CONTEXT_SCORE};

pub(super) struct Tiny {
    models: Models,
    lid: tinyasr::lid::Model,
    language: Option<String>,
}

impl Tiny {
    pub fn load(dir: &Path, language: Option<String>) -> Result<Self> {
        let error = |e: &'static str| CoreError::Transcription(format!("TinyASR: {e}"));
        let vad = dir.join("silero_vad.onnx");
        let mut models = Models::load_file(dir.join("model.tzf"), &vad).map_err(error)?;
        let mut lid = tinyasr::lid::Model::from_file(dir.join("tinylid.bin")).map_err(error)?;
        lid.set_vad(&std::fs::read(vad)?).map_err(error)?;
        let threads = super::cpu::optimal_stt_threads().clamp(1, 4) as usize;
        models.set_threads(threads);
        lid.set_threads(threads);
        if models.langs().is_empty() {
            return Err(error("empty language list"));
        }
        Ok(Self {
            models,
            lid,
            language,
        })
    }

    fn language(&self, forced: Option<&str>, audio: &[f32]) -> Option<String> {
        let codes = self.models.langs();
        if let Some(code) = forced.filter(|f| {
            codes
                .iter()
                .any(|c| c == f || c.split(['-', '_']).next() == Some(*f))
        }) {
            return Some(code.to_owned());
        }
        if codes.len() == 1 {
            return Some(codes[0].to_owned());
        }
        self.lid.detect(audio, &codes).map(|(code, _)| code)
    }

    pub fn transcribe(&self, audio: &[f32], words: Option<&str>) -> Result<String> {
        let lang = self
            .language(self.language.as_deref(), audio)
            .unwrap_or_else(|| self.models.langs()[0].into());
        let mut t = Transcription::new(&self.models, &lang, 4).map_err(CoreError::Transcription)?;
        if let Some(words) = words {
            t.set_context_phrases(&words.lines().collect::<Vec<_>>(), DEFAULT_CONTEXT_SCORE);
        }
        t.push(audio);
        t.finish();
        let mut text = String::new();
        for word in t.flatten() {
            append(&mut text, &word);
        }
        Ok(text)
    }
}

fn append(text: &mut String, word: &Word) {
    if !word.join && !text.is_empty() {
        text.push(' ');
    }
    text.push_str(&word.text);
}

#[derive(Default)]
struct Hypothesis {
    committed: String,
    partial: String,
}

impl Hypothesis {
    fn update(&mut self, events: Vec<Event>) {
        for event in events {
            if matches!(event, Event::Replace(_)) {
                self.committed.clear();
            }
            match event {
                Event::Replace(words) | Event::Commit(words) => {
                    self.partial.clear();
                    for word in words {
                        append(&mut self.committed, &word);
                    }
                }
                Event::Partial { open, tail } => {
                    self.partial.clone_from(&self.committed);
                    for word in open.into_iter().chain(tail) {
                        append(&mut self.partial, &word);
                    }
                }
                Event::Eou { .. } => {}
            }
        }
    }
}

// Session borrows its models. A worker owns the Arc and keeps that borrow local.
// A synchronous reply applies backpressure and makes stop wait for the last feed.
#[derive(Default)]
struct Snapshot {
    text: String,
    endpoint: bool,
}

type Feed = (Option<Vec<f32>>, mpsc::SyncSender<Snapshot>);
pub(super) struct Live {
    tx: mpsc::SyncSender<Feed>,
    snapshot: Mutex<Option<Snapshot>>,
}

impl Live {
    pub fn new(engine: Arc<Tiny>, lang: Option<String>, words: Option<String>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Feed>(0);
        std::thread::spawn(move || {
            let mut session = None;
            let mut pending = Vec::new();
            let mut next_detection = 32_000;
            let mut hypothesis = Hypothesis::default();
            while let Ok((samples, reply)) = rx.recv() {
                let finish = samples.is_none();
                let mut audio = samples.unwrap_or_default();
                if session.is_none() {
                    pending.append(&mut audio);
                    if !finish
                        && lang.is_none()
                        && engine.models.langs().len() > 1
                        && pending.len() < next_detection
                    {
                        let _ = reply.send(Snapshot::default());
                        continue;
                    }
                    let detected = engine.language(lang.as_deref(), &pending);
                    if detected.is_none() && !finish {
                        // Keep a little preroll after silence without choosing the first
                        // language just because the user waited before speaking.
                        let discard = pending.len().saturating_sub(16_000);
                        pending.drain(..discard);
                        next_detection = pending.len() + 16_000;
                        let _ = reply.send(Snapshot::default());
                        continue;
                    }
                    let language = detected.unwrap_or_else(|| engine.models.langs()[0].into());
                    let Ok(mut s) = Session::new(&engine.models, &language, Default::default())
                    else {
                        log::error!("TinyASR rejected language {language}");
                        break;
                    };
                    if let Some(words) = &words {
                        s.set_context_phrases(
                            &words.lines().collect::<Vec<_>>(),
                            DEFAULT_CONTEXT_SCORE,
                        );
                    }
                    session = Some(s);
                    audio = std::mem::take(&mut pending);
                }
                let s = session.as_mut().unwrap();
                hypothesis.update(s.push(&audio));
                if finish {
                    hypothesis.update(s.finish());
                }
                // A Commit can freeze only a prefix while speech is ongoing.
                // Wait for a real pause before resetting and re-running TinyLID.
                let endpoint = !finish && s.at_endpoint() && !hypothesis.committed.is_empty();
                let text = if finish || endpoint || hypothesis.partial.is_empty() {
                    &hypothesis.committed
                } else {
                    &hypothesis.partial
                };
                if reply
                    .send(Snapshot {
                        text: text.clone(),
                        endpoint,
                    })
                    .is_err()
                    || finish
                {
                    break;
                }
            }
        });
        Self {
            tx,
            snapshot: Mutex::new(Some(Snapshot::default())),
        }
    }

    pub fn feed(&self, audio: Option<Vec<f32>>) {
        let (tx, rx) = mpsc::sync_channel(0);
        let mut snapshot = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        // Never reuse the last partial as a final result if inference failed.
        *snapshot = self.tx.send((audio, tx)).ok().and_then(|_| rx.recv().ok());
    }

    pub fn result(&self) -> Result<String> {
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|s| s.text.clone())
            .ok_or_else(|| {
                CoreError::Transcription("TinyASR live decoder stopped unexpectedly".into())
            })
    }

    pub fn is_endpoint(&self) -> bool {
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|s| s.endpoint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs OPENDICTATE_TEST_MODEL_DIR, OPENDICTATE_TEST_WAV and OPENDICTATE_TEST_LANG"]
    fn detects_speech_and_flushes_live_audio() {
        use crate::stt::streaming::StreamingRecognizer;
        let dir = std::env::var("OPENDICTATE_TEST_MODEL_DIR").unwrap();
        let path = std::env::var("OPENDICTATE_TEST_WAV").unwrap();
        let expected = std::env::var("OPENDICTATE_TEST_LANG").unwrap();
        let wav = sherpa_onnx::Wave::read(&path).unwrap();
        assert_eq!(wav.sample_rate(), 16_000);
        let pcm = wav.samples();
        let dir = Path::new(&dir);
        let engine = Tiny::load(dir, None).unwrap();
        assert_eq!(
            engine.language(None, pcm).as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(
            engine.language(Some(&expected), &[]).as_deref(),
            Some(expected.as_str())
        );
        let words = Some("Sarah\nOpenDictate");
        assert!(!engine.transcribe(pcm, words).unwrap().is_empty());
        drop(engine);

        let live = StreamingRecognizer::new_for(dir, Some("tinyasr")).unwrap();
        let mut session = live.create_session_with_language(words, Some("auto"));
        let mut partial = false;
        for chunk in pcm.chunks(1600) {
            live.accept(&session, chunk);
            partial |= !live.result(&session).is_empty();
        }
        assert!(partial);
        live.accept(&session, &[0.; 16_000 * 4]);
        assert!(
            live.is_endpoint(&session),
            "a completed phrase must be delivered before stop"
        );
        live.finish(&session);
        let text = live.result(&session);
        assert!(!text.is_empty());
        live.finish(&session);
        assert_eq!(live.result(&session), text);
        live.reset(&mut session);
        assert!(live.result(&session).is_empty());
        live.accept(&session, &[0.; 1600]);
        live.finish(&session);
        assert!(live.result(&session).is_empty());
    }

    fn word(text: &str, join: bool) -> Word {
        Word {
            text: text.into(),
            start: 0.,
            end: 1.,
            join,
        }
    }

    #[test]
    fn worker_disconnect_invalidates_the_last_partial() {
        let (tx, rx) = mpsc::sync_channel(0);
        let live = Live {
            tx,
            snapshot: Mutex::new(Some(Snapshot {
                text: "unfinished".into(),
                endpoint: false,
            })),
        };
        drop(rx);
        live.feed(None);
        assert!(live.result().is_err());
        assert!(!live.is_endpoint());
    }

    #[test]
    fn partials_do_not_duplicate_commits_or_insert_spaces_before_punctuation() {
        let mut h = Hypothesis::default();
        h.update(vec![
            Event::Commit(vec![word("Hello", false)]),
            Event::Partial {
                open: vec![word(",", true)],
                tail: vec![word("world", false)],
            },
        ]);
        assert_eq!(h.partial, "Hello, world");
        h.update(vec![Event::Commit(vec![word("there", false)])]);
        assert!(h.partial.is_empty());
        assert_eq!(h.committed, "Hello there");
        h.update(vec![Event::Replace(vec![word("Hi", false)])]);
        assert_eq!(h.committed, "Hi");
    }
}
