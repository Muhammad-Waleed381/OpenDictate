use std::path::{Path, PathBuf};

use sherpa_onnx::{
    OfflineCanaryModelConfig, OfflineCohereTranscribeModelConfig, OfflineModelConfig,
    OfflineMoonshineModelConfig, OfflineNemoEncDecCtcModelConfig,
    OfflineOmnilingualAsrCtcModelConfig, OfflineQwen3ASRModelConfig, OfflineRecognizer,
    OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OfflineTransducerModelConfig,
    OfflineWhisperModelConfig,
};

use super::provider::Provider;
use crate::error::{CoreError, Result};

const MIN_AUDIO_SAMPLES: usize = 3_200;
/// Whisper models require audio chunks strictly under 30 seconds.
const WHISPER_CHUNK_SAMPLES: usize = 16_000 * 29;
/// Whisper's encoder cost grows with the frames it is given, and sherpa's default
/// padding adds far more than needed. 200 frames (2 s) cut Whisper Turbo decode time by about 30%.
const WHISPER_TAIL_PADDING_FRAMES: i32 = 200;
/// Short padding alone makes Whisper repeat itself on brief clips ("Hello Hello
/// Hello"), so every clip reaches the encoder at least this long. Measured on
/// base and turbo with clips down to 0.9 s: 6 s still repeats on turbo, 8 s does not.
const WHISPER_MIN_SAMPLES: usize = 16_000 * 8;
/// Languages the Cohere model accepts. Sherpa rejects anything else, including
/// the "auto" that the Language setting defaults to.
const COHERE_LANGUAGES: &[&str] = &[
    "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
];

fn cohere_language(language: Option<&str>) -> String {
    match language {
        Some(code) if COHERE_LANGUAGES.contains(&code) => code.to_string(),
        Some(code) => {
            log::warn!("Cohere does not support language '{code}'; using English");
            "en".to_string()
        }
        None => "en".to_string(),
    }
}

/// Languages Canary-180M-Flash transcribes. It cannot detect the language,
/// so "auto" and anything else falls back to English.
pub const CANARY_LANGUAGES: &[&str] = &["en", "de", "es", "fr"];

fn canary_language(language: Option<&str>) -> String {
    match language {
        Some(code) if CANARY_LANGUAGES.contains(&code) => code.to_string(),
        Some(code) => {
            log::warn!("Canary does not support language '{code}'; using English");
            "en".to_string()
        }
        None => "en".to_string(),
    }
}

/// Languages SenseVoice accepts as a hint. Anything else lets it detect.
pub const SENSE_VOICE_LANGUAGES: &[&str] = &["zh", "en", "ja", "ko", "yue"];

fn sense_voice_language(language: Option<&str>) -> String {
    match language {
        Some(code) if SENSE_VOICE_LANGUAGES.contains(&code) => code.to_string(),
        _ => "auto".to_string(),
    }
}

/// Qwen3-ASR prompts take the English name of the language ("language
/// German"). Codes are the app's language setting; unknown codes detect.
pub const QWEN3_LANGUAGES: &[(&str, &str)] = &[
    ("zh", "Chinese"),
    ("en", "English"),
    ("yue", "Cantonese"),
    ("ar", "Arabic"),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ko", "Korean"),
    ("ru", "Russian"),
    ("th", "Thai"),
    ("vi", "Vietnamese"),
    ("ja", "Japanese"),
    ("tr", "Turkish"),
    ("hi", "Hindi"),
    ("ms", "Malay"),
    ("nl", "Dutch"),
    ("sv", "Swedish"),
    ("da", "Danish"),
    ("fi", "Finnish"),
    ("pl", "Polish"),
    ("cs", "Czech"),
    ("fil", "Filipino"),
    ("fa", "Persian"),
    ("el", "Greek"),
    ("hu", "Hungarian"),
    ("mk", "Macedonian"),
    ("ro", "Romanian"),
];

fn qwen3_language(language: Option<&str>) -> Option<&'static str> {
    let code = language?;
    let name = QWEN3_LANGUAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name);
    if name.is_none() {
        log::warn!("Qwen3-ASR does not support language '{code}'; detecting it");
    }
    name
}

/// Qwen3-ASR reads hotwords as one comma-separated list in its prompt.
fn qwen3_hotwords(phrases: &str) -> Option<String> {
    let list: Vec<String> = phrases
        .lines()
        .map(|p| p.replace(',', " ").split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty() && !p.chars().any(char::is_control))
        .take(64)
        .collect();
    (!list.is_empty()).then(|| list.join(","))
}

/// Per non-blank token score bonus for NeMo TDT beam search. Without it the
/// beam prefers paths that skip a sentence after a pause; upstream measured
/// 2.91% WER with 0.5 against 35.6% without (k2-fsa/sherpa-onnx#4084).
const TDT_LENGTH_REWARD: &str = "0.5";

