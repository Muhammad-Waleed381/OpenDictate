use std::path::Path;

use crate::audio::capture::SAMPLE_RATE;

use sherpa_onnx::{
    OnlineModelConfig, OnlineNemoCtcModelConfig, OnlineRecognizer, OnlineRecognizerConfig,
    OnlineStream, OnlineTransducerModelConfig,
};

use super::provider::Provider;
use crate::error::{CoreError, Result};

/// Silence that flushes the decoder when input ends. 700 ms gave the same text as
/// a full second on every model and clip tried, and 500 ms lost word endings. On
/// Parakeet 560ms this cuts the wait after stopping by about 30%.
const FINISH_FLUSH_SAMPLES: usize = SAMPLE_RATE as usize * 7 / 10;

/// Streaming recognizer backed by TinyASR or sherpa-onnx `OnlineRecognizer`
/// (NeMo/parakeet unified transducer and FastConformer CTC models).
///
/// The sherpa-onnx crate declares `OnlineRecognizer`/`OnlineStream` as
/// `Send + Sync`; access to a session is serialized through a mutex in the
/// app.
pub struct StreamingRecognizer {
    recognizer: Option<OnlineRecognizer>,
    tiny: Option<std::sync::Arc<super::tiny::Tiny>>,
    hotword_tokenizer: Option<super::hotwords::HotwordTokenizer>,
    /// Provider the recognizer actually came up on (after fallback).
    pub provider: &'static str,
}

pub struct StreamingSession {
    stream: Option<OnlineStream>,
    tiny: Option<super::tiny::Live>,
    finished: std::sync::atomic::AtomicBool,
    hotwords: Option<String>,
    /// Language forced on a multilingual model (Nemotron 3.5); `None` detects.
    language: Option<String>,
    /// When the current utterance started (for duration reporting).
    pub started_at: std::time::Instant,
}

impl StreamingRecognizer {
    pub fn new(model_dir: &Path) -> Result<Self> {
        Self::new_for(model_dir, None)
    }

    /// [`new_for`] with an execution-provider request. A GPU provider that
    /// fails to create (missing libs, no drivers, unsupported model) falls
    /// back to CPU transparently; `provider` reports what actually ran.
    pub fn new_with_provider(
        model_dir: &Path,
        model_type: Option<&str>,
        requested: Provider,
    ) -> Result<Self> {
        if model_type == Some("tinyasr") {
            return Ok(Self {
                recognizer: None,
                tiny: Some(std::sync::Arc::new(super::tiny::Tiny::load(
                    model_dir, None,
                )?)),
                hotword_tokenizer: None,
                provider: "cpu",
            });
        }
        let requested = requested.for_onnx();
        match Self::build(model_dir, model_type, requested) {
            Ok(r) => Ok(r),
            Err(e) if requested.is_gpu() => {
                log::warn!(
                    "provider '{}' unavailable ({e}); falling back to cpu",
                    requested.as_str()
                );
                Self::build(model_dir, model_type, Provider::Cpu)
            }
            Err(e) => Err(e),
        }
    }

    /// Same as [`new`] but with an explicit sherpa `model_type`. Pass `None`
    /// to let sherpa auto-detect (required for non-NeMo engines like
    /// zipformer, where a wrong hint aborts feature setup).
    pub fn new_for(model_dir: &Path, model_type: Option<&str>) -> Result<Self> {
        Self::new_with_provider(model_dir, model_type, Provider::Cpu)
    }

    /// The small live-caption model. It needs little CPU and runs next to the
    /// model producing the transcript, so it stays on the caption thread budget.
    pub fn new_caption(model_dir: &Path) -> Result<Self> {
        Self::build_with_threads(
            model_dir,
            None,
            Provider::Cpu,
            super::cpu::optimal_caption_threads(),
        )
    }

    fn build(model_dir: &Path, model_type: Option<&str>, provider: Provider) -> Result<Self> {
        // Online transducers and CTC decoders decode many small chunks sequentially;
        // optimal_streaming_threads targets physical cores capped at 6 to avoid intra-op
        // thread synchronization overhead.
        Self::build_with_threads(
            model_dir,
            model_type,
            provider,
            super::cpu::optimal_streaming_threads(),
        )
    }