/// Whether the NeMo transducer in `model_dir` is a TDT model. TDT models
/// must decode with beam search and the length reward: greedy search drops
/// whole sentences after a pause (Parakeet TDT 0.6B v3 lost 11 of 29 words
/// of a 13 s clip). The RNN-T "unified" model has no such loss, and beam
/// search makes it several times slower, to the point of never finishing a
/// 35 s clip.
fn is_tdt(model_dir: &Path) -> bool {
    model_dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.contains("tdt"))
}

/// Silence added so a Whisper clip reaches [`WHISPER_MIN_SAMPLES`].
fn whisper_silence_padding(samples: usize) -> usize {
    WHISPER_MIN_SAMPLES.saturating_sub(samples)
}

/// Cuts long audio at quiet moments, so a word is not split across two decodes.
fn split_at_quiet_points(mut audio: &[f32], limit: usize) -> Vec<&[f32]> {
    let mut chunks = Vec::new();
    while audio.len() > limit {
        let (chunk, rest) = audio.split_at(crate::audio::vad::quietest_split(audio, limit));
        chunks.push(chunk);
        audio = rest;
    }
    chunks.push(audio);
    chunks
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    Whisper,
    NemoCtc,
    NemoTransducer,
    OmnilingualCtc,
    CohereTranscribe,
    Canary,
    Qwen3Asr,
    Moonshine,
    SenseVoice,
    /// A GGUF model run by transcribe.cpp (see [`super::ggml`]).
    Ggml,
}

impl ModelKind {
    /// Longest clip handed to the model in one decode. Encoder-decoder models
    /// have a fixed context (Whisper 30 s) or degrade on long input, so longer
    /// audio is cut at quiet points. NeMo CTC/transducers take any length.
    fn chunk_samples(self) -> Option<usize> {
        match self {
            ModelKind::Whisper => Some(WHISPER_CHUNK_SAMPLES),
            // Canary-180M-Flash was trained on clips up to 40 s.
            ModelKind::Canary => Some(16_000 * 30),
            // 25 s is ~310 audio tokens, well inside the 512-token prompt
            // budget even with hotwords.
            ModelKind::Qwen3Asr => Some(16_000 * 25),
            ModelKind::Moonshine => Some(16_000 * 20),
            ModelKind::SenseVoice => Some(16_000 * 30),
            // Past about 40 s Cohere silently drops everything after the
            // first sentences.
            ModelKind::CohereTranscribe => Some(16_000 * 30),
            // transcribe.cpp splits long audio itself, for the model at hand.
            ModelKind::NemoCtc
            | ModelKind::NemoTransducer
            | ModelKind::OmnilingualCtc
            | ModelKind::Ggml => None,
        }
    }
}

pub struct SttEngine {
    /// The sherpa-onnx recognizer; `None` for a transcribe.cpp model.
    recognizer: Option<OfflineRecognizer>,
    ggml: Option<super::ggml::GgmlEngine>,
    kind: ModelKind,
    /// A TDT model, which decodes with beam search (see [`is_tdt`]).
    tdt: bool,
    /// Present when the decoder can bias toward the user's dictionary.
    hotword_tokenizer: Option<super::hotwords::HotwordTokenizer>,
    /// Qwen3-ASR takes its language per stream.
    qwen3_language: Option<&'static str>,
    /// Provider the engine actually came up on (after fallback).
    pub provider: &'static str,
}

// SAFETY: OfflineRecognizer wraps the ONNX Runtime C API, which is documented
// thread-safe for inference. The engine is shared behind a mutex in the app.
unsafe impl Send for SttEngine {}
unsafe impl Sync for SttEngine {}

fn ensure_onnx_files_complete(onnx_paths: &[&Path], model_dir: &Path, label: &str) -> Result<()> {
    for path in onnx_paths {
        if let Some(missing) = super::models::missing_onnx_external_data(path) {
            return Err(CoreError::Transcription(format!(
                "{label} model incomplete in {} (missing external weights file {missing})",
                model_dir.display()
            )));
        }
    }
    Ok(())
}

/// `<needle>.int8.onnx`, then `<needle>.onnx`, then any `.onnx` naming it,
/// preferring int8.
fn find_onnx_part(model_dir: &Path, needle: &str) -> Option<PathBuf> {
    for name in [format!("{needle}.int8.onnx"), format!("{needle}.onnx")] {
        let path = model_dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut hits: Vec<PathBuf> = std::fs::read_dir(model_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let lower = n.to_lowercase();
                lower.ends_with(".onnx") && lower.contains(needle)
            })
        })
        .collect();
    hits.sort_by_key(|p| !p.to_string_lossy().to_lowercase().contains(".int8."));
    hits.into_iter().next()
}

fn require_file(model_dir: &Path, name: &str) -> Result<PathBuf> {
    let path = model_dir.join(name);
    if path.is_file() {
        Ok(path)
    } else {
        Err(CoreError::Transcription(format!(
            "{name} not found in {}",
            model_dir.display()
        )))
    }
}

impl SttEngine {
    pub fn new(model_dir: &Path, kind: ModelKind, language: Option<String>) -> Result<Self> {
        Self::new_with_provider(model_dir, kind, language, Provider::Cpu)
    }

    /// [`new`] with an execution-provider request. GPU providers that fail
    /// to create fall back to CPU transparently.
    pub fn new_with_provider(
        model_dir: &Path,
        kind: ModelKind,
        language: Option<String>,
        requested: Provider,
    ) -> Result<Self> {
        // The GGUF engine picks its device and falls back to the CPU itself;
        // the sherpa-onnx models see the request as ONNX Runtime can take it.
        let requested = if kind == ModelKind::Ggml {
            requested
        } else {
            requested.for_onnx()
        };
        match Self::build(model_dir, kind, language.clone(), requested) {
            Ok(e) => Ok(e),
            Err(err) if requested.is_gpu() => {
                log::warn!(
                    "provider '{}' unavailable ({err}); falling back to cpu",
                    requested.as_str()
                );
                Self::build(model_dir, kind, language.clone(), Provider::Cpu)
            }
            Err(err) => Err(err),
        }
    }

    fn build(
        model_dir: &Path,
        kind: ModelKind,
        language: Option<String>,
        provider: Provider,
    ) -> Result<Self> {
        if !model_dir.exists() {
            return Err(CoreError::Transcription(format!(
                "STT model directory not found at {}",
                model_dir.display()
            )));
        }

        if kind == ModelKind::Ggml {
            let ggml = super::ggml::GgmlEngine::load(model_dir, language, provider.gguf_gpu())?;
            log::info!(
                "STT engine loaded from {} (transcribe.cpp, {})",
                model_dir.display(),
                ggml.provider
            );
            return Ok(Self {
                recognizer: None,
                provider: ggml.provider,
                ggml: Some(ggml),
                kind,
                tdt: false,
                hotword_tokenizer: None,
                qwen3_language: None,
            });
        }

        let n_threads = super::cpu::optimal_stt_threads();

        let whisper_language = language
            .as_ref()
            .filter(|l| !l.is_empty() && l.as_str() != "auto")
            .cloned();

        let tdt = kind == ModelKind::NemoTransducer && is_tdt(model_dir);
        // Only beam search takes hotwords, so only TDT models get them.
        let hotword_tokenizer = tdt
            .then(|| super::hotwords::HotwordTokenizer::load(model_dir))
            .flatten();
        let mut config = match kind {
            ModelKind::Whisper => {
                let find_part = |needle: &str| -> Option<PathBuf> {
                    let direct = model_dir.join(format!("{needle}.onnx"));
                    if direct.exists() {
                        return Some(direct);
                    }
                    let mut hits: Vec<PathBuf> = std::fs::read_dir(model_dir)
                        .ok()?
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| {
                            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                                let lower = n.to_lowercase();
                                lower.ends_with(".onnx") && lower.contains(needle)
                            })
                        })
                        .collect();
                    hits.sort_by_key(|p| !p.to_string_lossy().to_lowercase().contains(".int8."));
                    hits.first().cloned()
                };
                let find_tokens = || -> Option<PathBuf> {
                    let direct = model_dir.join("tokens.txt");
                    if direct.exists() {
                        return Some(direct);
                    }
                    std::fs::read_dir(model_dir)
                        .ok()?
                        .flatten()
                        .map(|e| e.path())
                        .find(|p| {
                            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                                let lower = n.to_lowercase();
                                lower.contains("tokens") && lower.ends_with(".txt")
                            })
                        })
                };

                let (Some(encoder), Some(decoder), Some(tokens)) =
                    (find_part("encoder"), find_part("decoder"), find_tokens())
                else {
                    return Err(CoreError::Transcription(format!(
                    "whisper model incomplete in {} (need encoder.onnx, decoder.onnx, tokens.txt)",
                    model_dir.display()
                )));
                };
                ensure_onnx_files_complete(&[&encoder, &decoder], model_dir, "whisper")?;
                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        whisper: OfflineWhisperModelConfig {
                            encoder: Some(encoder.to_string_lossy().to_string()),
                            decoder: Some(decoder.to_string_lossy().to_string()),
                            language: whisper_language.clone(),
                            task: Some("transcribe".to_string()),
                            tail_paddings: WHISPER_TAIL_PADDING_FRAMES,
                            ..Default::default()
                        },
                        tokens: Some(tokens.to_string_lossy().to_string()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    ..Default::default()
                }
            }
            ModelKind::NemoTransducer => {
                let encoder = model_dir.join("encoder.onnx");
                let decoder = model_dir.join("decoder.onnx");
                let joiner = model_dir.join("joiner.onnx");
                let tokens = model_dir.join("tokens.txt");
                if !encoder.exists() || !decoder.exists() || !joiner.exists() || !tokens.exists() {
                    return Err(CoreError::Transcription(format!(
                    "transducer model incomplete in {} (need encoder.onnx, decoder.onnx, joiner.onnx, tokens.txt)",
                    model_dir.display()
                )));
                }
                ensure_onnx_files_complete(
                    &[&encoder, &decoder, &joiner],
                    model_dir,
                    "transducer",
                )?;
                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        transducer: OfflineTransducerModelConfig {
                            encoder: Some(encoder.to_string_lossy().to_string()),
                            decoder: Some(decoder.to_string_lossy().to_string()),
                            joiner: Some(joiner.to_string_lossy().to_string()),
                        },
                        tokens: Some(tokens.to_string_lossy().to_string()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        model_type: Some("nemo_transducer".to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    ..Default::default()
                }
            }
            ModelKind::NemoCtc => {
                let model_file = if model_dir.join("model.int8.onnx").exists() {
                    model_dir.join("model.int8.onnx")
                } else if model_dir.join("model.onnx").exists() {
                    model_dir.join("model.onnx")
                } else {
                    return Err(CoreError::Transcription(format!(
                        "no ONNX model file found in {}",
                        model_dir.display()
                    )));
                };

                let tokens_file = model_dir.join("tokens.txt");
                if !tokens_file.exists() {
                    return Err(CoreError::Transcription(format!(
                        "tokens.txt not found in {}",
                        model_dir.display()
                    )));
                }
                ensure_onnx_files_complete(&[&model_file], model_dir, "nemo_ctc")?;

                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        nemo_ctc: OfflineNemoEncDecCtcModelConfig {
                            model: Some(model_file.to_string_lossy().to_string()),
                        },
                        tokens: Some(tokens_file.to_string_lossy().to_string()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    blank_penalty: 1.2,
                    ..Default::default()
                }
            }
            ModelKind::OmnilingualCtc => {
                let model_file = if model_dir.join("model.int8.onnx").exists() {
                    model_dir.join("model.int8.onnx")
                } else if model_dir.join("model.onnx").exists() {
                    model_dir.join("model.onnx")
                } else {
                    return Err(CoreError::Transcription(format!(
                        "no ONNX model file found in {}",
                        model_dir.display()
                    )));
                };

                let tokens_file = model_dir.join("tokens.txt");
                if !tokens_file.exists() {
                    return Err(CoreError::Transcription(format!(
                        "tokens.txt not found in {}",
                        model_dir.display()
                    )));
                }
                ensure_onnx_files_complete(&[&model_file], model_dir, "omnilingual")?;

                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        omnilingual: OfflineOmnilingualAsrCtcModelConfig {
                            model: Some(model_file.to_string_lossy().to_string()),
                        },
                        tokens: Some(tokens_file.to_string_lossy().to_string()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    blank_penalty: 1.2,
                    ..Default::default()
                }
            }
            ModelKind::CohereTranscribe => {
                let find_part = |needle: &str| {
                    if model_dir.join(format!("{needle}.int8.onnx")).exists() {
                        return Some(model_dir.join(format!("{needle}.int8.onnx")));
                    }
                    if model_dir.join(format!("{needle}.onnx")).exists() {
                        return Some(model_dir.join(format!("{needle}.onnx")));
                    }
                    if let Ok(entries) = std::fs::read_dir(model_dir) {
                        for entry in entries.flatten() {
                            let n = entry.file_name().to_string_lossy().to_lowercase();
                            if n.ends_with(".onnx") && n.contains(needle) {
                                return Some(entry.path());
                            }
                        }
                    }
                    None
                };
                let (Some(encoder), Some(decoder)) = (find_part("encoder"), find_part("decoder")) else {
                    return Err(CoreError::Transcription(format!(
                        "cohere model incomplete in {} (need encoder.onnx, decoder.onnx)",
                        model_dir.display()
                    )));
                };
                let tokens_file = {
                    let direct = model_dir.join("tokens.txt");
                    if direct.exists() {
                        Some(direct)
                    } else {
                        std::fs::read_dir(model_dir).ok().and_then(|entries| {
                            entries.flatten().map(|e| e.path()).find(|p| {
                                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                                    let lower = n.to_lowercase();
                                    lower.contains("tokens") && lower.ends_with(".txt")
                                })
                            })
                        })
                    }
                };
                let Some(tokens_file) = tokens_file else {
                    return Err(CoreError::Transcription(format!(
                        "tokens.txt not found in {}",
                        model_dir.display()
                    )));
                };
                ensure_onnx_files_complete(&[&encoder, &decoder], model_dir, "cohere")?;

                let cohere_language = Some(cohere_language(whisper_language.as_deref()));

                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        cohere_transcribe: OfflineCohereTranscribeModelConfig {
                            encoder: Some(encoder.to_string_lossy().to_string()),
                            decoder: Some(decoder.to_string_lossy().to_string()),
                            language: cohere_language,
                            use_punct: true,
                            use_itn: true,
                        },
                        tokens: Some(tokens_file.to_string_lossy().to_string()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    ..Default::default()
                }
            }
            ModelKind::Canary => {
                let (Some(encoder), Some(decoder)) = (
                    find_onnx_part(model_dir, "encoder"),
                    find_onnx_part(model_dir, "decoder"),
                ) else {
                    return Err(CoreError::Transcription(format!(
                        "canary model incomplete in {} (need encoder.onnx, decoder.onnx)",
                        model_dir.display()
                    )));
                };
                let tokens = require_file(model_dir, "tokens.txt")?;
                ensure_onnx_files_complete(&[&encoder, &decoder], model_dir, "canary")?;
                let lang = canary_language(whisper_language.as_deref());
                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        canary: OfflineCanaryModelConfig {
                            encoder: Some(encoder.to_string_lossy().into_owned()),
                            decoder: Some(decoder.to_string_lossy().into_owned()),
                            src_lang: Some(lang.clone()),
                            tgt_lang: Some(lang),
                            use_pnc: true,
                        },
                        tokens: Some(tokens.to_string_lossy().into_owned()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    ..Default::default()
                }
            }
            ModelKind::Qwen3Asr => {
                let (Some(conv_frontend), Some(encoder), Some(decoder)) = (
                    find_onnx_part(model_dir, "conv_frontend"),
                    find_onnx_part(model_dir, "encoder"),
                    find_onnx_part(model_dir, "decoder"),
                ) else {
                    return Err(CoreError::Transcription(format!(
                        "qwen3-asr model incomplete in {} (need conv_frontend.onnx, encoder.onnx, decoder.onnx)",
                        model_dir.display()
                    )));
                };
                let tokenizer = model_dir.join("tokenizer");
                if !tokenizer.is_dir() {
                    return Err(CoreError::Transcription(format!(
                        "qwen3-asr tokenizer directory not found in {}",
                        model_dir.display()
                    )));
                }
                ensure_onnx_files_complete(
                    &[&conv_frontend, &encoder, &decoder],
                    model_dir,
                    "qwen3-asr",
                )?;
                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        qwen3_asr: OfflineQwen3ASRModelConfig {
                            conv_frontend: Some(conv_frontend.to_string_lossy().into_owned()),
                            encoder: Some(encoder.to_string_lossy().into_owned()),
                            decoder: Some(decoder.to_string_lossy().into_owned()),
                            tokenizer: Some(tokenizer.to_string_lossy().into_owned()),
                            // A 25 s chunk plus a hotword prompt can exceed
                            // the 128-token default answer.
                            max_new_tokens: 256,
                            ..Default::default()
                        },
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    ..Default::default()
                }
            }
            ModelKind::Moonshine => {
                let find = |needle: &str| {
                    let mut hits: Vec<PathBuf> = std::fs::read_dir(model_dir)
                        .ok()?
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| {
                            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                                let lower = n.to_lowercase();
                                (lower.ends_with(".ort") || lower.ends_with(".onnx"))
                                    && lower.contains(needle)
                            })
                        })
                        .collect();
                    hits.sort();
                    hits.into_iter().next()
                };
                let (Some(encoder), Some(decoder)) = (find("encoder"), find("decoder")) else {
                    return Err(CoreError::Transcription(format!(
                        "moonshine model incomplete in {} (need encoder_model.ort, decoder_model_merged.ort)",
                        model_dir.display()
                    )));
                };
                let tokens = require_file(model_dir, "tokens.txt")?;
                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        moonshine: OfflineMoonshineModelConfig {
                            encoder: Some(encoder.to_string_lossy().into_owned()),
                            merged_decoder: Some(decoder.to_string_lossy().into_owned()),
                            ..Default::default()
                        },
                        tokens: Some(tokens.to_string_lossy().into_owned()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    ..Default::default()
                }
            }
            ModelKind::SenseVoice => {
                let model = find_onnx_part(model_dir, "model").ok_or_else(|| {
                    CoreError::Transcription(format!(
                        "no ONNX model file found in {}",
                        model_dir.display()
                    ))
                })?;
                let tokens = require_file(model_dir, "tokens.txt")?;
                ensure_onnx_files_complete(&[&model], model_dir, "sense_voice")?;
                OfflineRecognizerConfig {
                    model_config: OfflineModelConfig {
                        sense_voice: OfflineSenseVoiceModelConfig {
                            model: Some(model.to_string_lossy().into_owned()),
                            language: Some(sense_voice_language(whisper_language.as_deref())),
                            use_itn: true,
                        },
                        tokens: Some(tokens.to_string_lossy().into_owned()),
                        num_threads: n_threads,
                        provider: Some(provider.as_str().to_string()),
                        debug: false,
                        ..Default::default()
                    },
                    decoding_method: Some("greedy_search".to_string()),
                    ..Default::default()
                }
            }
            ModelKind::Ggml => unreachable!("transcribe.cpp models return above"),
        };

        if tdt {
            config.decoding_method = Some("modified_beam_search".into());
            config.max_active_paths = 4;
        }
        let with_hotwords = hotword_tokenizer.as_ref().map(|tokenizer| {
            let mut biased = config.clone();
            biased.model_config.modeling_unit = Some("bpe".into());
            biased.model_config.bpe_vocab = Some(tokenizer.path.to_string_lossy().into_owned());
            biased.hotwords_score = 3.0;
            biased
        });
        // A vocabulary sherpa cannot use must not stop the model from loading:
        // dictionary words are then only repaired in the text.
        let (recognizer, hotword_tokenizer) =
            match with_hotwords.as_ref().and_then(OfflineRecognizer::create) {
                Some(recognizer) => (Some(recognizer), hotword_tokenizer),
                None => (OfflineRecognizer::create(&config), None),
            };
        let recognizer = recognizer.ok_or_else(|| {
            CoreError::Transcription(format!(
                "failed to create STT recognizer on provider '{}'; check model files",
                provider.as_str()
            ))
        })?;

        // If a GPU provider was requested, test forward execution with a micro-probe
        // to catch runtime driver/DLL/architecture incompatibilities (e.g. missing cuDNN,
        // unsupported Blackwell sm_120 architecture, etc.) and trigger clean CPU fallback.
        if provider.is_gpu() {
            let probe_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let stream = recognizer.create_stream();
                let silence = vec![0.0f32; 1600]; // 0.1s dummy buffer
                stream.accept_waveform(16000, &silence);
                recognizer.decode(&stream);
                let _ = stream.get_result();
            }));
            if probe_result.is_err() {
                return Err(CoreError::Transcription(format!(
                    "GPU provider '{}' failed runtime inference probe; driver or hardware incompatible",
                    provider.as_str()
                )));
            }
        }

        log::info!(
            "STT engine loaded from {} ({n_threads} threads, {:?}, provider {})",
            model_dir.display(),
            kind,
            provider.as_str()
        );

        Ok(Self {
            recognizer: Some(recognizer),
            ggml: None,
            kind,
            tdt,
            hotword_tokenizer,
            qwen3_language: (kind == ModelKind::Qwen3Asr)
                .then(|| qwen3_language(whisper_language.as_deref()))
                .flatten(),
            provider: provider.as_str(),
        })
    }

    /// The sherpa-onnx recognizer. Only transcribe.cpp engines lack one, and
    /// every public entry point hands those to [`super::ggml`] first.
    fn recognizer(&self) -> &OfflineRecognizer {
        self.recognizer
            .as_ref()
            .expect("sherpa-onnx path taken by a transcribe.cpp engine")
    }

    /// Leave fillers, repetitions and false starts out of transcripts, for
    /// models that can (Cohere Transcribe 2). Others ignore it.
    pub fn set_clean_transcript(&self, clean: bool) {
        if let Some(ggml) = &self.ggml {
            ggml.set_clean_transcript(clean);
        }
    }

    /// Whether the engine decodes with beam search.
    pub fn uses_beam_search(&self) -> bool {
        self.tdt
    }

    /// Hotwords in the form the native decoder takes, when it takes any.
    fn native_hotwords(&self, hotwords: Option<&str>) -> Option<String> {
        let words = hotwords?;
        if self.kind == ModelKind::Qwen3Asr {
            return qwen3_hotwords(words);
        }
        self.hotword_tokenizer.as_ref()?.prepare(words)
    }

    fn create_stream(&self, native_hotwords: Option<&str>) -> sherpa_onnx::OfflineStream {
        let stream = match native_hotwords {
            Some(words) if self.tdt => self.recognizer().create_stream_with_hotwords(words),
            _ => self.recognizer().create_stream(),
        };
        if self.tdt {
            stream.set_option("length_reward", TDT_LENGTH_REWARD);
        }
        if self.kind == ModelKind::Qwen3Asr {
            if let Some(words) = native_hotwords {
                stream.set_option("hotwords", words);
            }
            if let Some(language) = self.qwen3_language {
                stream.set_option("language", language);
            }
        }
        stream
    }

    pub fn transcribe(&self, audio: &[f32], hotwords: Option<&str>) -> Result<String> {
        if audio.len() < MIN_AUDIO_SAMPLES {
            return Ok(String::new());
        }
        if let Some(ggml) = &self.ggml {
            return ggml.transcribe(audio, hotwords);
        }

        // Whisper models have a hard 30-second context window.
        // Longer audio must be chunked or sherpa-onnx silently truncates.
        //
        // The NeMo transducer/CTC (Parakeet) offline models do NOT need this:
        // they accept arbitrarily long audio in a single pass (verified
        // empirically; sherpa-onnx only *advises* <=30s for offline models), and
        // splitting 120 s of speech at 60 s did not make them faster.
        // Streaming models feed samples incrementally and are unaffected too.
        if let Some(limit) = self.kind.chunk_samples().filter(|limit| audio.len() > *limit) {
            let chunks: Vec<&[f32]> = split_at_quiet_points(audio, limit)
                .into_iter()
                .filter(|c| c.len() >= MIN_AUDIO_SAMPLES)
                .collect();
            let results = self.transcribe_batch_chunks(&chunks, hotwords)?;
            return Ok(results.join(" "));
        }

        self.transcribe_single(audio, hotwords)
    }

    /// Decodes multiple audio chunks in a single batched pass using
    /// `decode_multiple_streams`. This allows ONNX Runtime to execute GEMM / encoder-decoder
    /// passes concurrently across available CPU threads instead of sequentially.
    pub fn transcribe_batch_chunks(
        &self,
        chunks: &[&[f32]],
        hotwords: Option<&str>,
    ) -> Result<Vec<String>> {
        if chunks.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(ggml) = &self.ggml {
            return chunks
                .iter()
                .filter(|chunk| chunk.len() >= MIN_AUDIO_SAMPLES)
                .map(|chunk| ggml.transcribe(chunk, hotwords))
                .filter(|text| !matches!(text, Ok(t) if t.is_empty()))
                .collect();
        }

        if chunks.len() == 1 {
            let text = self.transcribe_single(chunks[0], hotwords)?;
            return Ok(if text.is_empty() { vec![] } else { vec![text] });
        }

        let native_hotwords = self.native_hotwords(hotwords);

        let streams: Vec<_> = chunks
            .iter()
            .map(|chunk| {
                let stream = self.create_stream(native_hotwords.as_deref());
                self.feed(&stream, chunk);
                stream
            })
            .collect();

        let stream_refs: Vec<&_> = streams.iter().collect();
        self.recognizer().decode_multiple_streams(&stream_refs);

        let mut results = Vec::with_capacity(streams.len());
        for stream in &streams {
            if let Some(res) = stream.get_result() {
                let trimmed = res.text.trim();
                if !trimmed.is_empty() {
                    results.push(trimmed.to_string());
                }
            }
        }

        Ok(results)
    }

    /// Hands the whole clip to the stream in one call. Since sherpa-onnx 2.0
    /// an offline stream finishes its input on the first `accept_waveform`
    /// and throws (aborting the process) on a second one, so Whisper's
    /// silence padding is appended here rather than fed separately.
    fn feed(&self, stream: &sherpa_onnx::OfflineStream, audio: &[f32]) {
        let padding = if self.kind == ModelKind::Whisper {
            whisper_silence_padding(audio.len())
        } else {
            0
        };
        if padding == 0 {
            stream.accept_waveform(16000, audio);
        } else {
            let mut padded = Vec::with_capacity(audio.len() + padding);
            padded.extend_from_slice(audio);
            padded.resize(audio.len() + padding, 0.0);
            stream.accept_waveform(16000, &padded);
        }
    }

    fn transcribe_single(&self, audio: &[f32], hotwords: Option<&str>) -> Result<String> {
        if audio.len() < MIN_AUDIO_SAMPLES {
            return Ok(String::new());
        }

        let native_hotwords = self.native_hotwords(hotwords);
        let stream = self.create_stream(native_hotwords.as_deref());
        self.feed(&stream, audio);
        self.recognizer().decode(&stream);

        let result = stream
            .get_result()
            .ok_or_else(|| CoreError::Transcription("no result from STT recognizer".to_string()))?;

        Ok(result.text.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cohere_never_receives_a_language_it_rejects() {
        assert_eq!(cohere_language(None), "en");
        assert_eq!(cohere_language(Some("de")), "de");
        assert_eq!(cohere_language(Some("ur")), "en");
    }

    #[test]
    fn only_short_whisper_clips_get_padding() {
        assert_eq!(whisper_silence_padding(16_000), 16_000 * 7);
        assert_eq!(whisper_silence_padding(WHISPER_MIN_SAMPLES), 0);
        assert_eq!(whisper_silence_padding(WHISPER_MIN_SAMPLES + 1), 0);
    }

    #[test]
    fn long_audio_splits_at_quiet_points_and_keeps_every_sample() {
        let mut audio = vec![0.5f32; 30_000];
        audio[9_000..9_480].fill(0.0);
        let chunks = split_at_quiet_points(&audio, 10_000);
        assert!((9_000..=9_480).contains(&chunks[0].len()), "{}", chunks[0].len());
        assert_eq!(chunks.iter().map(|c| c.len()).sum::<usize>(), audio.len());
        assert!(chunks.iter().all(|c| c.len() <= 10_000));
    }


    #[test]
    #[ignore = "requires installed NeMo model assets"]
    fn installed_offline_nemo_hotwords_are_native_safe() {
        for id in [
            crate::stt::models::PARAKEET_TDT_V2_MODEL_ID,
            crate::stt::models::PARAKEET_TDT_ULTRA_MODEL_ID,
        ] {
            let dir = crate::stt::models::model_dir_for(id);
            if !crate::stt::models::is_model_installed(id) {
                continue;
            }
            let engine = SttEngine::new(&dir, ModelKind::NemoTransducer, None).unwrap();
            let tokenizer = engine
                .hotword_tokenizer
                .as_ref()
                .expect("installed BPE vocab must enable supported decoder");
            assert!(tokenizer.prepare("open dictate").is_some());
            assert!(engine
                .transcribe(&vec![0.0; 6400], Some("open dictate"))
                .is_ok());
        }
    }

    #[test]
    fn only_tdt_transducers_use_beam_search() {
        use crate::stt::models::*;
        for id in [
            PARAKEET_TDT_06B_MODEL_ID,
            PARAKEET_TDT_V2_MODEL_ID,
            PARAKEET_TDT_ULTRA_MODEL_ID,
            PARAKEET_TDT_110M_TRANSDUCER_MODEL_ID,
        ] {
            assert!(is_tdt(&model_dir_for(id)), "{id}");
        }
        assert!(!is_tdt(&model_dir_for(PARAKEET_UNIFIED_EN_MODEL_ID)));
    }

    #[test]
    fn engine_requires_existing_model_dir() {
        let missing = std::env::temp_dir().join("opendictate-no-such-dir");
        assert!(SttEngine::new(&missing, ModelKind::NemoCtc, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::Whisper, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::NemoTransducer, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::OmnilingualCtc, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::CohereTranscribe, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::Canary, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::Qwen3Asr, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::Moonshine, None).is_err());
        assert!(SttEngine::new(&missing, ModelKind::SenseVoice, None).is_err());
    }

    #[test]
    fn new_model_languages_map_to_what_each_model_accepts() {
        assert_eq!(canary_language(Some("de")), "de");
        assert_eq!(canary_language(Some("ja")), "en");
        assert_eq!(canary_language(None), "en");
        assert_eq!(sense_voice_language(Some("yue")), "yue");
        assert_eq!(sense_voice_language(Some("de")), "auto");
        assert_eq!(sense_voice_language(None), "auto");
        assert_eq!(qwen3_language(Some("de")), Some("German"));
        assert_eq!(qwen3_language(Some("xx")), None);
        assert_eq!(qwen3_language(None), None);
    }

    #[test]
    fn qwen3_hotwords_become_one_comma_list() {
        assert_eq!(
            qwen3_hotwords("OpenDictate\nNew, York\n\n  sherpa onnx "),
            Some("OpenDictate,New York,sherpa onnx".to_string())
        );
        assert_eq!(qwen3_hotwords("\n \n"), None);
    }

    #[test]
    fn only_bounded_context_models_are_chunked() {
        assert_eq!(ModelKind::Whisper.chunk_samples(), Some(WHISPER_CHUNK_SAMPLES));
        assert!(ModelKind::Qwen3Asr.chunk_samples().is_some());
        assert!(ModelKind::Canary.chunk_samples().is_some());
        assert_eq!(ModelKind::NemoTransducer.chunk_samples(), None);
        assert_eq!(ModelKind::NemoCtc.chunk_samples(), None);
    }

    #[test]
    fn cohere_errors_cleanly_when_external_data_or_tokens_missing() {
        let tmp = std::env::temp_dir().join(format!(
            "opendictate-cohere-incomplete-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let mut encoder = vec![0u8; 1024];
        let ext_marker = b"\x0a\x08location\x12\x16encoder.int8.onnx.data";
        encoder[64..64 + ext_marker.len()].copy_from_slice(ext_marker);
        std::fs::write(tmp.join("encoder.int8.onnx"), &encoder).unwrap();
        std::fs::write(tmp.join("decoder.int8.onnx"), vec![0u8; 1024]).unwrap();
        std::fs::write(tmp.join("tokens.txt"), b"<|endoftext|> 3\n").unwrap();

        let err = SttEngine::new(&tmp, ModelKind::CohereTranscribe, None)
            .err()
            .expect("missing external data must return Err cleanly");
        assert!(
            err.to_string().contains("encoder.int8.onnx.data"),
            "unexpected error: {err}"
        );

        std::fs::write(tmp.join("encoder.int8.onnx.data"), vec![1u8; 16]).unwrap();
        std::fs::remove_file(tmp.join("tokens.txt")).unwrap();
        let err = SttEngine::new(&tmp, ModelKind::CohereTranscribe, None)
            .err()
            .expect("missing tokens.txt must return Err cleanly");
        assert!(
            err.to_string().contains("tokens.txt"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn engine_loads_installed_whisper_turbo_if_present() {
        let dir = crate::stt::models::model_dir_for(crate::stt::models::WHISPER_TURBO_MODEL_ID);
        if crate::stt::models::is_model_installed(crate::stt::models::WHISPER_TURBO_MODEL_ID) {
            let engine = SttEngine::new(&dir, ModelKind::Whisper, None);
            assert!(
                engine.is_ok(),
                "failed to load whisper-turbo engine: {:?}",
                engine.err()
            );
            // Verify inference on 1 second of silence
            let silence = vec![0.0f32; 16000];
            let res = engine.unwrap().transcribe(&silence, None);
            assert!(res.is_ok(), "transcribe error: {:?}", res.err());
        }
    }

    #[test]
    fn engine_whisper_multi_chunk_batch_decoding() {
        let dir = crate::stt::models::model_dir_for(crate::stt::models::WHISPER_TURBO_MODEL_ID);
        if crate::stt::models::is_model_installed(crate::stt::models::WHISPER_TURBO_MODEL_ID) {
            let engine = SttEngine::new(&dir, ModelKind::Whisper, None).unwrap();
            // 31 seconds of audio triggers chunking (> WHISPER_CHUNK_SAMPLES)
            let multi_chunk = vec![0.0f32; WHISPER_CHUNK_SAMPLES + 16000];
            let res = engine.transcribe_batch_chunks(&[&multi_chunk[..WHISPER_CHUNK_SAMPLES], &multi_chunk[WHISPER_CHUNK_SAMPLES..]], None);
            assert!(res.is_ok(), "transcribe batch error: {:?}", res.err());
        }
    }
}