    fn build_with_threads(
        model_dir: &Path,
        model_type: Option<&str>,
        provider: Provider,
        n_threads: i32,
    ) -> Result<Self> {
        if !model_dir.exists() {
            return Err(CoreError::Transcription(format!(
                "streaming model directory not found at {}",
                model_dir.display()
            )));
        }

        let find = |needle: &str| -> Result<String> {
            let mut matches: Vec<_> = std::fs::read_dir(model_dir)
                .map_err(|e| {
                    CoreError::Transcription(format!("failed to read {}: {e}", model_dir.display()))
                })?
                .flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    n.ends_with(".onnx") && n.contains(needle)
                })
                .map(|e| e.path())
                .collect();
            matches.sort_by_key(|p| !p.to_string_lossy().to_lowercase().contains(".int8."));
            matches
                .first()
                .map(|p| p.to_string_lossy().into_owned())
                .ok_or_else(|| {
                    CoreError::Transcription(format!(
                        "streaming model missing a {needle} onnx file in {}",
                        model_dir.display()
                    ))
                })
        };

        let tokens = model_dir.join("tokens.txt");
        if !tokens.exists() {
            return Err(CoreError::Transcription(format!(
                "tokens.txt not found in {}",
                model_dir.display()
            )));
        }

        let is_nemo_ctc = std::fs::read_dir(model_dir)
            .ok()
            .map(|entries| {
                entries.flatten().any(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    n.starts_with("model") && n.ends_with(".onnx")
                })
            })
            .unwrap_or(false);

        let model_config = if is_nemo_ctc {
            let model_file = find("model")?;
            OnlineModelConfig {
                nemo_ctc: OnlineNemoCtcModelConfig {
                    model: Some(model_file),
                },
                tokens: Some(tokens.to_string_lossy().to_string()),
                num_threads: n_threads,
                provider: Some(provider.as_str().to_string()),
                model_type: model_type.map(|s| s.to_string()),
                ..Default::default()
            }
        } else {
            let encoder = find("encoder")?;
            let decoder = find("decoder")?;
            let joiner = find("joiner")?;
            OnlineModelConfig {
                transducer: OnlineTransducerModelConfig {
                    encoder: Some(encoder),
                    decoder: Some(decoder),
                    joiner: Some(joiner),
                },
                tokens: Some(tokens.to_string_lossy().to_string()),
                num_threads: n_threads,
                provider: Some(provider.as_str().to_string()),
                model_type: model_type.map(|s| s.to_string()),
                ..Default::default()
            }
        };

        let hotword_tokenizer =
            super::hotwords::online_supports_hotwords(model_dir, is_nemo_ctc, model_type)
                .then(|| super::hotwords::HotwordTokenizer::load(model_dir))
                .flatten();
        let mut config = OnlineRecognizerConfig {
            model_config,
            decoding_method: Some("greedy_search".to_string()),
            enable_endpoint: true,
            rule1_min_trailing_silence: 2.4,
            rule2_min_trailing_silence: 1.2,
            rule3_min_utterance_length: 20.0,
            hotwords_score: 1.5,
            ..Default::default()
        };

        if let Some(tokenizer) = &hotword_tokenizer {
            config.decoding_method = Some("modified_beam_search".into());
            config.model_config.modeling_unit = Some("bpe".into());
            config.model_config.bpe_vocab = Some(tokenizer.path.to_string_lossy().into_owned());
            config.hotwords_score = 3.0;
            config.max_active_paths = 4;
        }

        let recognizer = OnlineRecognizer::create(&config).ok_or_else(|| {
            CoreError::Transcription(format!(
                "failed to create streaming recognizer on provider '{}'; check model files",
                provider.as_str()
            ))
        })?;

        // If a GPU provider was requested, test forward execution with a micro-probe
        // to catch runtime driver/DLL/architecture incompatibilities and trigger clean CPU fallback.
        if provider.is_gpu() {
            let probe_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let stream = recognizer.create_stream();
                let silence = vec![0.0f32; 1600]; // 0.1s dummy buffer
                stream.accept_waveform(16000, &silence);
                while recognizer.is_ready(&stream) {
                    recognizer.decode(&stream);
                }
                let _ = recognizer.get_result(&stream);
            }));
            if probe_result.is_err() {
                return Err(CoreError::Transcription(format!(
                    "GPU provider '{}' failed runtime streaming probe; driver or hardware incompatible",
                    provider.as_str()
                )));
            }
        }

        log::info!(
            "streaming engine loaded from {} ({n_threads} threads, provider {})",
            model_dir.display(),
            provider.as_str()
        );

        Ok(Self {
            recognizer: Some(recognizer),
            tiny: None,
            hotword_tokenizer,
            provider: provider.as_str(),
        })
    }

    pub fn create_session(&self, hotwords: Option<&str>) -> StreamingSession {
        self.create_session_with_language(hotwords, None)
    }

    /// [`create_session`] that also forces the language of a multilingual
    /// streaming model (Nemotron 3.5 ASR reads it as the per-stream option
    /// `language`). Monolingual models ignore the option; an unknown tag
    /// falls back to detection inside sherpa with a log line.
    pub fn create_session_with_language(
        &self,
        hotwords: Option<&str>,
        language: Option<&str>,
    ) -> StreamingSession {
        let language = language
            .map(str::trim)
            .filter(|l| !l.is_empty() && *l != "auto" && !l.contains('\0'));
        let native_hotwords = self
            .hotword_tokenizer
            .as_ref()
            .and_then(|tokenizer| hotwords.and_then(|words| tokenizer.prepare(words)));
        let stream = self.recognizer.as_ref().map(|recognizer| {
            let stream = match native_hotwords.as_deref() {
                Some(words) => recognizer.create_stream_with_hotwords(words),
                None => recognizer.create_stream(),
            };
            if let Some(language) = language {
                stream.set_option("language", language);
            }
            stream
        });
        let tiny = self.tiny.as_ref().map(|engine| {
            super::tiny::Live::new(
                engine.clone(),
                language.map(str::to_owned),
                hotwords.map(str::to_owned),
            )
        });
        StreamingSession {
            stream,
            tiny,
            finished: std::sync::atomic::AtomicBool::new(false),
            hotwords: hotwords.map(str::to_string),
            language: language.map(str::to_string),
            started_at: std::time::Instant::now(),
        }
    }

    /// TinyASR decodes during the feed. For sherpa, feed without decoding:
    /// engines differ in how many feature frames a decode consumes
    /// (zipformer wants 39, NeMo accepts fewer), so decoding here would
    /// underflow the buffer on small feeds. Callers gate decoding through
    /// [`Self::is_ready`] / [`Self::drain`]. The capture-buffer watermark is
    /// owned by the caller.
    pub fn accept(&self, session: &StreamingSession, samples: &[f32]) {
        if !samples.is_empty() && !session.finished.load(std::sync::atomic::Ordering::SeqCst) {
            if let Some(tiny) = &session.tiny {
                tiny.feed(Some(samples.to_vec()));
            } else if let Some(stream) = &session.stream {
                stream.accept_waveform(16000, samples);
            }
        }
    }

    pub fn decode(&self, session: &StreamingSession) {
        if let (Some(r), Some(s)) = (&self.recognizer, &session.stream) {
            r.decode(s);
        }
    }

    pub fn is_ready(&self, session: &StreamingSession) -> bool {
        self.recognizer
            .as_ref()
            .zip(session.stream.as_ref())
            .is_some_and(|(r, s)| r.is_ready(s))
    }

    pub fn is_endpoint(&self, session: &StreamingSession) -> bool {
        if let Some(tiny) = &session.tiny {
            return tiny.is_endpoint();
        }
        self.recognizer
            .as_ref()
            .zip(session.stream.as_ref())
            .is_some_and(|(r, s)| r.is_endpoint(s))
    }

    pub fn result(&self, session: &StreamingSession) -> String {
        self.checked_result(session).unwrap_or_default()
    }

    pub fn checked_result(&self, session: &StreamingSession) -> Result<String> {
        if let Some(tiny) = &session.tiny {
            return tiny.result();
        }
        Ok(self
            .recognizer
            .as_ref()
            .zip(session.stream.as_ref())
            .and_then(|(r, s)| r.get_result(s))
            .map(|r| r.text.trim().to_string())
            .unwrap_or_default())
    }

    /// Decodes every buffered frame so `result` reflects all accepted audio.
    /// Call before reading the final hypothesis (the online decoder lags
    /// behind acceptance by design).
    pub fn drain(&self, session: &StreamingSession) {
        while self.is_ready(session) {
            self.decode(session);
        }
    }

    /// Flushes the final acoustic context and marks input complete. Safe to
    /// call twice; `reset` creates a new stream after a completed utterance.
    pub fn finish(&self, session: &StreamingSession) {
        if session
            .finished
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        if let Some(tiny) = &session.tiny {
            tiny.feed(None);
            return;
        }
        let Some(stream) = &session.stream else {
            return;
        };
        stream.accept_waveform(SAMPLE_RATE as i32, &vec![0.0; FINISH_FLUSH_SAMPLES]);
        stream.input_finished();
        self.drain(session);
    }

    /// Measures this machine's decode speed against a fixed synthetic
    /// workload: feeds `BENCH_SECONDS` of speech-like noise through the model
    /// and returns the real-time factor (wall time / audio time). RTF < 1
    /// means the model can keep up with live audio on this CPU.
    pub fn benchmark_rtf(model_dir: &Path) -> Result<f32> {
        Self::benchmark_rtf_for(model_dir, Some("nemo_transducer"))
    }

    /// [`benchmark_rtf`] with an explicit sherpa `model_type` (see
    /// [`new_for`]).
    pub fn benchmark_rtf_for(model_dir: &Path, model_type: Option<&str>) -> Result<f32> {
        Self::benchmark_rtf_while(model_dir, model_type, || true)
            .map(|rtf| rtf.expect("an unconditional benchmark runs to completion"))
    }

    /// Cache key independent of the desktop app version.
    pub fn benchmark_key(model_dir: &Path) -> Result<String> {
        let model = super::models::model_file_fingerprint(model_dir)?;
        Ok(format!(
            "rtf-v1:{model:016x}:{}:{}:{}:{}",
            sherpa_onnx::version(),
            sherpa_onnx::onnxruntime_version(),
            super::cpu::optimal_streaming_threads(),
            super::cpu::benchmark_cpu_key(),
        ))
    }

    /// Returns early if foreground inference needs the CPU.
    pub fn benchmark_rtf_while(
        model_dir: &Path,
        model_type: Option<&str>,
        keep_running: impl Fn() -> bool,
    ) -> Result<Option<f32>> {
        const BENCH_SECONDS: f32 = 3.0;
        const SAMPLES_PER_CHUNK: usize = 1600; // 100 ms
        if !keep_running() {
            return Ok(None);
        }
        let recognizer = Self::new_for(model_dir, model_type)?;
        let session = recognizer.create_session(None);

        // Deterministic pseudo-noise with speech-like energy; encoder cost is
        // amplitude-independent, so exact shape does not matter.
        let mut seed = 0x2545_F491_u32;
        let mut chunk = Vec::with_capacity(SAMPLES_PER_CHUNK);
        let mut make_chunk = |chunk: &mut Vec<f32>| {
            chunk.clear();
            for _ in 0..SAMPLES_PER_CHUNK {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                chunk.push(((seed >> 16) as f32 / u16::MAX as f32 - 0.5) * 0.3);
            }
        };

        let chunks = (BENCH_SECONDS * SAMPLE_RATE as f32) as usize / SAMPLES_PER_CHUNK;
        let started = std::time::Instant::now();
        for _ in 0..chunks {
            if !keep_running() {
                return Ok(None);
            }
            make_chunk(&mut chunk);
            recognizer.accept(&session, &chunk);
            recognizer.drain(&session);
        }
        let rtf = started.elapsed().as_secs_f32() / BENCH_SECONDS;
        log::info!("streaming benchmark: {model_dir:?} rtf={rtf:.2}");
        Ok(keep_running().then_some(rtf))
    }

    /// Starts a fresh utterance: resets the internal stream state and the
    /// utterance clock. The capture watermark is owned by the caller and is
    /// NOT reset here.
    pub fn reset(&self, session: &mut StreamingSession) {
        if session.tiny.is_some() || session.finished.load(std::sync::atomic::Ordering::SeqCst) {
            *session = self.create_session_with_language(
                session.hotwords.as_deref(),
                session.language.as_deref(),
            );
        } else {
            if let (Some(r), Some(s)) = (&self.recognizer, &session.stream) {
                r.reset(s);
            }
            session.started_at = std::time::Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires installed streaming model assets"]
    fn installed_streaming_hotwords_and_finish_are_native_safe() {
        use crate::stt::models;
        for id in [
            models::CAPTION_MODEL_ID,
            models::PARAKEET_STREAMING_MODEL_ID,
            models::FASTCONFORMER_STREAMING_80MS_MODEL_ID,
        ] {
            if !models::is_model_installed(id) {
                continue;
            }
            let dir = models::model_dir_for(id);
            let hint = (id != models::CAPTION_MODEL_ID).then_some("nemo_transducer");
            let recognizer = StreamingRecognizer::new_for(&dir, hint).unwrap();
            assert_eq!(
                recognizer.hotword_tokenizer.is_some(),
                id == models::CAPTION_MODEL_ID
            );
            let mut session = recognizer.create_session(Some("open dictate"));
            recognizer.accept(&session, &vec![0.0; 1600]);
            recognizer.finish(&session);
            let final_text = recognizer.result(&session);
            recognizer.finish(&session);
            assert_eq!(recognizer.result(&session), final_text);
            recognizer.reset(&mut session);
            recognizer.accept(&session, &vec![0.0; 1600]);
            recognizer.finish(&session);
        }
    }

    /// Runs the streaming recognizer over a wav file with chunked input,
    /// simulating a live capture loop. Requires an installed streaming model
    /// and a test wav; skipped in CI (`cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn streaming_recognizes_chunked_wav() {
        let home = std::env::var("HOME").expect("HOME set");
        let model_dir = std::env::var("OPENDICTATE_TEST_MODEL_DIR").unwrap_or_else(|_| {
            std::path::Path::new(&home)
                .join(
                    ".local/share/opendictate/models/parakeet-unified-en-0.6b-int8-streaming-560ms",
                )
                .to_string_lossy()
                .into_owned()
        });
        let wav_path = std::path::Path::new(&home).join(".cache/opendictate-stream-test.wav");
        if !wav_path.exists() {
            eprintln!("skipping: test wav not found at {}", wav_path.display());
            return;
        }

        let recognizer = StreamingRecognizer::new(std::path::Path::new(&model_dir)).unwrap();
        let mut session = recognizer.create_session(None);

        let wave = sherpa_onnx::Wave::read(&wav_path.to_string_lossy()).expect("wave readable");
        assert_eq!(wave.sample_rate(), 16000);

        let chunk = 3200usize; // 200 ms
        let mut partials = Vec::new();
        let mut finalized = 0;
        for slice in wave.samples().chunks(chunk) {
            recognizer.accept(&session, slice);
            if recognizer.is_ready(&session) {
                // accept() only feeds; decoding is explicit and gated.
                recognizer.drain(&session);
                let text = recognizer.result(&session);
                if !text.is_empty() {
                    partials.push(text.clone());
                }
            }
            if recognizer.is_endpoint(&session) {
                let text = recognizer.result(&session);
                if !text.is_empty() {
                    finalized += 1;
                }
                recognizer.reset(&mut session);
            }
        }

        assert!(!partials.is_empty(), "expected partial hypotheses");
        recognizer.drain(&session);
        let final_text = recognizer.result(&session);
        assert!(!final_text.is_empty(), "expected a final hypothesis");
        eprintln!("partials={partials:?}");
        eprintln!("finalized utterances={finalized} final={final_text:?}");
    }

    /// Requests the CUDA provider on whatever machine runs this test. On a
    /// GPU-less box (the common case) creation must fail and land on CPU,
    /// which is exactly the behavior every non-NVIDIA user depends on when
    /// running a GPU-linked build. Requires the caption model installed and
    /// skips silently otherwise; pair with `--features gpu-shared`.
    #[test]
    fn cuda_request_falls_back_to_cpu_without_gpu() {
        use super::super::provider::{resolve, Provider};
        let dir = crate::stt::models::caption_model_dir();
        if !crate::stt::models::is_caption_model_ready() {
            eprintln!("skipping: caption model not installed");
            return;
        }
        // resolve() applies the hardware gate; on NVIDIA boxes the request
        // legitimately survives and this test has nothing to prove.
        let prov = resolve("cuda");
        if prov == Provider::Cuda {
            eprintln!("NVIDIA hardware present; skipping fallback assertion");
            return;
        }
        let rec = StreamingRecognizer::new_with_provider(&dir, None, prov)
            .expect("construction must succeed");
        assert_eq!(rec.provider, "cpu");
    }
}
