use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use bzip2::read::BzDecoder;
use serde::{Deserialize, Serialize};
use tar::Archive;

use super::engine::ModelKind;
use crate::error::{CoreError, Result};

pub const DEFAULT_MODEL: &str = "parakeet-tdt-ctc-110m";
pub const VAD_FILENAME: &str = "silero_vad.onnx";

pub const STT_MODEL_ID: &str = "parakeet-tdt-ctc-110m-int8";
pub const VAD_MODEL_ID: &str = "silero-vad-v4";
pub const PARAKEET_TDT_06B_MODEL_ID: &str = "parakeet-tdt-0.6b-v3";
pub const PARAKEET_TDT_V2_MODEL_ID: &str = "parakeet-tdt-0.6b-v2";
pub const PARAKEET_TDT_ULTRA_MODEL_ID: &str = "parakeet-tdt-0.6b-ultra";
pub const PARAKEET_TDT_110M_TRANSDUCER_MODEL_ID: &str = "parakeet-tdt-110m-transducer-int8";
pub const PARAKEET_UNIFIED_EN_MODEL_ID: &str = "parakeet-unified-en-0.6b";
pub const PARAKEET_STREAMING_MODEL_ID: &str = "parakeet-unified-en-0.6b-int8-streaming-560ms";
/// Kept stable although the archive moved from fp32 to int8: existing
/// installs keep working and are offered the int8 archive as an update.
pub const FASTCONFORMER_STREAMING_80MS_MODEL_ID: &str = "nemo-streaming-fastconformer-ctc-en-80ms";
pub const NEMOTRON_STREAMING_EN_MODEL_ID: &str = "nemotron-speech-streaming-en-0.6b-160ms";
pub const NEMOTRON_35_STREAMING_MODEL_ID: &str = "nemotron-3.5-asr-streaming-0.6b-560ms";
pub const WHISPER_TINY_MODEL_ID: &str = "whisper-tiny-en";
pub const WHISPER_BASE_MODEL_ID: &str = "whisper-base-en";
pub const WHISPER_SMALL_MODEL_ID: &str = "whisper-small-en";
pub const WHISPER_TURBO_MODEL_ID: &str = "whisper-turbo-en";
pub const WHISPER_MEDIUM_MODEL_ID: &str = "whisper-medium-en";
pub const WHISPER_BASE_MULTI_MODEL_ID: &str = "whisper-base";
pub const WHISPER_SMALL_MULTI_MODEL_ID: &str = "whisper-small";
pub const WHISPER_DISTIL_LARGE_V35_MODEL_ID: &str = "whisper-distil-large-v3.5";
/// Kept stable across the v1 -> v2 archive swap (see
/// [`FASTCONFORMER_STREAMING_80MS_MODEL_ID`]).
pub const OMNILINGUAL_ASR_MODEL_ID: &str = "omnilingual-asr-1600-languages-300m-ctc-int8";
pub const COHERE_TRANSCRIBE_MODEL_ID: &str = "cohere-transcribe-14-lang-int8";
pub const COHERE_TRANSCRIBE_2_MODEL_ID: &str = "cohere-transcribe-2.0";
pub const COHERE_TRANSCRIBE_2_NANO_MODEL_ID: &str = "cohere-transcribe-2.0-nano";
/// Language models for the built-in AI polish, run by `crate::llm`.
pub const QWEN35_08B_MODEL_ID: &str = "qwen3.5-0.8b";
pub const QWEN35_2B_MODEL_ID: &str = "qwen3.5-2b";
pub const DEFAULT_POLISH_MODEL_ID: &str = QWEN35_08B_MODEL_ID;
pub const CANARY_180M_FLASH_MODEL_ID: &str = "canary-180m-flash-int8";
pub const QWEN3_ASR_MODEL_ID: &str = "qwen3-asr-0.6b-int8";
pub const MOONSHINE_TINY_MODEL_ID: &str = "moonshine-tiny-en";
pub const MOONSHINE_BASE_MODEL_ID: &str = "moonshine-base-en";
pub const SENSE_VOICE_MODEL_ID: &str = "sense-voice-small-int8";

macro_rules! asr_archive {
    ($name:literal) => {
        concat!(
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/",
            $name
        )
    };
}

const PARAKEET_INT8_ARCHIVE: &str =
    asr_archive!("sherpa-onnx-nemo-parakeet_tdt_ctc_110m-en-36000-int8.tar.bz2");
const PARAKEET_ARCHIVE: &str =
    asr_archive!("sherpa-onnx-nemo-parakeet_tdt_ctc_110m-en-36000.tar.bz2");
const PARAKEET_ARCHIVE_SHA256: &str =
    "c3305c7f9ca024ede34c091dba69a2970152553af49c68035f72a942bbfbe645";
const PARAKEET_ARCHIVE_SIZE: u64 = 434_206_949;
/// Internal live-caption engine: a 20M-param zipformer transducer that decodes
/// faster than real time even on low-power CPUs. Not user-selectable; it only
/// ever powers partial captions while an accuracy model produces the final
/// transcript.
pub const CAPTION_MODEL_ID: &str = "streaming-zipformer-en-20m-2023-02-17";
pub const KWS_MODEL_ID: &str = "kws-zipformer-gigaspeech-3.3m-2024-01-01";
const SILERO_VAD_URL: &str = asr_archive!("silero_vad.onnx");

pub(crate) const MODEL_MIN_BYTES: u64 = 1_000_000;
/// Zipformer streaming decoders/joiners are genuinely small (a few hundred
/// KB), so the part minimum must be lower than the encoder's.
pub(crate) const STREAMING_PART_MIN_BYTES: u64 = 100_000;
const TOKENS_MIN_BYTES: u64 = 100;
/// The silero VAD onnx is ~1.7 MB; the old 100 KB threshold accepted
/// truncated/garbage downloads as "installed".
const VAD_MIN_BYTES: u64 = 500_000;
pub(crate) const WHISPER_PART_MIN_BYTES: u64 = 5_000_000;
/// Written into an installed model directory: the archive it came from. A
/// catalog entry whose archive changed reports the install as outdated.
const SOURCE_MARKER: &str = ".opendictate-source";

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub engine_key: Option<String>,
    pub company: Option<String>,
    pub size_bytes: u64,
    pub disk_bytes: u64,
    pub installed: bool,
    pub available: bool,
    pub streaming: bool,
    /// ISO 639 codes the model transcribes. Empty means "any language"
    /// (Omnilingual's 1600+).
    pub languages: Vec<String>,
    /// The model detects the spoken language by itself ("Auto" works).
    pub language_auto: bool,
    /// The model honours a chosen language from the Language setting.
    pub language_forced: bool,
    /// Installed from an archive the catalog has since replaced; downloading
    /// again installs the new archive in place.
    pub outdated: bool,
}

/// How a catalog entry is installed and which engine decodes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    DefaultCtc,
    Transducer,
    Whisper,
    Omnilingual,
    Cohere,
    Canary,
    Qwen3,
    Moonshine,
    SenseVoice,
    /// One GGUF file run by transcribe.cpp instead of sherpa-onnx.
    Ggml,
    TinyAsr,
    /// A GGUF language model for the built-in AI polish. Installing one also
    /// installs llama.cpp's server, which runs it.
    Llm,
    StreamingTransducer,
    StreamingCtc,
    Caption,
    Kws,
    Vad,
}

#[derive(Debug, Clone, Copy)]
struct Languages {
    codes: &'static [&'static str],
    auto: bool,
    forced: bool,
}

const ENGLISH: Languages = Languages {
    codes: &["en"],
    auto: false,
    forced: false,
};
const NONE: Languages = Languages {
    codes: &[],
    auto: false,
    forced: false,
};
/// Parakeet TDT v3 / Ultra: 25 European languages, detected automatically.
const PARAKEET_EU: Languages = Languages {
    codes: &[
        "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt",
        "mt", "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
    ],
    auto: true,
    forced: false,
};
/// Whisper's language codes. Large-v3 and Turbo know all of them; the older
/// tokenizers (Base, Small) stop before the last one, Cantonese.
const WHISPER_CODES: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it",
    "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur",
    "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si",
    "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
    "ha", "ba", "jw", "su", "yue",
];
const WHISPER_TURBO_LANGS: Languages = Languages {
    codes: WHISPER_CODES,
    auto: true,
    forced: true,
};
const WHISPER_MULTI: Languages = Languages {
    codes: WHISPER_CODES.split_at(WHISPER_CODES.len() - 1).0,
    auto: true,
    forced: true,
};
const COHERE_LANGS: Languages = Languages {
    codes: &[
        "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
    ],
    auto: false,
    forced: true,
};
/// Cohere Transcribe 2 also detects the language by itself.
const COHERE_2_LANGS: Languages = Languages {
    auto: true,
    ..COHERE_LANGS
};
const CANARY_LANGS: Languages = Languages {
    codes: super::engine::CANARY_LANGUAGES,
    auto: false,
    forced: true,
};
const QWEN3_LANGS: Languages = Languages {
    codes: &[
        "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja",
        "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "hu", "mk", "ro",
    ],
    auto: true,
    forced: true,
};
const SENSE_VOICE_LANGS: Languages = Languages {
    codes: super::engine::SENSE_VOICE_LANGUAGES,
    auto: true,
    forced: true,
};
/// Nemotron 3.5 ASR Streaming: language prompts present in the model's
/// metadata (base codes; sherpa maps "de" to its "de-DE" prompt).
const NEMOTRON_35_LANGS: Languages = Languages {
    codes: NEMOTRON_35_LANGUAGE_CODES,
    auto: true,
    forced: true,
};
pub const NEMOTRON_35_LANGUAGE_CODES: &[&str] = &[
    "ar", "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hi", "hr", "hu", "it", "ja",
    "ko", "lt", "lv", "nl", "no", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi", "zh",
];
const OMNILINGUAL_LANGS: Languages = Languages {
    codes: &[],
    auto: true,
    forced: false,
};

struct ModelDef {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    engine_key: Option<&'static str>,
    company: Option<&'static str>,
    /// Exact archive size from the GitHub release API.
    size_bytes: u64,
    url: &'static str,
    /// SHA-256 of the archive, from the release API's `digest` (or computed
    /// once for assets uploaded before GitHub published digests).
    sha256: Option<&'static str>,
    available: bool,
    streaming: bool,
    family: Family,
    languages: Languages,
    /// Archive file names this entry used before. An install from one of
    /// them (or with no source marker, for pre-marker installs) is outdated.
    replaced_archives: bool,
}

include!("tiny_catalog.rs");

fn all_models() -> impl Iterator<Item = &'static ModelDef> {
    MODELS.iter().chain(TINY_MODELS)
}

const MODELS: &[ModelDef] = &[
    ModelDef {
        id: STT_MODEL_ID,
        name: "Parakeet TDT 110M (int8)",
        kind: "stt",
        engine_key: Some("parakeet"),
        company: Some("NVIDIA"),
        size_bytes: 104_337_827,
        url: PARAKEET_INT8_ARCHIVE,
        sha256: Some("17f945007b52ccd8b7200ffc7c5652e9e8e961dfdf479cefcabd06cf5703630b"),
        available: true,
        streaming: false,
        family: Family::DefaultCtc,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: CAPTION_MODEL_ID,
        name: "Zipformer EN 20M (captions)",
        kind: "caption",
        engine_key: None,
        company: Some("Next-gen Kaldi"),
        size_bytes: 127_887_156,
        url: asr_archive!("sherpa-onnx-streaming-zipformer-en-20M-2023-02-17.tar.bz2"),
        sha256: Some("9c559283e8498d3fe95913c79ca1cb454bb26281ac2b102b41306c7d752765d9"),
        available: true,
        // Not a user-selectable STT model; `streaming` flags selectable
        // engines only. This one powers live captions internally.
        streaming: false,
        family: Family::Caption,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: VAD_MODEL_ID,
        name: "Silero VAD v4",
        kind: "vad",
        engine_key: None,
        company: Some("Silero"),
        size_bytes: 643_854,
        url: SILERO_VAD_URL,
        sha256: Some("9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6"),
        available: true,
        streaming: false,
        family: Family::Vad,
        languages: NONE,
        replaced_archives: false,
    },
    ModelDef {
        id: KWS_MODEL_ID,
        name: "Zipformer 3.3M (Wake Word / KWS)",
        kind: "kws",
        engine_key: None,
        company: Some("Next-gen Kaldi"),
        size_bytes: 17_626_723,
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2",
        sha256: Some("f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a"),
        available: true,
        streaming: false,
        family: Family::Kws,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: PARAKEET_STREAMING_MODEL_ID,
        name: "Parakeet Unified 0.6B (Streaming)",
        kind: "stt",
        engine_key: Some("parakeet-streaming"),
        company: Some("NVIDIA"),
        size_bytes: 501_360_769,
        url: asr_archive!("sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8-streaming-560ms.tar.bz2"),
        sha256: Some("dd2c2698f102eafbf0ee54bdfd7cd842ec00fa6cf2475cbbb048887f794ff52e"),
        available: true,
        streaming: true,
        family: Family::StreamingTransducer,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: NEMOTRON_STREAMING_EN_MODEL_ID,
        name: "Nemotron Speech Streaming EN 0.6B (160ms)",
        kind: "stt",
        engine_key: Some("nemotron-streaming"),
        company: Some("NVIDIA"),
        size_bytes: 463_945_198,
        url: asr_archive!("sherpa-onnx-nemotron-speech-streaming-en-0.6b-160ms-int8-2026-04-25.tar.bz2"),
        sha256: Some("0ae73a41cd51599dc7cac9ac083d9d35de53d762ca45923505fde47a3751814b"),
        available: true,
        streaming: true,
        family: Family::StreamingTransducer,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: NEMOTRON_35_STREAMING_MODEL_ID,
        name: "Nemotron 3.5 ASR Streaming 0.6B (Multilingual)",
        kind: "stt",
        engine_key: Some("nemotron-streaming"),
        company: Some("NVIDIA"),
        size_bytes: 475_271_763,
        url: asr_archive!("sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11.tar.bz2"),
        sha256: Some("c6bf5e0df765f9d5b43bc9e0536d4b4b3e7d40bdf5ecf13e45f134c51c05ae3a"),
        available: true,
        streaming: true,
        family: Family::StreamingTransducer,
        languages: NEMOTRON_35_LANGS,
        replaced_archives: false,
    },
    ModelDef {
        id: FASTCONFORMER_STREAMING_80MS_MODEL_ID,
        name: "FastConformer 80ms (Streaming)",
        kind: "stt",
        engine_key: Some("fastconformer-streaming"),
        company: Some("NVIDIA"),
        size_bytes: 99_459_493,
        url: asr_archive!("sherpa-onnx-nemo-streaming-fast-conformer-ctc-en-80ms-int8.tar.bz2"),
        sha256: Some("479759fbd5c69c909e7175d7773105a1bfabf82fa533de68c546c89d85f234e8"),
        available: true,
        streaming: true,
        family: Family::StreamingCtc,
        languages: ENGLISH,
        // Was the 432 MB fp32 archive.
        replaced_archives: true,
    },
    ModelDef {
        id: MOONSHINE_TINY_MODEL_ID,
        name: "Moonshine Tiny (en)",
        kind: "stt",
        engine_key: Some("moonshine"),
        company: Some("Useful Sensors"),
        size_bytes: 29_858_559,
        url: asr_archive!("sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2"),
        sha256: Some("9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d"),
        available: true,
        streaming: false,
        family: Family::Moonshine,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: MOONSHINE_BASE_MODEL_ID,
        name: "Moonshine Base (en)",
        kind: "stt",
        engine_key: Some("moonshine"),
        company: Some("Useful Sensors"),
        size_bytes: 111_266_225,
        url: asr_archive!("sherpa-onnx-moonshine-base-en-quantized-2026-02-27.tar.bz2"),
        sha256: Some("43232c1d13013d37317163baec3135bd771a186a4356f28c889bab453bb0e891"),
        available: true,
        streaming: false,
        family: Family::Moonshine,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: PARAKEET_TDT_110M_TRANSDUCER_MODEL_ID,
        name: "Parakeet TDT 110M Transducer (int8)",
        kind: "stt",
        engine_key: Some("parakeet"),
        company: Some("NVIDIA"),
        size_bytes: 108_035_095,
        url: asr_archive!("sherpa-onnx-nemo-parakeet_tdt_transducer_110m-en-36000-int8.tar.bz2"),
        sha256: Some("f628312e9fdf8686374cb01a69425c41732529d540860311f16f37cbc32cfe9b"),
        available: true,
        streaming: false,
        family: Family::Transducer,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_TINY_MODEL_ID,
        name: "Whisper Tiny (en)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 118_071_777,
        url: asr_archive!("sherpa-onnx-whisper-tiny.en.tar.bz2"),
        sha256: WHISPER_TINY_EN_SHA256,
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: CANARY_180M_FLASH_MODEL_ID,
        name: "Canary 180M Flash (en/de/es/fr)",
        kind: "stt",
        engine_key: Some("canary"),
        company: Some("NVIDIA"),
        size_bytes: 153_692_328,
        url: asr_archive!("sherpa-onnx-nemo-canary-180m-flash-en-es-de-fr-int8.tar.bz2"),
        sha256: Some("7a38ed8b13f014ad632b09ff8d22e0c6f1359dd046af9235d281dfae841b9ab9"),
        available: true,
        streaming: false,
        family: Family::Canary,
        languages: CANARY_LANGS,
        replaced_archives: false,
    },
    ModelDef {
        id: SENSE_VOICE_MODEL_ID,
        name: "SenseVoice Small (zh/en/ja/ko/yue)",
        kind: "stt",
        engine_key: Some("sense-voice"),
        company: Some("Alibaba FunASR"),
        // The original FunAudioLLM/SenseVoiceSmall export. The 2025-09-09
        // archive is a Cantonese fine-tune (ASLP-lab WSYue-ASR) and garbles
        // English and Japanese.
        size_bytes: 163_002_883,
        url: asr_archive!("sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2"),
        sha256: Some("7d1efa2138a65b0b488df37f8b89e3d91a60676e416f515b952358d83dfd347e"),
        available: true,
        streaming: false,
        family: Family::SenseVoice,
        languages: SENSE_VOICE_LANGS,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_BASE_MODEL_ID,
        name: "Whisper Base (en)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 208_576_005,
        url: asr_archive!("sherpa-onnx-whisper-base.en.tar.bz2"),
        sha256: WHISPER_BASE_EN_SHA256,
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_BASE_MULTI_MODEL_ID,
        name: "Whisper Base (Multilingual)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 207_557_382,
        url: asr_archive!("sherpa-onnx-whisper-base.tar.bz2"),
        sha256: WHISPER_BASE_SHA256,
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: WHISPER_MULTI,
        replaced_archives: false,
    },
    ModelDef {
        id: OMNILINGUAL_ASR_MODEL_ID,
        name: "Omnilingual ASR 300M v2 (1600+ Languages)",
        kind: "stt",
        engine_key: Some("omnilingual"),
        company: Some("Meta"),
        size_bytes: 292_313_120,
        url: asr_archive!("sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05.tar.bz2"),
        sha256: Some("951b32409aade32bd525310bb39e9666773ba3fc611a39e817f620936d76c631"),
        available: true,
        streaming: false,
        family: Family::Omnilingual,
        languages: OMNILINGUAL_LANGS,
        // Was the v1 archive (…-ctc-int8-2025-11-12).
        replaced_archives: true,
    },
    ModelDef {
        id: PARAKEET_TDT_V2_MODEL_ID,
        name: "Parakeet TDT 0.6B v2 (English)",
        kind: "stt",
        engine_key: Some("parakeet"),
        company: Some("NVIDIA"),
        size_bytes: 482_440_461,
        url: asr_archive!("sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2"),
        sha256: Some("6fc4426b54aa549a0019b8a75b8dea59164e71790a37ac56a045ad57f915f714"),
        available: true,
        streaming: false,
        family: Family::Transducer,
        languages: ENGLISH,
        replaced_archives: false,
    },
    // Run by transcribe.cpp, which was twice as fast as the sherpa-onnx int8
    // build on the CPU (6.8x against 3.3x real time on an i5-8350U, 8 min of
    // LibriSpeech) at the same word error rate. Installs of the sherpa-onnx
    // archive keep working on sherpa-onnx (see `legacy_family`).
    ModelDef {
        id: PARAKEET_TDT_06B_MODEL_ID,
        name: "Parakeet TDT 0.6B v3 (Multilingual)",
        kind: "stt",
        engine_key: Some("parakeet"),
        company: Some("NVIDIA"),
        size_bytes: 485_425_504,
        url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf/resolve/d8d8c32cb2017c57e5307767343e97870f8a7f53/parakeet-tdt-0.6b-v3-Q4_K_M.gguf",
        sha256: Some("b68557be1e3c40207fd7c4bd9d63f1d3316b963f15325bfb0cc16a8bb0ffd181"),
        available: true,
        streaming: false,
        family: Family::Ggml,
        languages: PARAKEET_EU,
        replaced_archives: false,
    },
    ModelDef {
        id: PARAKEET_TDT_ULTRA_MODEL_ID,
        name: "Parakeet TDT 0.6B Ultra (Multilingual)",
        kind: "stt",
        engine_key: Some("parakeet"),
        company: Some("NVIDIA"),
        size_bytes: 487_134_290,
        url: asr_archive!("sherpa-onnx-nemo-parakeet-tdt-0.6b-ultra-int8.tar.bz2"),
        sha256: Some("d216b71d7f628b3f2f2a20ee7ead39ff0b075984959eb4bf6ddf8dc8da737c09"),
        available: true,
        streaming: false,
        family: Family::Transducer,
        languages: PARAKEET_EU,
        replaced_archives: false,
    },
    ModelDef {
        id: PARAKEET_UNIFIED_EN_MODEL_ID,
        name: "Parakeet Unified En 0.6B",
        kind: "stt",
        engine_key: Some("parakeet"),
        company: Some("NVIDIA"),
        size_bytes: 501_350_460,
        url: asr_archive!("sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8-non-streaming.tar.bz2"),
        sha256: Some("99f63605b3a85a54c250c0869670a687b7d6598a47bf2421515e1f839a76e150"),
        available: true,
        streaming: false,
        family: Family::Transducer,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_DISTIL_LARGE_V35_MODEL_ID,
        name: "Whisper Distil Large v3.5 (en)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 528_659_059,
        url: asr_archive!("sherpa-onnx-whisper-distil-large-v3.5.tar.bz2"),
        sha256: Some("ec874c7346d24ef8063e05430ede616d66d80a410360283099d0bdf659187b1d"),
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_TURBO_MODEL_ID,
        name: "Whisper Turbo (Large v3)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 563_790_207,
        url: asr_archive!("sherpa-onnx-whisper-turbo.tar.bz2"),
        sha256: WHISPER_TURBO_SHA256,
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: WHISPER_TURBO_LANGS,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_SMALL_MODEL_ID,
        name: "Whisper Small (en)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 635_693_775,
        url: asr_archive!("sherpa-onnx-whisper-small.en.tar.bz2"),
        sha256: WHISPER_SMALL_EN_SHA256,
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: ENGLISH,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_SMALL_MULTI_MODEL_ID,
        name: "Whisper Small (Multilingual)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 639_387_718,
        url: asr_archive!("sherpa-onnx-whisper-small.tar.bz2"),
        sha256: WHISPER_SMALL_SHA256,
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: WHISPER_MULTI,
        replaced_archives: false,
    },
    ModelDef {
        id: QWEN3_ASR_MODEL_ID,
        name: "Qwen3-ASR 0.6B (int8)",
        kind: "stt",
        engine_key: Some("qwen3"),
        company: Some("Alibaba Qwen"),
        size_bytes: 878_702_423,
        url: asr_archive!("sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2"),
        sha256: Some("393f8a14e2f5fb96746aaab342997a40641001fbd5bf9592a080a8329178ee96"),
        available: true,
        streaming: false,
        family: Family::Qwen3,
        languages: QWEN3_LANGS,
        replaced_archives: false,
    },
    ModelDef {
        id: COHERE_TRANSCRIBE_MODEL_ID,
        name: "Cohere Transcribe 2B (int8)",
        kind: "stt",
        engine_key: Some("cohere"),
        company: Some("Cohere"),
        size_bytes: 1_699_791_751,
        url: asr_archive!("sherpa-onnx-cohere-transcribe-14-lang-int8-2026-04-01.tar.bz2"),
        sha256: Some("bd582588d50685a795dcd2807ab77e11361b8312d96c53884682def45ab4206d"),
        available: true,
        streaming: false,
        family: Family::Cohere,
        languages: COHERE_LANGS,
        replaced_archives: false,
    },
    // GGUF conversions by the transcribe.cpp authors, pinned to a commit of
    // each repository. Q4_K_M scores the same word error rate as Q8_0 on
    // LibriSpeech test-clean (1.59 % Nano, 1.38 % against 1.37 % the 2B).
    ModelDef {
        id: COHERE_TRANSCRIBE_2_NANO_MODEL_ID,
        name: "Cohere Transcribe 2 Nano",
        kind: "stt",
        engine_key: Some("cohere2"),
        company: Some("Cohere"),
        size_bytes: 334_728_224,
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q4_K_M.gguf",
        sha256: Some("96685bb54510d43e6cd7c729d02931a232466721cc4de3cec5d5d4f3438bcf81"),
        available: true,
        streaming: false,
        family: Family::Ggml,
        languages: COHERE_2_LANGS,
        replaced_archives: false,
    },
    ModelDef {
        id: COHERE_TRANSCRIBE_2_MODEL_ID,
        name: "Cohere Transcribe 2",
        kind: "stt",
        engine_key: Some("cohere2"),
        company: Some("Cohere"),
        size_bytes: 1_404_711_296,
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/resolve/c5ee570b152bafdede71a08da15a10526d889209/cohere-transcribe-2.0-Q4_K_M.gguf",
        sha256: Some("27ce7f9d9a69bf00353e8d69a17a4a79f070fad993a3e836ab76514589da8890"),
        available: true,
        streaming: false,
        family: Family::Ggml,
        languages: COHERE_2_LANGS,
        replaced_archives: false,
    },
    // Qwen3.5 (Apache-2.0) in Unsloth's Q4_K_M quantisation, pinned to a
    // commit of each repository.
    ModelDef {
        id: QWEN35_08B_MODEL_ID,
        name: "Qwen3.5 0.8B",
        kind: "llm",
        engine_key: None,
        company: Some("Qwen"),
        size_bytes: 532_517_120,
        url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/Qwen3.5-0.8B-Q4_K_M.gguf",
        sha256: Some("bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517"),
        available: true,
        streaming: false,
        family: Family::Llm,
        languages: NONE,
        replaced_archives: false,
    },
    ModelDef {
        id: QWEN35_2B_MODEL_ID,
        name: "Qwen3.5 2B",
        kind: "llm",
        engine_key: None,
        company: Some("Qwen"),
        size_bytes: 1_280_835_840,
        url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf",
        sha256: Some("aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223"),
        available: true,
        streaming: false,
        family: Family::Llm,
        languages: NONE,
        replaced_archives: false,
    },
    ModelDef {
        id: WHISPER_MEDIUM_MODEL_ID,
        name: "Whisper Medium (en)",
        kind: "stt",
        engine_key: Some("whisper"),
        company: Some("OpenAI"),
        size_bytes: 1_905_872_689,
        url: asr_archive!("sherpa-onnx-whisper-medium.en.tar.bz2"),
        sha256: WHISPER_MEDIUM_EN_SHA256,
        available: true,
        streaming: false,
        family: Family::Whisper,
        languages: ENGLISH,
        replaced_archives: false,
    },
];

// These archives predate GitHub's published asset digests. The values were
// computed from the release assets on 2026-12-03; `None` means not pinned.
const WHISPER_TINY_EN_SHA256: Option<&str> =
    Some("2bd6cf965c8bb3e068ef9fa2191387ee63a9dfa2a4e37582a8109641c20005dd");
const WHISPER_BASE_EN_SHA256: Option<&str> =
    Some("475bc7052ce299c007f6d5d5407ba8601f819a2867f6eecee510ed17df581542");
const WHISPER_BASE_SHA256: Option<&str> =
    Some("911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de");
const WHISPER_SMALL_EN_SHA256: Option<&str> =
    Some("0cdba2b8aaab69e04847f3427cc9709574112e67913a1a84b7fec3a8729faa9a");
const WHISPER_SMALL_SHA256: Option<&str> =
    Some("486a46afbb7ba798507190ffe02fea2dd726049af212e774537efac6afb210a6");
const WHISPER_TURBO_SHA256: Option<&str> =
    Some("b11acbbcd660b44a8e0df33724feb5aaa709cf65668f2823d59f656312544f22");
// Computed 2026-12-04.
const WHISPER_MEDIUM_EN_SHA256: Option<&str> =
    Some("73d95c169a410b5f23a79f8901374b26e0a16a09ea7f02b5e1db983f4cdfdd67");

fn model_def(id: &str) -> Option<&'static ModelDef> {
    all_models().find(|m| m.id == id)
}

/// Platform-appropriate model storage. Never panics: a machine with no
/// discernible home falls back to the temp dir rather than aborting a
/// command/background thread mid-flight.
pub fn models_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(root) = TEST_MODEL_ROOT.with(|root| root.borrow().clone()) {
        return root;
    }

    // XDG override first (Linux convention, also used by tests).
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("opendictate").join("models");
        }
    }

    #[cfg(target_os = "windows")]
    {
        // HOME is not set on stock Windows; LOCALAPPDATA is the canonical
        // location for per-user app data.
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            if !la.is_empty() {
                return PathBuf::from(la).join("opendictate").join("models");
            }
        }
        if let Ok(up) = std::env::var("USERPROFILE") {
            return PathBuf::from(up)
                .join("AppData")
                .join("Local")
                .join("opendictate")
                .join("models");
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                let mac_path = PathBuf::from(&home)
                    .join("Library")
                    .join("Application Support")
                    .join("opendictate")
                    .join("models");
                let legacy_path = PathBuf::from(&home)
                    .join(".local")
                    .join("share")
                    .join("opendictate")
                    .join("models");
                if legacy_path.exists() {
                    return legacy_path;
                }
                return mac_path;
            }
        }
    }

    // Linux and legacy setups keep ~/.local/share location — existing
    // installs already have models there and must not be orphaned.
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home)
                .join(".local/share")
                .join("opendictate")
                .join("models");
        }
    }

    log::warn!("no home directory resolvable; models fall back to temp dir");
    std::env::temp_dir().join("opendictate").join("models")
}

pub fn stt_model_dir() -> PathBuf {
    models_dir().join(DEFAULT_MODEL)
}

pub fn vad_model_path() -> PathBuf {
    models_dir().join(VAD_FILENAME)
}

pub fn model_dir_for(id: &str) -> PathBuf {
    if id == STT_MODEL_ID {
        stt_model_dir()
    } else {
        models_dir().join(id)
    }
}

fn family(id: &str) -> Option<Family> {
    model_def(id).map(|def| def.family)
}

/// The family an entry had before it moved to transcribe.cpp. An install
/// from back then stays usable on that engine, and is offered the GGUF as an
/// update where transcribe.cpp can run.
fn legacy_family(id: &str) -> Option<Family> {
    match id {
        PARAKEET_TDT_06B_MODEL_ID => Some(Family::Transducer),
        _ => None,
    }
}

/// The family of what is installed for `id`: the legacy one for an install
/// made before the entry moved, otherwise the catalog's.
fn installed_family(id: &str) -> Option<Family> {
    let current = family(id)?;
    let dir = model_dir_for(id);
    match legacy_family(id) {
        Some(legacy) if !is_family_ready_in(current, &dir) && is_family_ready_in(legacy, &dir) => {
            Some(legacy)
        }
        _ => Some(current),
    }
}

/// Whether `id` is installed from the archive it used before it moved to
/// transcribe.cpp.
fn is_legacy_install(id: &str) -> bool {
    legacy_family(id).is_some() && installed_family(id) != family(id)
}

pub fn is_whisper_model(id: &str) -> bool {
    family(id) == Some(Family::Whisper)
}

pub fn caption_model_dir() -> PathBuf {
    models_dir().join(CAPTION_MODEL_ID)
}

pub fn is_caption_model_ready() -> bool {
    is_model_installed(CAPTION_MODEL_ID)
}

/// Only speech models have an engine key. Helpers and polish models cannot
/// be selected for dictation or reprocessing.
pub fn speech_engine_key(id: &str) -> Option<&'static str> {
    model_def(id).filter(|def| def.kind == "stt")?.engine_key
}

/// Selectable models decoded by the online (streaming) recognizer.
pub fn is_streaming_model(id: &str) -> bool {
    model_def(id).is_some_and(|def| def.streaming)
}

pub fn is_transducer_model(id: &str) -> bool {
    family(id) == Some(Family::Transducer)
}

pub fn is_omnilingual_model(id: &str) -> bool {
    family(id) == Some(Family::Omnilingual)
}

/// A language model for the built-in AI polish.
pub fn is_language_model(id: &str) -> bool {
    family(id) == Some(Family::Llm)
}

pub fn is_cohere_model(id: &str) -> bool {
    family(id) == Some(Family::Cohere)
}

/// The offline engine that decodes `id`. Streaming, caption, KWS and VAD
/// entries have none. Unknown ids get the default Parakeet CTC engine, which
/// is what the app has always done for them.
pub fn engine_kind(id: &str) -> ModelKind {
    match installed_family(id) {
        Some(Family::Whisper) => ModelKind::Whisper,
        Some(Family::Transducer) => ModelKind::NemoTransducer,
        Some(Family::Omnilingual) => ModelKind::OmnilingualCtc,
        Some(Family::Cohere) => ModelKind::CohereTranscribe,
        Some(Family::Canary) => ModelKind::Canary,
        Some(Family::Qwen3) => ModelKind::Qwen3Asr,
        Some(Family::Moonshine) => ModelKind::Moonshine,
        Some(Family::SenseVoice) => ModelKind::SenseVoice,
        Some(Family::TinyAsr) => ModelKind::TinyAsr,
        Some(Family::Ggml) => ModelKind::Ggml,
        _ => ModelKind::NemoCtc,
    }
}

/// The language to hand the engine for `id`, given the Language setting.
/// English-only models always get "en" (a Whisper-style multilingual
/// tokenizer would otherwise translate or garble), models that cannot take a
/// language get "auto", and the rest get the setting if they list it. A code
/// carried over from another model must never reach the engine: sherpa-onnx
/// exits the process on a language Whisper does not know.
pub fn effective_language(id: &str, setting: &str) -> String {
    let Some(def) = model_def(id) else {
        return setting.to_string();
    };
    let setting = setting.trim();
    if def.languages.codes == ["en"] {
        return "en".to_string();
    }
    if !def.languages.forced || !def.languages.codes.contains(&setting) {
        return "auto".to_string();
    }
    setting.to_string()
}

/// Language tag for a multilingual streaming model's session, `None` to let
/// it detect (or for a model with no language prompt).
pub fn streaming_language(id: &str, setting: &str) -> Option<String> {
    let def = model_def(id)?;
    let setting = setting.trim();
    ((def.streaming || def.family == Family::TinyAsr)
        && def.languages.forced
        && !setting.is_empty()
        && setting != "auto"
        && def.languages.codes.contains(&setting))
    .then(|| setting.to_string())
}

fn valid_file_size(path: &Path, min_bytes: u64) -> Option<u64> {
    let metadata = std::fs::metadata(path).ok()?;
    (metadata.is_file() && metadata.len() >= min_bytes).then_some(metadata.len())
}

fn is_safe_relative_filename(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// Scans an ONNX protobuf file for `TensorProto.external_data` `location` entries
/// (`StringStringEntryProto { key: "location", value: "<filename>" }`) using a
/// bounded streaming buffer so large models do not allocate hundreds of MB.
pub(crate) fn onnx_external_data_files(onnx_path: &Path) -> std::io::Result<Vec<String>> {
    scan_onnx_external_data(File::open(onnx_path)?, EXTERNAL_DATA_SCAN_CHUNK)
}

const EXTERNAL_DATA_SCAN_CHUNK: usize = 256 * 1024;
const EXTERNAL_DATA_MARKER: &[u8] = b"\x0a\x08location\x12";
/// Longest location record the scanner accepts: marker, a two-byte varint and
/// a 256-byte name. Every match that starts before the last `OVERLAP` bytes of
/// the buffer is therefore complete, and the rest is carried to the next read.
const EXTERNAL_DATA_SCAN_OVERLAP: usize = 512;

fn scan_onnx_external_data(
    mut reader: impl Read,
    chunk_size: usize,
) -> std::io::Result<Vec<String>> {
    const OVERLAP: usize = EXTERNAL_DATA_SCAN_OVERLAP;
    let finder = memchr::memmem::Finder::new(EXTERNAL_DATA_MARKER);
    let mut buf = vec![0u8; chunk_size + OVERLAP];
    let mut carry = 0usize;
    let mut locations = Vec::new();
    let mut seen = HashSet::new();

    loop {
        // A short read is not the end of the file: only `0` is.
        let n = match reader.read(&mut buf[carry..carry + chunk_size]) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let eof = n == 0;
        let total = carry + n;
        let data = &buf[..total];
        // Matches starting in the carried tail are handled on the next pass,
        // when the bytes after them have arrived. At EOF everything is final.
        let limit = if eof {
            total
        } else {
            total.saturating_sub(OVERLAP)
        };

        for start in finder.find_iter(data) {
            if start >= limit {
                break;
            }
            let mut pos = start + EXTERNAL_DATA_MARKER.len();
            // Protobuf base-128 varint length; names longer than 256 bytes
            // are not filenames this app accepts.
            let mut str_len = 0usize;
            let mut shift = 0u32;
            let mut valid_varint = false;
            while pos < total && shift < 21 {
                let byte = data[pos];
                pos += 1;
                str_len |= ((byte & 0x7f) as usize) << shift;
                if byte & 0x80 == 0 {
                    valid_varint = true;
                    break;
                }
                shift += 7;
            }
            if valid_varint && (1..=256).contains(&str_len) && pos + str_len <= total {
                if let Ok(name) = std::str::from_utf8(&data[pos..pos + str_len]) {
                    if is_safe_relative_filename(name) && seen.insert(name.to_string()) {
                        locations.push(name.to_string());
                    }
                }
            }
        }

        if eof {
            break;
        }
        carry = total - limit;
        buf.copy_within(limit..total, 0);
    }

    Ok(locations)
}

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct ModelFileIdentity {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: (u64, u64, i64, i64),
}

impl ModelFileIdentity {
    fn read(path: &Path) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok()?,
            created: meta.created().ok(),
            #[cfg(unix)]
            inode: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }
}

/// Changes when any model file is replaced or edited, without reading weights.
pub(crate) fn model_file_fingerprint(dir: &Path) -> std::io::Result<u64> {
    let mut files = std::fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    files.sort();
    let mut hash = DefaultHasher::new();
    dir.hash(&mut hash);
    for file in files {
        file.file_name().hash(&mut hash);
        ModelFileIdentity::read(&file).hash(&mut hash);
    }
    Ok(hash.finish())
}

type ExternalDataCache = HashMap<PathBuf, (ModelFileIdentity, Vec<String>)>;
static EXTERNAL_DATA_CACHE: OnceLock<Mutex<ExternalDataCache>> = OnceLock::new();

fn cached_onnx_external_data_files(onnx_path: &Path) -> Option<Vec<String>> {
    let Some(identity) = ModelFileIdentity::read(onnx_path) else {
        return onnx_external_data_files(onnx_path).ok();
    };
    let cache = EXTERNAL_DATA_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((cached, refs)) = guard.get(onnx_path) {
            if *cached == identity {
                return Some(refs.clone());
            }
        }
    }

    // Keep cache records outside the installed model, where an archive
    // cannot supply them. Version the format alongside the scanner.
    let root = models_dir();
    let cache_path = onnx_path.strip_prefix(&root).ok().and_then(|relative| {
        let model = relative.components().next()?.as_os_str().to_str()?;
        if model != DEFAULT_MODEL {
            model_def(model)?;
        }
        let mut hash = DefaultHasher::new();
        relative.hash(&mut hash);
        Some(
            root.join(".onnx-external-v1")
                .join(format!("{:016x}.json", hash.finish())),
        )
    });
    let persisted = cache_path.as_ref().and_then(|path| {
        let file = File::open(path).ok()?;
        let (key, cached, refs): (PathBuf, ModelFileIdentity, Vec<String>) =
            serde_json::from_reader(file.take(1024 * 1024)).ok()?;
        (key == onnx_path
            && cached == identity
            && refs.iter().all(|s| is_safe_relative_filename(s)))
        .then_some(refs)
    });
    let refs = match persisted {
        Some(refs) => refs,
        None => {
            let refs = onnx_external_data_files(onnx_path).ok()?;
            if ModelFileIdentity::read(onnx_path).as_ref() != Some(&identity) {
                return Some(refs);
            }
            if let Some(path) = cache_path.as_ref() {
                let _ = save_external_data_cache(path, onnx_path, &identity, &refs);
            }
            refs
        }
    };
    if let Ok(mut guard) = cache.lock() {
        guard.insert(onnx_path.to_path_buf(), (identity, refs.clone()));
    }
    Some(refs)
}

fn save_external_data_cache(
    path: &Path,
    onnx_path: &Path,
    identity: &ModelFileIdentity,
    refs: &[String],
) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().expect("cache directory"))?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let file = File::options().write(true).create_new(true).open(&temp)?;
    let result = serde_json::to_writer(file, &(onnx_path, identity, refs))
        .map_err(std::io::Error::other)
        .and_then(|()| std::fs::rename(&temp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

/// Returns the first missing or empty external ONNX data filename referenced by
/// `onnx_path`, or `None` when all referenced external weights are present.
pub(crate) fn missing_onnx_external_data(onnx_path: &Path) -> Option<String> {
    let dir = onnx_path.parent()?;
    cached_onnx_external_data_files(onnx_path)?
        .into_iter()
        .find(|rel_name| valid_file_size(&dir.join(rel_name), 1).is_none())
}

/// The model file whose name contains `needle`, at least `min` bytes,
/// preferring `<needle>.int8.onnx`/`<needle>.onnx` and then int8 builds.
pub(crate) fn find_part(
    dir: &Path,
    needle: &str,
    extensions: &[&str],
    min: u64,
) -> Option<PathBuf> {
    for ext in extensions {
        for name in [format!("{needle}.int8{ext}"), format!("{needle}{ext}")] {
            let candidate = dir.join(name);
            if valid_file_size(&candidate, min).is_some() {
                return Some(candidate);
            }
        }
    }
    let mut hits: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let lower = n.to_lowercase();
                extensions.iter().any(|ext| lower.ends_with(ext))
                    && lower.contains(needle)
                    && valid_file_size(p, min).is_some()
            })
        })
        .collect();
    hits.sort_by_key(|p| {
        (
            !p.to_string_lossy().to_lowercase().contains(".int8."),
            p.clone(),
        )
    });
    hits.into_iter().next()
}

fn has_tokens_file(dir: &Path) -> bool {
    valid_file_size(&dir.join("tokens.txt"), TOKENS_MIN_BYTES).is_some()
        || std::fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                let n = e.file_name().to_string_lossy().to_lowercase();
                n.contains("tokens")
                    && n.ends_with(".txt")
                    && valid_file_size(&e.path(), TOKENS_MIN_BYTES).is_some()
            })
        })
}

/// Every ONNX file found is complete (no missing external weights).
fn external_data_complete(parts: &[&Path]) -> bool {
    parts
        .iter()
        .all(|part| missing_onnx_external_data(part).is_none())
}

pub(crate) fn nemo_ctc_model_file(dir: &Path) -> Option<PathBuf> {
    for name in ["model.int8.onnx", "model.onnx"] {
        let candidate = dir.join(name);
        if valid_file_size(&candidate, MODEL_MIN_BYTES).is_some() {
            return Some(candidate);
        }
    }
    None
}

fn is_nemo_ctc_ready_in(dir: &Path) -> bool {
    nemo_ctc_model_file(dir).is_some_and(|m| external_data_complete(&[&m]))
        && valid_file_size(&dir.join("tokens.txt"), TOKENS_MIN_BYTES).is_some()
}

fn is_whisper_ready_in(dir: &Path) -> bool {
    let encoder = find_part(dir, "encoder", &[".onnx"], WHISPER_PART_MIN_BYTES);
    let decoder = find_part(dir, "decoder", &[".onnx"], WHISPER_PART_MIN_BYTES);
    match (encoder, decoder) {
        (Some(encoder), Some(decoder)) => {
            external_data_complete(&[&encoder, &decoder]) && has_tokens_file(dir)
        }
        _ => false,
    }
}

fn is_transducer_ready_in(dir: &Path) -> bool {
    let encoder = dir.join("encoder.onnx");
    valid_file_size(&encoder, MODEL_MIN_BYTES).is_some()
        && valid_file_size(&dir.join("decoder.onnx"), STREAMING_PART_MIN_BYTES).is_some()
        && valid_file_size(&dir.join("joiner.onnx"), STREAMING_PART_MIN_BYTES).is_some()
        && valid_file_size(&dir.join("tokens.txt"), TOKENS_MIN_BYTES).is_some()
        && external_data_complete(&[&encoder])
}

fn is_caption_ready_in(dir: &Path) -> bool {
    valid_file_size(&dir.join("encoder.onnx"), STREAMING_PART_MIN_BYTES).is_some()
        && valid_file_size(&dir.join("decoder.onnx"), STREAMING_PART_MIN_BYTES).is_some()
        && valid_file_size(&dir.join("joiner.onnx"), STREAMING_PART_MIN_BYTES).is_some()
        && valid_file_size(&dir.join("tokens.txt"), TOKENS_MIN_BYTES).is_some()
}

/// Encoder-decoder models (Cohere, Canary): `encoder*.onnx`, `decoder*.onnx`
/// with their external weights, and a tokens file.
fn is_encoder_decoder_ready_in(dir: &Path) -> bool {
    let encoder = find_part(dir, "encoder", &[".onnx"], MODEL_MIN_BYTES);
    let decoder = find_part(dir, "decoder", &[".onnx"], MODEL_MIN_BYTES);
    match (encoder, decoder) {
        (Some(encoder), Some(decoder)) => {
            external_data_complete(&[&encoder, &decoder]) && has_tokens_file(dir)
        }
        _ => false,
    }
}

fn is_qwen3_ready_in(dir: &Path) -> bool {
    let parts = [
        find_part(dir, "conv_frontend", &[".onnx"], STREAMING_PART_MIN_BYTES),
        find_part(dir, "encoder", &[".onnx"], MODEL_MIN_BYTES),
        find_part(dir, "decoder", &[".onnx"], MODEL_MIN_BYTES),
    ];
    let tokenizer = dir.join("tokenizer");
    let tokenizer_ok = std::fs::read_dir(&tokenizer).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.path().is_file() && valid_file_size(&e.path(), 1).is_some())
    });
    tokenizer_ok
        && parts.iter().all(Option::is_some)
        && external_data_complete(
            &parts
                .iter()
                .flatten()
                .map(PathBuf::as_path)
                .collect::<Vec<_>>(),
        )
}

fn is_moonshine_ready_in(dir: &Path) -> bool {
    find_part(dir, "encoder", &[".ort", ".onnx"], STREAMING_PART_MIN_BYTES).is_some()
        && find_part(dir, "decoder", &[".ort", ".onnx"], STREAMING_PART_MIN_BYTES).is_some()
        && valid_file_size(&dir.join("tokens.txt"), TOKENS_MIN_BYTES).is_some()
}

/// A GGUF file starts with the bytes `GGUF`.
fn is_gguf_ready_in(dir: &Path) -> bool {
    let path = super::ggml::model_path(dir);
    valid_file_size(&path, MODEL_MIN_BYTES).is_some()
        && std::fs::File::open(&path)
            .and_then(|mut file| {
                let mut magic = [0u8; 4];
                file.read_exact(&mut magic).map(|()| magic)
            })
            .is_ok_and(|magic| &magic == b"GGUF")
}

pub fn is_omnilingual_ready(id: &str) -> bool {
    is_nemo_ctc_ready_in(&model_dir_for(id))
}

pub fn is_cohere_ready(id: &str) -> bool {
    is_encoder_decoder_ready_in(&model_dir_for(id))
}

/// Whether `dir` holds a usable install of catalog entry `id`. Installs are
/// checked in their staging directory before they replace the live one.
fn is_model_ready_in(id: &str, dir: &Path) -> bool {
    let Some(family) = family(id) else {
        return false;
    };
    is_family_ready_in(family, dir)
        || legacy_family(id).is_some_and(|legacy| is_family_ready_in(legacy, dir))
}

fn is_family_ready_in(family: Family, dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    match family {
        Family::DefaultCtc | Family::Omnilingual | Family::StreamingCtc => {
            is_nemo_ctc_ready_in(dir)
        }
        Family::SenseVoice => is_nemo_ctc_ready_in(dir),
        Family::Transducer | Family::StreamingTransducer => is_transducer_ready_in(dir),
        Family::Caption => is_caption_ready_in(dir),
        Family::Kws => {
            valid_tokens_file(&dir.join("tokens.txt"))
                && KWS_PART_NAMES
                    .iter()
                    .all(|part| kws_model_file(dir, part).is_some())
        }
        Family::Whisper => is_whisper_ready_in(dir),
        Family::Cohere | Family::Canary => is_encoder_decoder_ready_in(dir),
        Family::Qwen3 => is_qwen3_ready_in(dir),
        Family::Moonshine => is_moonshine_ready_in(dir),
        Family::TinyAsr => tiny_ready(dir),
        Family::Ggml => is_gguf_ready_in(dir),
        // The GGUF model stays installed even if the shared llama-server
        // runtime is missing; outdated/ensure handle the runtime separately.
        Family::Llm => is_gguf_ready_in(dir),
        Family::Vad => false,
    }
}

pub fn kws_model_dir() -> PathBuf {
    models_dir().join(KWS_MODEL_ID)
}

/// The transducer parts a keyword spotter needs. A file whose name mentions
/// more than one of them is ambiguous and must not be selected for either.
const KWS_PART_NAMES: [&str; 3] = ["encoder", "decoder", "joiner"];

pub(crate) fn kws_model_file(dir: &Path, needle: &str) -> Option<PathBuf> {
    let mut exact: Vec<PathBuf> = Vec::new();
    let mut partial: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = name.to_lowercase();
        if !name.ends_with(".onnx") || valid_file_size(&path, STREAMING_PART_MIN_BYTES).is_none() {
            continue;
        }
        if name == format!("{needle}.onnx") {
            exact.push(path);
        } else if name.contains(needle)
            && !KWS_PART_NAMES
                .iter()
                .any(|other| *other != needle && name.contains(other))
        {
            partial.push(path);
        }
    }
    let by_preference = |mut paths: Vec<PathBuf>| {
        paths.sort_by_key(|path| {
            (
                !path.to_string_lossy().to_lowercase().contains(".int8."),
                path.clone(),
            )
        });
        paths.into_iter().next()
    };
    // The canonical `<part>.onnx` name always wins over a substring match.
    by_preference(exact).or_else(|| by_preference(partial))
}

pub(crate) fn valid_tokens_file(path: &Path) -> bool {
    valid_file_size(path, TOKENS_MIN_BYTES).is_some()
}

pub fn is_kws_ready() -> bool {
    let dir = kws_model_dir();
    valid_tokens_file(&dir.join("tokens.txt"))
        && ["encoder", "decoder", "joiner"]
            .iter()
            .all(|part| kws_model_file(&dir, part).is_some())
}

pub fn is_vad_ready() -> bool {
    valid_file_size(&vad_model_path(), VAD_MIN_BYTES).is_some()
}

pub fn is_stt_model_ready() -> bool {
    all_models().any(|m| m.kind == "stt" && is_model_installed(m.id))
}

pub fn is_model_installed(id: &str) -> bool {
    match id {
        VAD_MODEL_ID => is_vad_ready(),
        _ => is_model_ready_in(id, &model_dir_for(id)),
    }
}

/// The archive file name a catalog URL points at.
fn archive_name(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

/// Installed, but from an archive the catalog has since replaced. Downloading
/// the model again installs the new archive in place of the old one.
pub fn is_model_outdated(id: &str) -> bool {
    let Some(def) = model_def(id) else {
        return false;
    };
    model_outdated(def, is_model_installed(id))
}

fn model_outdated(def: &ModelDef, installed: bool) -> bool {
    if def.family == Family::Vad || !installed {
        return false;
    }
    if def.family == Family::Llm && !crate::llm::is_runtime_ready() {
        // Offer an update that installs only the missing runtime.
        return true;
    }
    source_outdated(def)
}

/// Whether the installed files (if any) came from an older archive/digest.
fn source_outdated(def: &ModelDef) -> bool {
    let id = def.id;
    if is_legacy_install(id) {
        // The GGUF replaces it, except on a processor transcribe.cpp cannot
        // run on: there the old install is the only one that works.
        return super::ggml::cpu_supported();
    }
    match std::fs::read_to_string(model_dir_for(id).join(SOURCE_MARKER)) {
        Ok(source) => {
            let source = source.trim();
            // New markers store the full URL so a pinned revision or digest
            // change with the same file name is noticed. Old markers stored
            // only the archive file name; keep accepting those.
            source != def.url
                && source != archive_name(def.url)
                && !(id == STT_MODEL_ID
                    && (source == PARAKEET_ARCHIVE || source == archive_name(PARAKEET_ARCHIVE)))
        }
        // Installed before markers existed: only entries whose archive
        // changed since then are out of date.
        Err(_) => def.replaced_archives,
    }
}

fn dir_size(path: &Path, out: &mut u64) {
    if let Ok(rd) = std::fs::read_dir(path) {
        for entry in rd.flatten() {
            let p = entry.path();
            // Never follow links: an archive may contain a link that points
            // outside the model directory.
            match std::fs::symlink_metadata(&p) {
                Ok(meta) if meta.is_dir() => dir_size(&p, out),
                Ok(meta) if meta.is_file() => {
                    if let Ok(meta) = std::fs::metadata(&p) {
                        *out += meta.len();
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn model_disk_bytes(id: &str) -> u64 {
    if model_def(id).is_none() {
        return 0;
    }
    let path = if id == VAD_MODEL_ID {
        vad_model_path()
    } else {
        model_dir_for(id)
    };
    if path.is_file() {
        valid_file_size(&path, 0).unwrap_or(0)
    } else if path.is_dir() {
        let mut total = 0u64;
        dir_size(&path, &mut total);
        total
    } else {
        0
    }
}

pub fn catalog() -> Vec<ModelInfo> {
    all_models()
        .map(|def| model_info(def, model_disk_bytes(def.id)))
        .collect()
}

/// Selected model metadata for the Home screen. Disk usage is only needed in the full catalog.
pub fn selected_model_info(id: &str) -> Option<ModelInfo> {
    model_def(id).map(|def| model_info(def, 0))
}

fn model_info(def: &ModelDef, disk_bytes: u64) -> ModelInfo {
    let installed = is_model_installed(def.id);
    ModelInfo {
        id: def.id.to_string(),
        name: def.name.to_string(),
        kind: def.kind.to_string(),
        engine_key: def.engine_key.map(|s| s.to_string()),
        company: def.company.map(|s| s.to_string()),
        size_bytes: download_size(def),
        disk_bytes,
        installed,
        // transcribe.cpp requires specific x86 CPU features (see `ggml::cpu_supported`),
        // and llama.cpp publishes servers for some platforms only.
        available: def.available
            && match def.family {
                Family::Ggml => super::ggml::cpu_supported() || is_legacy_install(def.id),
                Family::Llm => crate::llm::runtime_supported(),
                _ => true,
            },
        streaming: def.streaming,
        languages: def.languages.codes.iter().map(|c| c.to_string()).collect(),
        language_auto: def.languages.auto,
        language_forced: def.languages.forced,
        outdated: model_outdated(def, installed),
    }
}

/// Copies `src` to `dst` without ever writing through a link that already
/// exists at the destination. A planted symlink would otherwise turn the
/// install into an arbitrary-file overwrite.
fn copy_model_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    // `remove_file` unlinks the destination itself and never follows it.
    let _ = std::fs::remove_file(dst);
    let mut input = std::fs::File::open(src)?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)?;
    std::io::copy(&mut input, &mut output)?;
    Ok(())
}

/// How long a download may go without receiving a byte before the attempt is
/// abandoned (and resumed). GitHub's CDN stalls for several seconds at times;
/// 5 s restarted large downloads that would have recovered.
pub(crate) const DOWNLOAD_INACTIVITY: std::time::Duration = std::time::Duration::from_secs(30);
/// Attempts per download; later attempts resume with an HTTP Range request.
const DOWNLOAD_ATTEMPTS: usize = 4;
#[cfg(not(test))]
const DOWNLOAD_BACKOFF_MS: [u64; DOWNLOAD_ATTEMPTS - 1] = [1_000, 3_000, 8_000];
#[cfg(test)]
const DOWNLOAD_BACKOFF_MS: [u64; DOWNLOAD_ATTEMPTS - 1] = [10, 20, 40];

/// What a finished download must match.
#[derive(Clone, Copy)]
pub(crate) struct Expected<'a> {
    pub sha256: &'a str,
    pub size: u64,
}

pub(crate) fn cancelled_error() -> CoreError {
    CoreError::Download("download cancelled by user".to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn download_to(url: &str, dest: &Path) -> Result<()> {
    download_to_with_progress(url, dest, &mut |_, _| {})
}

pub fn download_to_with_progress(
    url: &str,
    dest: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    download_to_with_progress_cancel(url, dest, on_progress, &|| false)
}

pub fn download_to_with_progress_cancel(
    url: &str,
    dest: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    download_with_timeout(url, dest, on_progress, is_cancelled, DOWNLOAD_INACTIVITY)
}

fn download_with_timeout(
    url: &str,
    dest: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    is_cancelled: &dyn Fn() -> bool,
    inactivity: std::time::Duration,
) -> Result<()> {
    download_verified(url, dest, None, on_progress, is_cancelled, inactivity)
}

/// One attempt failed in a way another attempt may fix.
enum AttemptError {
    Retry(CoreError),
    Fatal(CoreError),
}

/// Parses `Content-Range: bytes <start>-<end>/<total>` into (start, total).
fn parse_content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let start = range.split_once('-')?.0.trim().parse().ok()?;
    Some((start, total.trim().parse().ok()))
}

/// Downloads `url` to `dest` through `<dest>.part`, retrying with backoff and
/// resuming with HTTP Range after a dropped connection or a stall. With
/// `expected`, the size and SHA-256 must match before `dest` is written.
pub(crate) fn download_verified(
    url: &str,
    dest: &Path,
    expected: Option<Expected<'_>>,
    on_progress: &mut dyn FnMut(u64, u64),
    is_cancelled: &dyn Fn() -> bool,
    inactivity: std::time::Duration,
) -> Result<()> {
    use sha2::Digest;
    if is_cancelled() {
        return Err(cancelled_error());
    }
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(CoreError::Io)?;
        }
    }
    let part_name = match dest.file_name() {
        Some(name) => format!("{}.part", name.to_string_lossy()),
        None => "download.part".to_string(),
    };
    let part_path = dest.with_file_name(part_name);
    // O_EXCL: never follow a link planted at the part path. A stale part file
    // from an earlier attempt is removed and the exclusive open is retried.
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&part_path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(&part_path)?;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part_path)?
        }
        Err(error) => return Err(error.into()),
    };

    let user_agent = concat!(
        "OpenDictate/",
        env!("CARGO_PKG_VERSION"),
        " (Desktop; Tauri)"
    );
    let mut hasher = sha2::Sha256::new();
    let mut received = 0u64;
    let mut total = expected.map_or(0, |e| e.size);
    let mut announced = false;

    let mut attempt_once = |file: &mut File,
                            hasher: &mut sha2::Sha256,
                            received: &mut u64,
                            total: &mut u64|
     -> std::result::Result<(), AttemptError> {
        let (agent, body_started) = super::download::agent_with_inactivity_timeout(inactivity);
        let mut request = agent.get(url).header("User-Agent", user_agent);
        if *received > 0 {
            request = request.header("Range", &format!("bytes={received}-"));
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(_) if is_cancelled() => return Err(AttemptError::Fatal(cancelled_error())),
            // 416: the range starts at or past the end; start over.
            Err(ureq::Error::StatusCode(416)) if *received > 0 => {
                file.set_len(0)
                    .and_then(|_| {
                        use std::io::Seek;
                        file.seek(std::io::SeekFrom::Start(0)).map(|_| ())
                    })
                    .map_err(|e| AttemptError::Fatal(e.into()))?;
                *hasher = sha2::Sha256::new();
                *received = 0;
                return Err(AttemptError::Retry(CoreError::Download(format!(
                    "{url} rejected the resume range"
                ))));
            }
            Err(ureq::Error::StatusCode(code))
                if (400..500).contains(&code) && code != 408 && code != 429 =>
            {
                return Err(AttemptError::Fatal(CoreError::Download(format!(
                    "failed to fetch {url}: HTTP {code}"
                ))));
            }
            Err(e) => {
                return Err(AttemptError::Retry(CoreError::Download(format!(
                    "failed to fetch {url}: {e}"
                ))))
            }
        };
        body_started.store(true, std::sync::atomic::Ordering::Relaxed);
        if is_cancelled() {
            return Err(AttemptError::Fatal(cancelled_error()));
        }

        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let content_length = header("content-length").and_then(|s| s.parse::<u64>().ok());
        if response.status().as_u16() == 206 {
            match header("content-range")
                .as_deref()
                .and_then(parse_content_range)
            {
                Some((start, size)) if start == *received => {
                    if let Some(size) = size {
                        *total = size;
                    }
                }
                _ => {
                    return Err(AttemptError::Fatal(CoreError::Download(format!(
                        "{url} answered a resume with the wrong range"
                    ))))
                }
            }
        } else {
            // A full response: the server ignored the Range header (or this is
            // the first attempt). Start the file over.
            if *received > 0 {
                use std::io::Seek;
                file.set_len(0)
                    .and_then(|_| file.seek(std::io::SeekFrom::Start(0)).map(|_| ()))
                    .map_err(|e| AttemptError::Fatal(e.into()))?;
                *hasher = sha2::Sha256::new();
                *received = 0;
            }
            if let Some(length) = content_length {
                *total = length;
            }
        }

        if !announced {
            // Emit progress right away so the UI progress bar appears.
            on_progress(*received, *total);
            announced = true;
        }
        if is_cancelled() {
            return Err(AttemptError::Fatal(cancelled_error()));
        }

        let mut body = response.into_body().into_reader();
        let mut chunk = vec![0u8; 64 * 1024];
        let mut last_progress_emit = std::time::Instant::now();
        let mut last_emitted_bytes = *received;
        let mut last_logged = *received / (64 * 1024 * 1024);
        loop {
            if is_cancelled() {
                return Err(AttemptError::Fatal(cancelled_error()));
            }
            let n = match std::io::Read::read(&mut body, &mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) if is_cancelled() => return Err(AttemptError::Fatal(cancelled_error())),
                Err(e) => return Err(AttemptError::Retry(CoreError::Io(e))),
            };
            file.write_all(&chunk[..n])
                .map_err(|e| AttemptError::Fatal(e.into()))?;
            hasher.update(&chunk[..n]);
            *received += n as u64;

            if last_progress_emit.elapsed().as_millis() >= 50
                || *received - last_emitted_bytes >= 256 * 1024
                || (*total > 0 && *received >= *total)
            {
                on_progress(*received, *total);
                last_progress_emit = std::time::Instant::now();
                last_emitted_bytes = *received;
            }
            if *received / (64 * 1024 * 1024) != last_logged {
                last_logged = *received / (64 * 1024 * 1024);
                log::info!("downloaded {} bytes -> {}", *received, dest.display());
            }
        }
        if *total > 0 && *received < *total {
            return Err(AttemptError::Retry(CoreError::Download(format!(
                "connection closed after {} of {} bytes",
                *received, *total
            ))));
        }
        Ok(())
    };

    let mut outcome = Err(CoreError::Download(format!("failed to fetch {url}")));
    for attempt in 0..DOWNLOAD_ATTEMPTS {
        match attempt_once(&mut file, &mut hasher, &mut received, &mut total) {
            Ok(()) => {
                outcome = Ok(());
                break;
            }
            Err(AttemptError::Fatal(error)) => {
                outcome = Err(error);
                break;
            }
            Err(AttemptError::Retry(error)) => {
                log::warn!(
                    "download attempt {} of {DOWNLOAD_ATTEMPTS} for {url} failed at {received} bytes: {error}",
                    attempt + 1
                );
                outcome = Err(error);
                let Some(backoff) = DOWNLOAD_BACKOFF_MS.get(attempt) else {
                    break;
                };
                let until = std::time::Instant::now() + std::time::Duration::from_millis(*backoff);
                while std::time::Instant::now() < until {
                    if is_cancelled() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                if is_cancelled() {
                    outcome = Err(cancelled_error());
                    break;
                }
            }
        }
    }
    let outcome = outcome.and_then(|()| file.flush().map_err(CoreError::Io));
    drop(file);
    let outcome = outcome.and_then(|()| {
        if is_cancelled() {
            return Err(cancelled_error());
        }
        if let Some(expected) = expected {
            if received != expected.size {
                return Err(CoreError::Download(format!(
                    "{url}: expected {} bytes, received {received}",
                    expected.size
                )));
            }
            let actual = hex(&hasher.clone().finalize());
            if !actual.eq_ignore_ascii_case(expected.sha256) {
                return Err(CoreError::Download(format!(
                    "{url}: SHA-256 mismatch (expected {}, got {actual})",
                    expected.sha256
                )));
            }
        }
        Ok(())
    });
    if let Err(error) = outcome {
        let _ = std::fs::remove_file(&part_path);
        return Err(error);
    }

    on_progress(received, total);

    if let Err(e) = std::fs::rename(&part_path, dest) {
        log::warn!(
            "rename {} to {} failed ({e}), falling back to copy",
            part_path.display(),
            dest.display()
        );
        if let Err(copy_err) = copy_model_file(&part_path, dest) {
            let _ = std::fs::remove_file(&part_path);
            return Err(CoreError::Io(copy_err));
        }
        let _ = std::fs::remove_file(&part_path);
    }

    log::info!("downloaded {received} bytes -> {}", dest.display());
    Ok(())
}

pub(crate) fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            // Never follow links: an archive may contain a link that points
            // outside the extraction root, and the install selectors must
            // only ever see regular files inside it.
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() => collect_files(&path, out),
                Ok(meta) if meta.is_file() => out.push(path),
                _ => {}
            }
        }
    }
}

fn extract_archive(
    archive_path: &Path,
    dest: &Path,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    if is_cancelled() {
        return Err(CoreError::Download(
            "download cancelled by user".to_string(),
        ));
    }
    std::fs::create_dir_all(dest).map_err(CoreError::Io)?;
    let file = File::open(archive_path).map_err(CoreError::Io)?;
    let mut archive = Archive::new(BzDecoder::new(file));
    let entries = archive.entries().map_err(|e| {
        CoreError::Download(format!(
            "failed to read archive entries {}: {e}",
            archive_path.display()
        ))
    })?;
    for entry in entries {
        if is_cancelled() {
            return Err(CoreError::Download(
                "download cancelled by user".to_string(),
            ));
        }
        let mut entry = entry.map_err(|e| {
            CoreError::Download(format!("corrupt entry in {}: {e}", archive_path.display()))
        })?;
        // Never materialise archive-controlled links. `unpack_in` validates the
        // entry path but not the link target, so a symlink entry could point
        // outside the extraction root and the post-extraction walkers would
        // follow it.
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            log::warn!(
                "skipping link entry in {}: {}",
                archive_path.display(),
                entry
                    .path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "<unknown>".to_string())
            );
            continue;
        }
        entry.unpack_in(dest).map_err(|e| {
            CoreError::Download(format!("failed to unpack entry in {}: {e}", dest.display()))
        })?;
    }
    if is_cancelled() {
        return Err(CoreError::Download(
            "download cancelled by user".to_string(),
        ));
    }
    Ok(())
}

fn clean_after(archive_path: &Path, extract_dir: &Path) {
    let _ = std::fs::remove_file(archive_path);
    let _ = std::fs::remove_dir_all(extract_dir);
}

/// Where an install is assembled before it replaces the live directory.
fn staging_dir_for(id: &str) -> PathBuf {
    let dir = model_dir_for(id);
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| id.to_string());
    dir.with_file_name(format!("{name}.staging"))
}

/// The previous install, kept only while the new one is renamed into place.
fn retired_dir_for(id: &str) -> PathBuf {
    let dir = model_dir_for(id);
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| id.to_string());
    dir.with_file_name(format!("{name}.old"))
}

fn archive_path_for(id: &str) -> PathBuf {
    if id == STT_MODEL_ID {
        models_dir().join(format!("{DEFAULT_MODEL}.tar.bz2"))
    } else {
        models_dir().join(format!("{id}.tar.bz2"))
    }
}

fn extract_dir_for(id: &str) -> PathBuf {
    if id == STT_MODEL_ID {
        models_dir().join(".extract")
    } else {
        models_dir().join(format!(".extract-{id}"))
    }
}

/// Everything an install of `id` may leave behind besides the model itself:
/// the archive, its `.part`, the extraction, staging and retired dirs.
fn install_artifacts(id: &str) -> Vec<PathBuf> {
    if id == VAD_MODEL_ID {
        return vec![models_dir().join(format!("{VAD_FILENAME}.part"))];
    }
    let archive = archive_path_for(id);
    let part = archive.with_file_name(format!(
        "{}.part",
        archive.file_name().unwrap_or_default().to_string_lossy()
    ));
    vec![
        archive,
        part,
        extract_dir_for(id),
        staging_dir_for(id),
        retired_dir_for(id),
    ]
}

/// Removes leftovers of an interrupted install. Never follows links: a
/// planted link is unlinked, not traversed.
fn clean_install_artifacts(id: &str) {
    for path in install_artifacts(id) {
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {
                let _ = std::fs::remove_dir_all(&path);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
}

/// Copies the parts an engine needs from an extracted archive into `dest`.
type Placer = fn(id: &str, files: &[PathBuf], dest: &Path) -> Result<()>;

fn move_or_copy_model_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    // Unlink first so re-installing over an existing file uses atomic rename
    // instead of falling back to a multi-GB copy on Windows.
    let _ = std::fs::remove_file(dst);
    if std::fs::rename(src, dst).is_err() {
        copy_model_file(src, dst)?;
    }
    Ok(())
}

/// The extracted file whose name contains `needle` with one of `extensions`,
/// at least `min` bytes, preferring int8 builds.
fn pick_part(files: &[PathBuf], needle: &str, extensions: &[&str], min: u64) -> Option<PathBuf> {
    let mut hits: Vec<_> = files
        .iter()
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let lower = n.to_lowercase();
                extensions.iter().any(|ext| lower.ends_with(ext))
                    && lower.contains(needle)
                    && valid_file_size(p, min).is_some()
            })
        })
        .cloned()
        .collect();
    hits.sort_by_key(|p| {
        (
            !p.to_string_lossy().to_lowercase().contains(".int8."),
            p.clone(),
        )
    });
    hits.into_iter().next()
}

fn pick_named(files: &[PathBuf], name: &str) -> Option<PathBuf> {
    files
        .iter()
        .find(|p| p.file_name().is_some_and(|n| n == name))
        .cloned()
}

fn pick_tokens(files: &[PathBuf]) -> Option<PathBuf> {
    pick_named(files, "tokens.txt").or_else(|| {
        files
            .iter()
            .find(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    let lower = n.to_lowercase();
                    lower.contains("tokens") && lower.ends_with(".txt")
                })
            })
            .cloned()
    })
}

fn missing_parts(id: &str, what: &str) -> CoreError {
    CoreError::Download(format!("archive {id} has no {what} files"))
}

/// Places an ONNX file under `dest_name` together with the external weights
/// it references.
fn place_onnx(
    id: &str,
    src: &Path,
    files: &[PathBuf],
    dest: &Path,
    dest_name: &str,
    installed_ext: &mut HashSet<String>,
) -> Result<()> {
    install_external_data_for_onnx(id, src, files, dest, installed_ext)?;
    move_or_copy_model_file(src, &dest.join(dest_name)).map_err(CoreError::Io)
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn place_nemo_ctc(id: &str, files: &[PathBuf], dest: &Path) -> Result<()> {
    let model = pick_named(files, "model.int8.onnx")
        .or_else(|| pick_named(files, "model.onnx"))
        .or_else(|| {
            let mut hits: Vec<_> = files
                .iter()
                .filter(|p| {
                    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                        n.ends_with(".onnx") && (n.starts_with("model") || n.contains("conformer"))
                    })
                })
                .cloned()
                .collect();
            hits.sort_by_key(|p| !p.to_string_lossy().to_lowercase().contains(".int8."));
            hits.into_iter().next()
        })
        .ok_or_else(|| missing_parts(id, "model"))?;
    let tokens = pick_named(files, "tokens.txt").ok_or_else(|| missing_parts(id, "tokens"))?;
    // Engines look for model.int8.onnx / model.onnx.
    let name = if file_name_of(&model).contains(".int8.") {
        "model.int8.onnx"
    } else {
        "model.onnx"
    };
    let mut ext = HashSet::new();
    place_onnx(id, &model, files, dest, name, &mut ext)?;
    move_or_copy_model_file(&tokens, &dest.join("tokens.txt")).map_err(CoreError::Io)
}

fn place_whisper(id: &str, files: &[PathBuf], dest: &Path) -> Result<()> {
    let encoder = pick_part(files, "encoder", &[".onnx"], WHISPER_PART_MIN_BYTES);
    let decoder = pick_part(files, "decoder", &[".onnx"], WHISPER_PART_MIN_BYTES);
    let tokens = pick_tokens(files);
    let (Some(encoder), Some(decoder), Some(tokens)) = (encoder, decoder, tokens) else {
        return Err(missing_parts(id, "encoder/decoder/tokens"));
    };
    let mut ext = HashSet::new();
    place_onnx(id, &encoder, files, dest, "encoder.onnx", &mut ext)?;
    place_onnx(id, &decoder, files, dest, "decoder.onnx", &mut ext)?;
    move_or_copy_model_file(&tokens, &dest.join("tokens.txt")).map_err(CoreError::Io)
}

fn place_transducer(id: &str, files: &[PathBuf], dest: &Path) -> Result<()> {
    let part = |needle| pick_part(files, needle, &[".onnx"], 1);
    let (Some(encoder), Some(decoder), Some(joiner), Some(tokens)) = (
        part("encoder"),
        part("decoder"),
        part("joiner"),
        pick_named(files, "tokens.txt"),
    ) else {
        return Err(missing_parts(id, "encoder/decoder/joiner/tokens"));
    };
    let mut ext = HashSet::new();
    place_onnx(id, &encoder, files, dest, "encoder.onnx", &mut ext)?;
    place_onnx(id, &decoder, files, dest, "decoder.onnx", &mut ext)?;
    place_onnx(id, &joiner, files, dest, "joiner.onnx", &mut ext)?;
    move_or_copy_model_file(&tokens, &dest.join("tokens.txt")).map_err(CoreError::Io)?;
    if let Some(vocab) = pick_named(files, "bpe.vocab") {
        move_or_copy_model_file(&vocab, &dest.join("bpe.vocab")).map_err(CoreError::Io)?;
    }
    Ok(())
}

/// Encoder-decoder models that keep their original part names (Cohere,
/// Canary): the engine finds `encoder*.onnx` / `decoder*.onnx`.
fn place_encoder_decoder(id: &str, files: &[PathBuf], dest: &Path) -> Result<()> {
    let encoder = pick_part(files, "encoder", &[".onnx"], MODEL_MIN_BYTES);
    let decoder = pick_part(files, "decoder", &[".onnx"], MODEL_MIN_BYTES);
    let tokens = pick_tokens(files);
    let (Some(encoder), Some(decoder), Some(tokens)) = (encoder, decoder, tokens) else {
        return Err(missing_parts(id, "encoder/decoder/tokens"));
    };
    let mut ext = HashSet::new();
    place_onnx(id, &encoder, files, dest, &file_name_of(&encoder), &mut ext)?;
    place_onnx(id, &decoder, files, dest, &file_name_of(&decoder), &mut ext)?;
    move_or_copy_model_file(&tokens, &dest.join("tokens.txt")).map_err(CoreError::Io)
}

fn place_qwen3(id: &str, files: &[PathBuf], dest: &Path) -> Result<()> {
    let conv = pick_part(files, "conv_frontend", &[".onnx"], 1);
    let encoder = pick_part(files, "encoder", &[".onnx"], MODEL_MIN_BYTES);
    let decoder = pick_part(files, "decoder", &[".onnx"], MODEL_MIN_BYTES);
    let (Some(conv), Some(encoder), Some(decoder)) = (conv, encoder, decoder) else {
        return Err(missing_parts(id, "conv_frontend/encoder/decoder"));
    };
    let mut ext = HashSet::new();
    place_onnx(id, &conv, files, dest, &file_name_of(&conv), &mut ext)?;
    place_onnx(id, &encoder, files, dest, &file_name_of(&encoder), &mut ext)?;
    place_onnx(id, &decoder, files, dest, &file_name_of(&decoder), &mut ext)?;
    // The Hugging Face tokenizer files live in a `tokenizer/` directory.
    let tokenizer_dest = dest.join("tokenizer");
    std::fs::create_dir_all(&tokenizer_dest).map_err(CoreError::Io)?;
    let mut copied = 0;
    for file in files {
        let in_tokenizer = file
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == "tokenizer");
        if in_tokenizer {
            move_or_copy_model_file(file, &tokenizer_dest.join(file_name_of(file)))
                .map_err(CoreError::Io)?;
            copied += 1;
        }
    }
    if copied == 0 {
        return Err(missing_parts(id, "tokenizer"));
    }
    Ok(())
}

fn place_moonshine(id: &str, files: &[PathBuf], dest: &Path) -> Result<()> {
    let exts = [".ort", ".onnx"];
    let encoder = pick_part(files, "encoder", &exts, 1);
    let decoder = pick_part(files, "decoder", &exts, 1);
    let tokens = pick_named(files, "tokens.txt");
    let (Some(encoder), Some(decoder), Some(tokens)) = (encoder, decoder, tokens) else {
        return Err(missing_parts(id, "encoder/decoder/tokens"));
    };
    move_or_copy_model_file(&encoder, &dest.join(file_name_of(&encoder))).map_err(CoreError::Io)?;
    move_or_copy_model_file(&decoder, &dest.join(file_name_of(&decoder))).map_err(CoreError::Io)?;
    move_or_copy_model_file(&tokens, &dest.join("tokens.txt")).map_err(CoreError::Io)
}

fn placer_for(id: &str) -> Option<Placer> {
    Some(match family(id)? {
        Family::DefaultCtc | Family::Omnilingual | Family::StreamingCtc | Family::SenseVoice => {
            place_nemo_ctc
        }
        Family::Transducer | Family::StreamingTransducer | Family::Caption | Family::Kws => {
            place_transducer
        }
        Family::Whisper => place_whisper,
        Family::Cohere | Family::Canary => place_encoder_decoder,
        Family::Qwen3 => place_qwen3,
        Family::Moonshine => place_moonshine,
        // A single file, installed by `install_single_file`.
        Family::TinyAsr | Family::Ggml | Family::Llm | Family::Vad => return None,
    })
}

/// Renames `staging` over `live`. The previous install is moved aside first
/// and only deleted once the new one is in place, so a failure leaves a
/// working model.
fn swap_into_place(id: &str, staging: &Path, live: &Path) -> Result<()> {
    let retired = retired_dir_for(id);
    let _ = std::fs::remove_dir_all(&retired);
    let had_live = live.exists();
    if had_live {
        if is_language_model(id) {
            // Release the old GGUF before replacing it, just as on removal.
            crate::llm::stop_serving(id);
        }
        std::fs::rename(live, &retired).map_err(CoreError::Io)?;
    }
    if let Err(error) = std::fs::rename(staging, live) {
        if had_live {
            let _ = std::fs::rename(&retired, live);
        }
        return Err(CoreError::Io(error));
    }
    let _ = std::fs::remove_dir_all(&retired);
    Ok(())
}

/// Extracts an archive, assembles the model in its staging directory, checks
/// it and renames it into place.
fn install_from_archive(
    id: &str,
    archive_path: &Path,
    extract_dir: &Path,
    is_cancelled: &dyn Fn() -> bool,
    place: Placer,
    source: &str,
) -> Result<()> {
    if extract_dir.exists() {
        std::fs::remove_dir_all(extract_dir).map_err(CoreError::Io)?;
    }
    extract_archive(archive_path, extract_dir, is_cancelled)?;
    let mut files = Vec::new();
    collect_files(extract_dir, &mut files);

    let staging = staging_dir_for(id);
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(CoreError::Io)?;
    }
    std::fs::create_dir_all(&staging).map_err(CoreError::Io)?;
    let result = (|| {
        place(id, &files, &staging)?;
        if is_cancelled() {
            return Err(cancelled_error());
        }
        if !is_model_ready_in(id, &staging) {
            return Err(CoreError::Download(format!(
                "archive {id} did not produce a usable model"
            )));
        }
        std::fs::write(staging.join(SOURCE_MARKER), source).map_err(CoreError::Io)?;
        swap_into_place(id, &staging, &model_dir_for(id))
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result?;
    log::info!("installed {id} -> {}", model_dir_for(id).display());
    Ok(())
}

/// Downloads (verified against the pinned digest) and installs one archive.
fn download_and_install(
    id: &str,
    url: &str,
    expected: Option<Expected<'_>>,
    on_progress: &mut dyn FnMut(&str, u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let place =
        placer_for(id).ok_or_else(|| CoreError::Download(format!("unknown model '{id}'")))?;
    let base = models_dir();
    std::fs::create_dir_all(&base).map_err(CoreError::Io)?;
    let archive_path = archive_path_for(id);
    let extract_dir = extract_dir_for(id);
    let result = (|| {
        log::info!("downloading {url} -> {}", archive_path.display());
        download_verified(
            url,
            &archive_path,
            expected,
            &mut |received, total| on_progress(id, received, total),
            is_cancelled,
            DOWNLOAD_INACTIVITY,
        )?;
        if is_cancelled() {
            return Err(cancelled_error());
        }
        install_from_archive(id, &archive_path, &extract_dir, is_cancelled, place, url)
    })();
    clean_after(&archive_path, &extract_dir);
    result
}

fn expected_for(def: &ModelDef) -> Option<Expected<'static>> {
    def.sha256.map(|sha256| Expected {
        sha256,
        size: def.size_bytes,
    })
}

fn download_size(def: &ModelDef) -> u64 {
    if def.family == Family::TinyAsr {
        def.size_bytes + TINY_HELPERS.iter().map(|asset| asset.2).sum::<u64>()
    } else {
        def.size_bytes
    }
}

// Persist lengths from the verified gzip streams. Checking the small headers
// and lengths avoids rehashing every installed pack on each status refresh.
const TINY_LENGTHS: &str = ".tiny-lengths";

fn tiny_ready(dir: &Path) -> bool {
    let Ok(bytes) = std::fs::read(dir.join(TINY_LENGTHS)) else {
        return false;
    };
    let Ok(lengths) = serde_json::from_slice::<[u64; 3]>(&bytes) else {
        return false;
    };
    let files: [(&str, &[u8]); 3] = [
        ("model.tzf", b"TZF"),
        ("silero_vad.onnx", b"\x08\x08\x12\x06silero"),
        ("tinylid.bin", b"TLID"),
    ];
    files
        .into_iter()
        .zip(lengths)
        .all(|((name, header), size)| {
            let path = dir.join(name);
            let mut prefix = [0; 10];
            size >= 1_000_000
                && valid_file_size(&path, size) == Some(size)
                && File::open(path)
                    .and_then(|mut f| f.read_exact(&mut prefix))
                    .is_ok()
                && prefix.starts_with(header)
        })
}

fn install_tiny(
    def: &ModelDef,
    progress: &mut dyn FnMut(&str, u64, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let id = def.id;
    let staging = staging_dir_for(id);
    std::fs::create_dir_all(&staging)?;
    let compressed = staging.join("asset.gz");
    let mut offset = 0;
    let total = download_size(def);
    let mut lengths = Vec::new();
    let pack = (
        "model.tzf",
        def.url,
        def.size_bytes,
        def.sha256.expect("pinned TinyASR pack"),
    );
    for (name, url, size, sha256) in std::iter::once(pack).chain(TINY_HELPERS.iter().copied()) {
        if cancelled() {
            return Err(cancelled_error());
        }
        download_verified(
            url,
            &compressed,
            Some(Expected { size, sha256 }),
            &mut |n, _| progress(id, offset + n, total),
            cancelled,
            DOWNLOAD_INACTIVITY,
        )?;
        let mut decoder = flate2::read::GzDecoder::new(File::open(&compressed)?);
        lengths.push(std::io::copy(
            &mut decoder,
            &mut File::create(staging.join(name))?,
        )?);
        drop(decoder);
        std::fs::remove_file(&compressed)?;
        offset += size;
    }
    if cancelled() {
        return Err(cancelled_error());
    }
    std::fs::write(
        staging.join(TINY_LENGTHS),
        serde_json::to_vec(&lengths).map_err(std::io::Error::other)?,
    )?;
    if !is_model_ready_in(id, &staging) {
        return Err(CoreError::Download(format!("Incomplete TinyASR pack {id}")));
    }
    std::fs::write(staging.join(SOURCE_MARKER), def.url)?;
    swap_into_place(id, &staging, &model_dir_for(id))
}

fn install_catalog_model(
    id: &str,
    on_progress: &mut dyn FnMut(&str, u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let def = model_def(id).ok_or_else(|| CoreError::Download(format!("unknown model '{id}'")))?;
    clean_install_artifacts(id);
    let result = if def.family == Family::TinyAsr {
        install_tiny(def, on_progress, is_cancelled)
    } else if def.family == Family::Ggml {
        install_single_file(def, on_progress, is_cancelled)
    } else if def.family == Family::Llm {
        install_language_model(def, on_progress, is_cancelled)
    } else {
        download_and_install(id, def.url, expected_for(def), on_progress, is_cancelled)
    };
    clean_install_artifacts(id);
    result
}

/// Installs llama.cpp's server when it is missing, then the model if its
/// GGUF is absent or from an old archive. A missing runtime alone installs
/// only the runtime and reuses the existing model file.
fn install_language_model(
    def: &ModelDef,
    on_progress: &mut dyn FnMut(&str, u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let id = def.id;
    let runtime = if crate::llm::is_runtime_ready() {
        0
    } else {
        crate::llm::runtime_download_size()
    };
    let model_current = is_gguf_ready_in(&model_dir_for(id)) && !source_outdated(def);
    let total = runtime + if model_current { 0 } else { def.size_bytes };
    if runtime > 0 {
        crate::llm::install_runtime(
            &mut |received, _| on_progress(id, received, total),
            is_cancelled,
        )?;
    }
    if model_current {
        return Ok(());
    }
    install_single_file(
        def,
        &mut |id, received, _| on_progress(id, runtime + received, total),
        is_cancelled,
    )
}

/// Downloads a model that is one file (a GGUF) into the staging directory,
/// checks it and renames the directory into place.
fn install_single_file(
    def: &ModelDef,
    on_progress: &mut dyn FnMut(&str, u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let id = def.id;
    let staging = staging_dir_for(id);
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(CoreError::Io)?;
    }
    std::fs::create_dir_all(&staging).map_err(CoreError::Io)?;
    let result = (|| {
        let dest = super::ggml::model_path(&staging);
        log::info!("downloading {} -> {}", def.url, dest.display());
        download_verified(
            def.url,
            &dest,
            expected_for(def),
            &mut |received, total| on_progress(id, received, total),
            is_cancelled,
            DOWNLOAD_INACTIVITY,
        )?;
        if is_cancelled() {
            return Err(cancelled_error());
        }
        if !is_model_ready_in(id, &staging) {
            return Err(CoreError::Download(format!(
                "download of {id} did not produce a usable model"
            )));
        }
        std::fs::write(staging.join(SOURCE_MARKER), def.url).map_err(CoreError::Io)?;
        swap_into_place(id, &staging, &model_dir_for(id))
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result?;
    log::info!("installed {id} -> {}", model_dir_for(id).display());
    Ok(())
}

/// The default model tries its int8 archive, then the fp32 one. The error
/// names what went wrong with the last archive tried.
fn install_stt_model(
    on_progress: &mut dyn FnMut(&str, u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let def = model_def(STT_MODEL_ID).expect("default model is in the catalog");
    let candidates = [
        (def.url, expected_for(def)),
        (
            PARAKEET_ARCHIVE,
            Some(Expected {
                sha256: PARAKEET_ARCHIVE_SHA256,
                size: PARAKEET_ARCHIVE_SIZE,
            }),
        ),
    ];
    clean_install_artifacts(STT_MODEL_ID);
    let mut last_error = None;
    for (url, expected) in candidates {
        if is_cancelled() {
            return Err(cancelled_error());
        }
        match download_and_install(STT_MODEL_ID, url, expected, on_progress, is_cancelled) {
            Ok(()) => {
                clean_install_artifacts(STT_MODEL_ID);
                return Ok(());
            }
            Err(error) if is_cancelled() => {
                clean_install_artifacts(STT_MODEL_ID);
                return Err(error);
            }
            Err(error) => {
                log::warn!("default model from {url} failed: {error}; trying next archive");
                last_error = Some(error);
            }
        }
    }
    clean_install_artifacts(STT_MODEL_ID);
    Err(CoreError::Download(format!(
        "failed to download a usable STT model from any archive: {}",
        last_error.map_or_else(|| "no archive tried".to_string(), |e| e.to_string())
    )))
}

fn install_external_data_for_onnx(
    id: &str,
    onnx_src: &Path,
    extracted_files: &[PathBuf],
    model_dir: &Path,
    installed_names: &mut HashSet<String>,
) -> Result<()> {
    let referenced = onnx_external_data_files(onnx_src).map_err(CoreError::Io)?;
    let mut candidates = referenced.clone();
    if let Some(file_name) = onnx_src.file_name().and_then(|n| n.to_str()) {
        let companion = format!("{file_name}.data");
        if !candidates.contains(&companion) {
            candidates.push(companion);
        }
    }

    let parent = onnx_src.parent();
    for ext_name in candidates {
        // Encoder and decoder may share one weights file. It was moved into
        // place by the first pass, so the extracted copy is gone now.
        if installed_names.contains(&ext_name) {
            continue;
        }
        let is_required = referenced.iter().any(|r| r == &ext_name);
        let src_data = parent
            .map(|dir| dir.join(&ext_name))
            .filter(|p| p.is_file())
            .or_else(|| {
                extracted_files
                    .iter()
                    .find(|p| p.file_name().and_then(|n| n.to_str()) == Some(ext_name.as_str()))
                    .cloned()
            });

        let Some(src_data) = src_data else {
            if is_required {
                return Err(CoreError::Download(format!(
                    "archive {id} is missing external weights file '{ext_name}'"
                )));
            }
            continue;
        };

        if valid_file_size(&src_data, 1).is_none() {
            if is_required {
                return Err(CoreError::Download(format!(
                    "archive {id} has empty external weights file '{ext_name}'"
                )));
            }
            continue;
        }

        if installed_names.insert(ext_name.clone()) {
            move_or_copy_model_file(&src_data, &model_dir.join(&ext_name))
                .map_err(CoreError::Io)?;
        }
    }

    Ok(())
}

/// Test hook: the Cohere install path from an archive already on disk.
#[cfg(test)]
fn install_cohere_from_archive(
    id: &str,
    archive_path: &Path,
    extract_dir: &Path,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let result = install_from_archive(
        id,
        archive_path,
        extract_dir,
        is_cancelled,
        place_encoder_decoder,
        "test-archive.tar.bz2",
    );
    let _ = std::fs::remove_dir_all(extract_dir);
    result
}

pub fn ensure_model(id: &str, on_progress: &mut dyn FnMut(&str, u64, u64)) -> Result<()> {
    ensure_model_with_cancel(id, on_progress, &|| false)
}

pub fn ensure_model_with_cancel(
    id: &str,
    on_progress: &mut dyn FnMut(&str, u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    ensure_with_install(id, is_cancelled, || {
        ensure_model_unlocked(id, on_progress, is_cancelled)
    })
}

fn ensure_with_install(
    id: &str,
    is_cancelled: &dyn Fn() -> bool,
    install: impl FnOnce() -> Result<()>,
) -> Result<()> {
    with_model_operation(id, is_cancelled, || {
        if is_model_installed(id) && !is_model_outdated(id) {
            return Ok(());
        }
        install()
    })
}

#[derive(Default)]
struct ModelOperations {
    active: std::sync::Mutex<std::collections::HashSet<PathBuf>>,
    changed: std::sync::Condvar,
}
static MODEL_OPERATIONS: std::sync::OnceLock<ModelOperations> = std::sync::OnceLock::new();
struct ModelLease {
    paths: Vec<PathBuf>,
    ownership: &'static ModelOperations,
}
impl Drop for ModelLease {
    fn drop(&mut self) {
        {
            let mut active = self
                .ownership
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for path in &self.paths {
                active.remove(path);
            }
        }
        self.ownership.changed.notify_all();
    }
}

fn checked_model_path(id: &str) -> Result<PathBuf> {
    model_def(id).ok_or_else(|| CoreError::Download(format!("unknown model '{id}'")))?;
    let base = models_dir();
    let path = if id == VAD_MODEL_ID {
        vad_model_path()
    } else {
        model_dir_for(id)
    };
    if path.parent() != Some(base.as_path()) {
        return Err(CoreError::Download(
            "model path is outside model storage".into(),
        ));
    }
    // Do not follow user-created replacement links during install or removal.
    let mut artifacts = vec![path.clone()];
    artifacts.extend(install_artifacts(id));
    for artifact in artifacts {
        if std::fs::symlink_metadata(&artifact).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(CoreError::Download(format!(
                "model path is a symbolic link: {}",
                artifact.display()
            )));
        }
    }
    if path.exists() {
        let root = std::fs::canonicalize(&base)?;
        if !std::fs::canonicalize(&path)?.starts_with(root) {
            return Err(CoreError::Download(
                "model path resolves outside model storage".into(),
            ));
        }
    }
    Ok(path)
}

/// How long a caller waits for another operation on the same model to finish
/// before giving up. Without a bound a stalled install would block a removal
/// forever and leak the blocking worker thread.
const MODEL_OPERATION_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

fn with_model_operation<T>(
    id: &str,
    is_cancelled: &dyn Fn() -> bool,
    operation: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let path = checked_model_path(id)?;
    // The cancellation predicate is caller-supplied. Never run it while the
    // global ownership mutex is held.
    if is_cancelled() {
        return Err(CoreError::Download("download cancelled by user".into()));
    }
    let mut paths = vec![path];
    if family(id) == Some(Family::Llm) {
        // All language models share one llama-server runtime directory, so
        // serialize their installs/removals through a shared ownership key.
        paths.push(models_dir().join(".llm-runtime-operation"));
    }
    let ownership = MODEL_OPERATIONS.get_or_init(Default::default);
    let deadline = std::time::Instant::now() + MODEL_OPERATION_WAIT_TIMEOUT;
    loop {
        let mut active = ownership.active.lock().unwrap_or_else(|e| e.into_inner());
        if paths.iter().all(|path| !active.contains(path)) {
            for path in &paths {
                active.insert(path.clone());
            }
            drop(active);
            break;
        }
        // Wait for the current holder, then re-check cancellation with the
        // lock released.
        let (guard, _timed_out) = ownership
            .changed
            .wait_timeout(active, std::time::Duration::from_millis(50))
            .unwrap_or_else(|e| e.into_inner());
        drop(guard);
        if is_cancelled() {
            return Err(CoreError::Download("download cancelled by user".into()));
        }
        if std::time::Instant::now() >= deadline {
            return Err(CoreError::Download(format!(
                "another operation for '{id}' is still in progress"
            )));
        }
    }
    let _lease = ModelLease { paths, ownership };
    // Another operation may have replaced the path while we waited.
    checked_model_path(id)?;
    operation()
}

fn ensure_model_unlocked(
    id: &str,
    on_progress: &mut dyn FnMut(&str, u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    if is_cancelled() {
        return Err(CoreError::Download(
            "download cancelled by user".to_string(),
        ));
    }
    match id {
        STT_MODEL_ID => install_stt_model(on_progress, is_cancelled),
        VAD_MODEL_ID => {
            log::info!("downloading silero VAD -> {}", vad_model_path().display());
            let def = model_def(VAD_MODEL_ID).expect("VAD is in the catalog");
            download_verified(
                SILERO_VAD_URL,
                &vad_model_path(),
                expected_for(def),
                &mut |received, total| on_progress(VAD_MODEL_ID, received, total),
                is_cancelled,
                DOWNLOAD_INACTIVITY,
            )?;
            if is_cancelled() {
                let _ = std::fs::remove_file(vad_model_path());
                return Err(cancelled_error());
            }
            if !is_vad_ready() {
                return Err(CoreError::Download(format!(
                    "downloaded VAD file is too small: {}",
                    vad_model_path().display()
                )));
            }
            Ok(())
        }
        other if model_def(other).is_some() => {
            install_catalog_model(other, on_progress, is_cancelled)
        }
        other => Err(CoreError::Download(format!("unknown model '{other}'"))),
    }
}

pub fn remove_model(id: &str) -> Result<()> {
    remove_model_with_cancel(id, &|| false)
}

/// Removes a model, honouring a cancellation signal while waiting for another
/// operation on the same model to finish.
pub fn remove_model_with_cancel(id: &str, is_cancelled: &dyn Fn() -> bool) -> Result<()> {
    with_model_operation(id, is_cancelled, || remove_model_unlocked(id))
}

fn remove_model_unlocked(id: &str) -> Result<()> {
    let path = checked_model_path(id)?;
    if family(id) == Some(Family::Llm) {
        // The server keeps the file open (Windows refuses to delete it).
        crate::llm::stop_serving(id);
    }
    clean_install_artifacts(id);
    if !path.exists() {
        return Ok(());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(&path).map_err(CoreError::Io)?;
    } else {
        std::fs::remove_file(&path).map_err(CoreError::Io)?;
    }
    log::info!("removed model {id} ({})", path.display());
    let any_language_model = MODELS
        .iter()
        .any(|m| m.family == Family::Llm && is_gguf_ready_in(&model_dir_for(m.id)));
    if family(id) == Some(Family::Llm) && !any_language_model {
        crate::llm::remove_runtime();
    }
    Ok(())
}

pub fn ensure_models() -> Result<()> {
    ensure_models_with_progress(&mut |_, _, _| {})
}

pub fn ensure_models_with_progress(on_progress: &mut dyn FnMut(&str, u64, u64)) -> Result<()> {
    ensure_model(STT_MODEL_ID, on_progress)?;
    ensure_model(VAD_MODEL_ID, on_progress)?;
    Ok(())
}

#[cfg(test)]
thread_local! {
    static TEST_MODEL_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
struct TestModelRoot(Option<PathBuf>);
#[cfg(test)]
impl TestModelRoot {
    fn new(data_home: &Path) -> Self {
        Self(TEST_MODEL_ROOT.with(|root| root.replace(Some(data_home.join("opendictate/models")))))
    }
}
#[cfg(test)]
impl Drop for TestModelRoot {
    fn drop(&mut self) {
        TEST_MODEL_ROOT.with(|root| root.replace(self.0.take()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    fn fixture(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "opendictate-{name}-{}-{}",
            std::process::id(),
            TEST_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ))
    }

    fn accept_fixture(listener: std::net::TcpListener) -> std::net::TcpStream {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream
                        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                        .unwrap();
                    stream
                        .set_write_timeout(Some(std::time::Duration::from_secs(2)))
                        .unwrap();
                    return stream;
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                Err(error) => panic!("HTTP fixture accept failed: {error}"),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn catalog_paths_cannot_follow_replacement_symlinks() {
        let tmp = fixture("model-symlink");
        let _root = TestModelRoot::new(&tmp);
        std::fs::create_dir_all(models_dir()).unwrap();
        let outside = tmp.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep"), "original").unwrap();
        std::os::unix::fs::symlink(&outside, model_dir_for(STT_MODEL_ID)).unwrap();
        assert!(remove_model(STT_MODEL_ID).is_err());
        assert!(ensure_model(STT_MODEL_ID, &mut |_, _, _| panic!(
            "must not download through a link"
        ))
        .is_err());
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"original");
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn failed_download_cleanup_cannot_remove_waiting_replacement() {
        let tmp = fixture("failed-install-retry");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut stream = accept_fixture(listener);
            let _ = std::io::Read::read(&mut stream, &mut [0; 2048]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\npartial");
            std::thread::sleep(std::time::Duration::from_millis(400));
        });
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let owner_tmp = tmp.clone();
        let owner = std::thread::spawn(move || {
            let _root = TestModelRoot::new(&owner_tmp);
            let result = with_model_operation(VAD_MODEL_ID, &|| false, || {
                let result = download_with_timeout(
                    &url,
                    &vad_model_path(),
                    &mut |_, _| {
                        let _ = started_tx.send(());
                    },
                    &|| false,
                    std::time::Duration::from_millis(100),
                );
                if result.is_err() {
                    remove_model_unlocked(VAD_MODEL_ID)?;
                }
                result
            });
            assert!(result.is_err());
        });
        started_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let retry_tmp = tmp.clone();
        let retry = std::thread::spawn(move || {
            let _root = TestModelRoot::new(&retry_tmp);
            with_model_operation(VAD_MODEL_ID, &|| false, || {
                std::fs::create_dir_all(models_dir())?;
                File::create(vad_model_path())?.set_len(VAD_MIN_BYTES)?;
                Ok(())
            })
            .unwrap();
        });
        owner.join().unwrap();
        retry.join().unwrap();
        server.join().unwrap();
        let _root = TestModelRoot::new(&tmp);
        assert!(
            is_vad_ready(),
            "old failure cleanup must not remove the replacement"
        );
        assert!(!models_dir().join(format!("{VAD_FILENAME}.part")).exists());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn waiting_ensure_rechecks_readiness_after_install_finishes() {
        let tmp = fixture("ensure-recheck");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let owner_tmp = tmp.clone();
        let owner = std::thread::spawn(move || {
            let _root = TestModelRoot::new(&owner_tmp);
            with_model_operation(VAD_MODEL_ID, &|| false, || {
                entered_tx.send(()).unwrap();
                release_rx
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .unwrap();
                std::fs::create_dir_all(models_dir())?;
                File::create(vad_model_path())?.set_len(VAD_MIN_BYTES)?;
                Ok(())
            })
            .unwrap();
        });
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let (waiting_tx, waiting_rx) = std::sync::mpsc::channel();
        let waiter_tmp = tmp.clone();
        let waiter = std::thread::spawn(move || {
            let _root = TestModelRoot::new(&waiter_tmp);
            ensure_with_install(
                VAD_MODEL_ID,
                &|| {
                    let _ = waiting_tx.send(());
                    false
                },
                || panic!("already-installed model must not be downloaded again"),
            )
            .unwrap();
        });
        waiting_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        release_tx.send(()).unwrap();
        owner.join().unwrap();
        waiter.join().unwrap();
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn progressing_download_can_outlast_inactivity_timeout() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut stream = accept_fixture(listener);
            let _ = std::io::Read::read(&mut stream, &mut [0; 2048]);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n")
                .unwrap();
            for _ in 0..8 {
                stream.write_all(b"x").unwrap();
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        });
        let tmp = fixture("slow-success");
        let dest = tmp.join("model");
        download_with_timeout(
            &url,
            &dest,
            &mut |_, _| {},
            &|| false,
            std::time::Duration::from_millis(150),
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), b"xxxxxxxx");
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn concurrent_fixture_roots_are_independent_and_restore() {
        let original = models_dir();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let tmp = fixture("parallel-root");
                    let _root = TestModelRoot::new(&tmp);
                    barrier.wait();
                    assert_eq!(models_dir(), tmp.join("opendictate/models"));
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(models_dir(), original);
    }

    #[test]
    fn core_removal_waits_for_inflight_install_ownership() {
        let tmp = fixture("install-lock");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let owner_tmp = tmp.clone();
        let owner = std::thread::spawn(move || {
            let _root = TestModelRoot::new(&owner_tmp);
            with_model_operation(VAD_MODEL_ID, &|| false, || {
                entered_tx.send(()).unwrap();
                release_rx
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .unwrap();
                Ok(())
            })
            .unwrap();
        });
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let remover = std::thread::spawn(move || {
            let _root = TestModelRoot::new(&tmp);
            done_tx.send(remove_model(VAD_MODEL_ID)).unwrap();
        });
        let early = done_rx
            .recv_timeout(std::time::Duration::from_millis(80))
            .is_ok();
        release_tx.send(()).unwrap();
        owner.join().unwrap();
        remover.join().unwrap();
        assert!(
            !early,
            "removal must not enter an active installation's directory"
        );
    }

    #[test]
    fn stalled_download_headers_and_body_have_bounded_waits() {
        for headers in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/model", listener.local_addr().unwrap());
            // Keep the socket open until the client has already failed. A
            // wall-clock assertion around all retries also timed initialization
            // and scheduling delays on busy builders.
            let (finished, wait) = std::sync::mpsc::channel();
            let server = std::thread::spawn(move || {
                let mut stream = accept_fixture(listener);
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(1)))
                    .unwrap();
                let _ = std::io::Read::read(&mut stream, &mut [0; 2048]);
                if headers {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n");
                }
                wait.recv_timeout(std::time::Duration::from_secs(2)).is_ok()
            });
            let tmp = fixture("stall-download");
            let dest = tmp.join("model");
            let result = download_with_timeout(
                &url,
                &dest,
                &mut |_, _| {},
                &|| false,
                std::time::Duration::from_millis(100),
            );
            let _ = finished.send(());
            let timed_out_while_open = server.join().unwrap();
            let _ = std::fs::remove_dir_all(tmp);
            assert!(result.is_err());
            assert!(
                timed_out_while_open,
                "client waited for EOF, headers={headers}"
            );
        }
    }

    #[test]
    fn rejects_removal_outside_catalog_before_touching_files() {
        let outside = fixture("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep"), "untouched").unwrap();
        let result = remove_model(outside.to_str().unwrap());
        let preserved = outside.join("keep").exists();
        let _ = std::fs::remove_dir_all(&outside);
        assert!(
            result.is_err(),
            "non-catalog absolute paths must be rejected"
        );
        assert!(preserved, "external fixture must remain intact");
        assert!(remove_model("../outside").is_err());
        assert!(remove_model("").is_err());
    }

    #[test]
    fn kws_rejects_empty_versioned_and_canonical_candidates() {
        let tmp = fixture("kws-empty");
        let dir = tmp.join("opendictate/models").join(KWS_MODEL_ID);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tokens.txt"), vec![b'a'; 200]).unwrap();
        for name in ["encoder.onnx", "decoder.int8.onnx", "joiner-epoch-12.onnx"] {
            std::fs::write(dir.join(name), []).unwrap();
        }
        let _root = TestModelRoot::new(&tmp);
        let ready = is_kws_ready();
        let _ = std::fs::remove_dir_all(tmp);
        assert!(!ready, "zero-byte candidates must not report installed");
    }

    #[test]
    fn model_ready_requires_files() {
        let tmp = fixture("ready");
        let _root = TestModelRoot::new(&tmp);
        let result = is_stt_model_ready();
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(!result);
    }

    #[test]
    fn catalog_lists_known_models() {
        let catalog = catalog();
        for id in [
            STT_MODEL_ID,
            VAD_MODEL_ID,
            PARAKEET_TDT_06B_MODEL_ID,
            PARAKEET_UNIFIED_EN_MODEL_ID,
            PARAKEET_STREAMING_MODEL_ID,
            FASTCONFORMER_STREAMING_80MS_MODEL_ID,
            WHISPER_TINY_MODEL_ID,
            WHISPER_BASE_MODEL_ID,
            WHISPER_SMALL_MODEL_ID,
            WHISPER_TURBO_MODEL_ID,
            WHISPER_MEDIUM_MODEL_ID,
        ] {
            assert!(catalog.iter().any(|m| m.id == id), "{id} missing");
        }
        assert!(!catalog.iter().any(|m| m.id.is_empty()));
        assert_eq!(
            catalog
                .iter()
                .find(|m| m.id == STT_MODEL_ID)
                .and_then(|m| m.engine_key.as_deref()),
            Some("parakeet")
        );
        assert!(catalog.iter().all(|m| m.size_bytes > 0));
        assert!(catalog
            .iter()
            .filter(|m| m.streaming)
            .all(|m| is_streaming_model(&m.id)));
    }

    #[test]
    fn streaming_models_are_flagged() {
        assert!(is_streaming_model(PARAKEET_STREAMING_MODEL_ID));
        assert!(is_streaming_model(FASTCONFORMER_STREAMING_80MS_MODEL_ID));
        assert!(!is_streaming_model(STT_MODEL_ID));
        assert!(!is_streaming_model(VAD_MODEL_ID));
        assert!(!is_streaming_model("bogus"));
    }

    #[test]
    fn whisper_models_are_flagged() {
        for id in [
            WHISPER_TINY_MODEL_ID,
            WHISPER_BASE_MODEL_ID,
            WHISPER_SMALL_MODEL_ID,
            WHISPER_TURBO_MODEL_ID,
            WHISPER_MEDIUM_MODEL_ID,
        ] {
            assert!(is_whisper_model(id), "{id}");
        }
        assert!(!is_whisper_model(STT_MODEL_ID));
        assert!(!is_whisper_model("bogus"));
    }

    #[test]
    fn transducer_models_are_flagged() {
        for id in [PARAKEET_TDT_V2_MODEL_ID, PARAKEET_UNIFIED_EN_MODEL_ID] {
            assert!(is_transducer_model(id), "{id}");
            assert!(!is_whisper_model(id), "{id}");
        }
        assert!(!is_transducer_model(STT_MODEL_ID));
        assert!(!is_transducer_model(WHISPER_TINY_MODEL_ID));
        assert!(!is_transducer_model("bogus"));
    }

    #[test]
    fn transducer_install_state_detects_files() {
        let tmp = fixture("transducer");
        let model_dir = tmp
            .join("opendictate")
            .join("models")
            .join(PARAKEET_TDT_06B_MODEL_ID);
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("encoder.onnx"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(model_dir.join("decoder.onnx"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(model_dir.join("joiner.onnx"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(model_dir.join("tokens.txt"), vec![0u8; 200]).unwrap();
        let _root = TestModelRoot::new(&tmp);
        let catalog = catalog();
        let tdt = catalog
            .iter()
            .find(|m| m.id == PARAKEET_TDT_06B_MODEL_ID)
            .unwrap();
        assert!(tdt.installed);
        assert_eq!(tdt.disk_bytes, 6_000_200);
        let unified = catalog
            .iter()
            .find(|m| m.id == PARAKEET_UNIFIED_EN_MODEL_ID)
            .unwrap();
        assert!(!unified.installed);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn catalog_serializes_snake_case_keys() {
        let json = serde_json::to_string(&catalog()).unwrap();
        assert!(json.contains("\"size_bytes\""));
        assert!(json.contains("\"disk_bytes\""));
        assert!(json.contains("\"engine_key\""));
        assert!(!json.contains("sizeBytes"));
        assert!(!json.contains("diskBytes"));
        assert!(!json.contains("engineKey"));
    }

    #[test]
    fn catalog_includes_omnilingual_and_cohere_with_company() {
        let catalog = catalog();
        let omni = catalog
            .iter()
            .find(|m| m.id == OMNILINGUAL_ASR_MODEL_ID)
            .expect("omnilingual in catalog");
        assert_eq!(omni.company.as_deref(), Some("Meta"));
        assert_eq!(omni.engine_key.as_deref(), Some("omnilingual"));

        let cohere = catalog
            .iter()
            .find(|m| m.id == COHERE_TRANSCRIBE_MODEL_ID)
            .expect("cohere in catalog");
        assert_eq!(cohere.company.as_deref(), Some("Cohere"));
        assert_eq!(cohere.engine_key.as_deref(), Some("cohere"));

        let parakeet = catalog
            .iter()
            .find(|m| m.id == STT_MODEL_ID)
            .expect("parakeet in catalog");
        assert_eq!(parakeet.company.as_deref(), Some("NVIDIA"));

        let whisper = catalog
            .iter()
            .find(|m| m.id == WHISPER_TURBO_MODEL_ID)
            .expect("whisper in catalog");
        assert_eq!(whisper.company.as_deref(), Some("OpenAI"));
    }

    #[test]
    fn installed_state_matches_disk() {
        let tmp = fixture("installed");
        let model_dir = tmp.join("opendictate").join("models").join(DEFAULT_MODEL);
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("model.int8.onnx"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(model_dir.join("tokens.txt"), vec![0u8; 200]).unwrap();
        let _root = TestModelRoot::new(&tmp);
        let initial_catalog = catalog();
        let parakeet = initial_catalog
            .iter()
            .find(|m| m.id == STT_MODEL_ID)
            .unwrap();
        assert!(parakeet.installed);
        assert_eq!(parakeet.disk_bytes, 2_000_200);
        let whisper = initial_catalog
            .iter()
            .find(|m| m.id == WHISPER_TINY_MODEL_ID)
            .unwrap();
        assert!(!whisper.installed);
        assert_eq!(whisper.disk_bytes, 0);

        // Omnilingual installed
        let omni_dir = tmp
            .join("opendictate")
            .join("models")
            .join(OMNILINGUAL_ASR_MODEL_ID);
        std::fs::create_dir_all(&omni_dir).unwrap();
        std::fs::write(omni_dir.join("model.int8.onnx"), vec![0u8; 1_500_000]).unwrap();
        std::fs::write(omni_dir.join("tokens.txt"), vec![0u8; 150]).unwrap();

        // Cohere installed
        let cohere_dir = tmp
            .join("opendictate")
            .join("models")
            .join(COHERE_TRANSCRIBE_MODEL_ID);
        std::fs::create_dir_all(&cohere_dir).unwrap();
        std::fs::write(cohere_dir.join("encoder.int8.onnx"), vec![0u8; 1_500_000]).unwrap();
        std::fs::write(cohere_dir.join("decoder.int8.onnx"), vec![0u8; 1_500_000]).unwrap();
        std::fs::write(cohere_dir.join("tokens.txt"), vec![0u8; 150]).unwrap();

        let updated_catalog = catalog();
        let omni = updated_catalog
            .iter()
            .find(|m| m.id == OMNILINGUAL_ASR_MODEL_ID)
            .unwrap();
        assert!(omni.installed);
        assert_eq!(omni.disk_bytes, 1_500_150);

        let cohere = updated_catalog
            .iter()
            .find(|m| m.id == COHERE_TRANSCRIBE_MODEL_ID)
            .unwrap();
        assert!(cohere.installed);
        assert_eq!(cohere.disk_bytes, 3_000_150);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cohere_requires_referenced_external_data() {
        let tmp = fixture("cohere-external-data");
        let cohere_dir = tmp
            .join("opendictate")
            .join("models")
            .join(COHERE_TRANSCRIBE_MODEL_ID);
        std::fs::create_dir_all(&cohere_dir).unwrap();

        let mut encoder = vec![0u8; 1_500_000];
        let ext_marker = b"\x0a\x08location\x12\x16encoder.int8.onnx.data";
        encoder[128..128 + ext_marker.len()].copy_from_slice(ext_marker);
        std::fs::write(cohere_dir.join("encoder.int8.onnx"), &encoder).unwrap();
        std::fs::write(cohere_dir.join("decoder.int8.onnx"), vec![0u8; 1_500_000]).unwrap();
        std::fs::write(cohere_dir.join("tokens.txt"), vec![0u8; 150]).unwrap();

        let _root = TestModelRoot::new(&tmp);
        assert!(
            !is_model_installed(COHERE_TRANSCRIBE_MODEL_ID),
            "cohere must not report installed when referenced encoder.int8.onnx.data is missing"
        );

        std::fs::write(cohere_dir.join("encoder.int8.onnx.data"), b"").unwrap();
        assert!(
            !is_model_installed(COHERE_TRANSCRIBE_MODEL_ID),
            "cohere must not report installed when encoder.int8.onnx.data is empty"
        );

        std::fs::write(cohere_dir.join("encoder.int8.onnx.data"), vec![1u8; 16]).unwrap();
        assert!(is_model_installed(COHERE_TRANSCRIBE_MODEL_ID));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn external_data_cache_survives_a_cold_read_and_invalidates_replaced_files() {
        let tmp = fixture("persistent-external-data");
        let _root = TestModelRoot::new(&tmp);
        let dir = model_dir_for(COHERE_TRANSCRIBE_MODEL_ID);
        std::fs::create_dir_all(&dir).unwrap();
        let onnx = dir.join("encoder.int8.onnx");
        std::fs::write(&onnx, b"\x0a\x08location\x12\x07one.bin").unwrap();
        assert_eq!(
            missing_onnx_external_data(&onnx).as_deref(),
            Some("one.bin")
        );
        assert_eq!(
            std::fs::read_dir(models_dir().join(".onnx-external-v1"))
                .unwrap()
                .count(),
            1
        );

        // Simulate a new process and ensure the on-disk entry is reusable.
        EXTERNAL_DATA_CACHE
            .get()
            .unwrap()
            .lock()
            .unwrap()
            .remove(&onnx);
        assert_eq!(
            missing_onnx_external_data(&onnx).as_deref(),
            Some("one.bin")
        );
        std::fs::write(dir.join("one.bin"), b"weights").unwrap();
        assert_eq!(missing_onnx_external_data(&onnx), None);
        // Model updates replace staged files. Give the replacement a distinct
        // timestamp even on filesystems with coarse clocks.
        let staged = dir.join("encoder.staged");
        std::fs::write(&staged, b"\x0a\x08location\x12\x07two.bin").unwrap();
        File::options()
            .write(true)
            .open(&staged)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
            .unwrap();
        std::fs::rename(staged, &onnx).unwrap();
        assert_eq!(
            missing_onnx_external_data(&onnx).as_deref(),
            Some("two.bin")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn onnx_external_data_scan_handles_chunk_boundary() {
        let tmp = fixture("cohere-chunk-boundary");
        std::fs::create_dir_all(&tmp).unwrap();
        let onnx_path = tmp.join("boundary.onnx");
        // Place the external-data marker right across the 256 KiB chunk boundary.
        let mut bytes = vec![0u8; 262_144 + 64];
        let ext_marker = b"\x0a\x08location\x12\x16encoder.int8.onnx.data";
        let boundary_offset = 262_144 - 5;
        bytes[boundary_offset..boundary_offset + ext_marker.len()].copy_from_slice(ext_marker);
        std::fs::write(&onnx_path, &bytes).unwrap();

        let refs = onnx_external_data_files(&onnx_path).unwrap();
        assert_eq!(refs, vec!["encoder.int8.onnx.data".to_string()]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn sha256_hex(data: &[u8]) -> String {
        use sha2::Digest;
        hex(&sha2::Sha256::digest(data))
    }

    /// Serves `body` once per connection. Connection 0 sends only `cut` bytes
    /// and hangs up; later ones honour `Range: bytes=N-` with a 206.
    fn flaky_server(
        body: Vec<u8>,
        cut: usize,
        connections: usize,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.tar.bz2", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for index in 0..connections {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                    .unwrap();
                let mut buf = [0u8; 4096];
                let n = std::io::Read::read(&mut stream, &mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let start = request
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("range: bytes=")
                            .map(|r| r.trim_end_matches('-').parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                requests.push(request);
                if index == 0 {
                    let _ = stream.write_all(
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len())
                            .as_bytes(),
                    );
                    let _ = stream.write_all(&body[..cut]);
                    let _ = stream.flush();
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                }
                let header = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                    body.len() - start,
                    start,
                    body.len() - 1,
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body[start..]);
                let _ = stream.flush();
            }
            requests
        });
        (url, handle)
    }

    #[test]
    fn interrupted_download_resumes_with_range_and_verifies_sha256() {
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let (url, server) = flaky_server(body.clone(), 70_000, 2);
        let tmp = fixture("resume");
        let dest = tmp.join("model.tar.bz2");
        let digest = sha256_hex(&body);
        let mut last = (0, 0);
        download_verified(
            &url,
            &dest,
            Some(Expected {
                sha256: &digest,
                size: body.len() as u64,
            }),
            &mut |received, total| last = (received, total),
            &|| false,
            std::time::Duration::from_secs(2),
        )
        .unwrap();
        let requests = server.join().unwrap();
        assert!(
            requests[1]
                .to_ascii_lowercase()
                .contains("range: bytes=70000-"),
            "second request must resume: {}",
            requests[1]
        );
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert_eq!(last, (body.len() as u64, body.len() as u64));
        assert!(!tmp.join("model.tar.bz2.part").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn checksum_mismatch_rejects_the_download_and_leaves_nothing() {
        let body = vec![7u8; 4096];
        let (url, server) = flaky_server(body.clone(), 4096, 1);
        let tmp = fixture("bad-sha");
        let dest = tmp.join("model.tar.bz2");
        let wrong = sha256_hex(b"something else");
        let error = download_verified(
            &url,
            &dest,
            Some(Expected {
                sha256: &wrong,
                size: 4096,
            }),
            &mut |_, _| {},
            &|| false,
            std::time::Duration::from_secs(2),
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(error.to_string().contains("SHA-256 mismatch"), "{error}");
        assert!(!dest.exists());
        assert!(!tmp.join("model.tar.bz2.part").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn client_errors_are_not_retried() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/missing", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut stream = accept_fixture(listener);
            let _ = std::io::Read::read(&mut stream, &mut [0; 2048]);
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        });
        let tmp = fixture("not-found");
        let error = download_to(&url, &tmp.join("x")).unwrap_err();
        server.join().unwrap();
        assert!(error.to_string().contains("404"), "{error}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn write_tar_bz2(path: &Path, entries: &[(&str, Vec<u8>)]) {
        use bzip2::write::BzEncoder;
        let file = File::create(path).unwrap();
        let mut builder = tar::Builder::new(BzEncoder::new(file, bzip2::Compression::fast()));
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, &data[..]).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn staged_install_replaces_the_model_only_when_the_new_one_is_complete() {
        let tmp = fixture("staged-install");
        let _root = TestModelRoot::new(&tmp);
        std::fs::create_dir_all(models_dir()).unwrap();
        let id = PARAKEET_TDT_V2_MODEL_ID;
        let live = model_dir_for(id);
        std::fs::create_dir_all(&live).unwrap();
        for (name, size) in [
            ("encoder.onnx", 2_000_000),
            ("decoder.onnx", 200_000),
            ("joiner.onnx", 200_000),
            ("tokens.txt", 200),
        ] {
            std::fs::write(live.join(name), vec![1u8; size]).unwrap();
        }
        assert!(is_model_installed(id));

        // An archive without a joiner must not touch the working install.
        let broken = tmp.join("broken.tar.bz2");
        write_tar_bz2(
            &broken,
            &[
                ("m/encoder.int8.onnx", vec![2u8; 2_000_000]),
                ("m/decoder.int8.onnx", vec![2u8; 200_000]),
                ("m/tokens.txt", vec![b'a'; 200]),
            ],
        );
        let extract = extract_dir_for(id);
        assert!(
            install_from_archive(id, &broken, &extract, &|| false, place_transducer, "b").is_err()
        );
        assert_eq!(std::fs::read(live.join("encoder.onnx")).unwrap()[0], 1);
        assert!(!staging_dir_for(id).exists());

        let good = tmp.join("good.tar.bz2");
        write_tar_bz2(
            &good,
            &[
                ("m/encoder.int8.onnx", vec![3u8; 2_000_000]),
                ("m/decoder.int8.onnx", vec![3u8; 200_000]),
                ("m/joiner.int8.onnx", vec![3u8; 200_000]),
                ("m/tokens.txt", vec![b'a'; 200]),
                ("m/test_wavs/0.wav", vec![0u8; 64]),
            ],
        );
        install_from_archive(
            id,
            &good,
            &extract,
            &|| false,
            place_transducer,
            "good.tar.bz2",
        )
        .unwrap();
        assert_eq!(std::fs::read(live.join("encoder.onnx")).unwrap()[0], 3);
        assert!(!live.join("test_wavs").exists());
        assert!(!staging_dir_for(id).exists() && !retired_dir_for(id).exists());
        assert_eq!(
            std::fs::read_to_string(live.join(SOURCE_MARKER)).unwrap(),
            "good.tar.bz2"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn llm_and_moonshine_archives_place_their_own_layouts() {
        let tmp = fixture("place-layouts");
        let _root = TestModelRoot::new(&tmp);
        std::fs::create_dir_all(models_dir()).unwrap();
        let qwen = tmp.join("qwen.tar.bz2");
        write_tar_bz2(
            &qwen,
            &[
                ("q/conv_frontend.onnx", vec![1u8; 200_000]),
                ("q/encoder.int8.onnx", vec![1u8; 1_200_000]),
                ("q/decoder.int8.onnx", vec![1u8; 1_200_000]),
                ("q/tokenizer/vocab.json", b"{}".to_vec()),
                ("q/tokenizer/merges.txt", b"a b".to_vec()),
                ("q/tokenizer/tokenizer_config.json", b"{}".to_vec()),
                ("q/test_wavs/en.wav", vec![0u8; 64]),
            ],
        );
        install_from_archive(
            QWEN3_ASR_MODEL_ID,
            &qwen,
            &extract_dir_for(QWEN3_ASR_MODEL_ID),
            &|| false,
            place_qwen3,
            "qwen.tar.bz2",
        )
        .unwrap();
        let dir = model_dir_for(QWEN3_ASR_MODEL_ID);
        assert!(dir.join("tokenizer/merges.txt").is_file());
        assert!(dir.join("conv_frontend.onnx").is_file());
        assert!(is_model_installed(QWEN3_ASR_MODEL_ID));

        let moon = tmp.join("moon.tar.bz2");
        write_tar_bz2(
            &moon,
            &[
                ("m/encoder_model.ort", vec![1u8; 200_000]),
                ("m/decoder_model_merged.ort", vec![1u8; 200_000]),
                ("m/tokens.txt", vec![b'a'; 200]),
                ("m/LICENSE", b"MIT".to_vec()),
            ],
        );
        install_from_archive(
            MOONSHINE_TINY_MODEL_ID,
            &moon,
            &extract_dir_for(MOONSHINE_TINY_MODEL_ID),
            &|| false,
            place_moonshine,
            "moon.tar.bz2",
        )
        .unwrap();
        assert!(is_model_installed(MOONSHINE_TINY_MODEL_ID));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn removal_and_new_installs_clear_interrupted_install_debris() {
        let tmp = fixture("debris");
        let _root = TestModelRoot::new(&tmp);
        std::fs::create_dir_all(models_dir()).unwrap();
        let id = CANARY_180M_FLASH_MODEL_ID;
        std::fs::write(models_dir().join(format!("{id}.tar.bz2.part")), b"half").unwrap();
        std::fs::write(models_dir().join(format!("{id}.tar.bz2")), b"old").unwrap();
        std::fs::create_dir_all(extract_dir_for(id).join("x")).unwrap();
        std::fs::create_dir_all(staging_dir_for(id)).unwrap();
        std::fs::create_dir_all(retired_dir_for(id)).unwrap();
        remove_model(id).unwrap();
        for path in install_artifacts(id) {
            assert!(!path.exists(), "{} survived removal", path.display());
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn replaced_archives_mark_old_installs_outdated() {
        let tmp = fixture("outdated");
        let _root = TestModelRoot::new(&tmp);
        let dir = model_dir_for(FASTCONFORMER_STREAMING_80MS_MODEL_ID);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model.onnx"), vec![0u8; 2_000_000]).unwrap();
        std::fs::write(dir.join("tokens.txt"), vec![b'a'; 200]).unwrap();
        // The fp32 install from before markers existed keeps working...
        assert!(is_model_installed(FASTCONFORMER_STREAMING_80MS_MODEL_ID));
        // ...and is offered the int8 archive.
        assert!(is_model_outdated(FASTCONFORMER_STREAMING_80MS_MODEL_ID));
        let def = model_def(FASTCONFORMER_STREAMING_80MS_MODEL_ID).unwrap();
        std::fs::write(dir.join(SOURCE_MARKER), archive_name(def.url)).unwrap();
        assert!(!is_model_outdated(FASTCONFORMER_STREAMING_80MS_MODEL_ID));

        // A pre-marker install of an unchanged entry is current.
        let v2 = model_dir_for(PARAKEET_TDT_V2_MODEL_ID);
        std::fs::create_dir_all(&v2).unwrap();
        for (name, size) in [
            ("encoder.onnx", 2_000_000),
            ("decoder.onnx", 200_000),
            ("joiner.onnx", 200_000),
            ("tokens.txt", 200),
        ] {
            std::fs::write(v2.join(name), vec![1u8; size]).unwrap();
        }
        assert!(is_model_installed(PARAKEET_TDT_V2_MODEL_ID));
        assert!(!is_model_outdated(PARAKEET_TDT_V2_MODEL_ID));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_sherpa_install_of_a_model_that_moved_to_gguf_keeps_working() {
        let tmp = fixture("legacy");
        let _root = TestModelRoot::new(&tmp);
        let id = PARAKEET_TDT_06B_MODEL_ID;
        assert_eq!(engine_kind(id), ModelKind::Ggml);
        let dir = model_dir_for(id);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, size) in [
            ("encoder.onnx", 2_000_000),
            ("decoder.onnx", 200_000),
            ("joiner.onnx", 200_000),
            ("tokens.txt", 200),
        ] {
            std::fs::write(dir.join(name), vec![1u8; size]).unwrap();
        }
        // The sherpa-onnx install still runs on sherpa-onnx...
        assert!(is_model_installed(id));
        assert_eq!(engine_kind(id), ModelKind::NemoTransducer);
        // ...and is offered the GGUF where transcribe.cpp can run.
        assert_eq!(is_model_outdated(id), super::super::ggml::cpu_supported());
        let entry = catalog().into_iter().find(|m| m.id == id).unwrap();
        assert!(entry.installed && entry.available);

        // Once the GGUF is in place, it wins.
        let mut gguf = b"GGUF".to_vec();
        gguf.resize(2_000_000, 0);
        std::fs::write(super::super::ggml::model_path(&dir), gguf).unwrap();
        let source = archive_name(model_def(id).unwrap().url);
        std::fs::write(dir.join(SOURCE_MARKER), source).unwrap();
        assert_eq!(engine_kind(id), ModelKind::Ggml);
        assert!(!is_model_outdated(id));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn llm_model_survives_missing_runtime_and_url_changes_are_outdated() {
        let tmp = fixture("llm-runtime");
        let _root = TestModelRoot::new(&tmp);
        std::fs::create_dir_all(models_dir()).unwrap();
        let llm_id = QWEN35_08B_MODEL_ID;
        let llm_dir = model_dir_for(llm_id);
        std::fs::create_dir_all(&llm_dir).unwrap();
        let mut gguf = b"GGUF".to_vec();
        gguf.resize(MODEL_MIN_BYTES as usize + 16, 0);
        std::fs::write(super::super::ggml::model_path(&llm_dir), &gguf).unwrap();
        std::fs::write(llm_dir.join(SOURCE_MARKER), model_def(llm_id).unwrap().url).unwrap();
        assert!(is_model_installed(llm_id));
        assert!(is_model_outdated(llm_id), "missing runtime needs an update");

        let ggml_id = COHERE_TRANSCRIBE_2_MODEL_ID;
        let ggml_dir = model_dir_for(ggml_id);
        std::fs::create_dir_all(&ggml_dir).unwrap();
        std::fs::write(super::super::ggml::model_path(&ggml_dir), &gguf).unwrap();
        let def = model_def(ggml_id).unwrap();
        let old_url = format!("https://example.invalid/old/{}", archive_name(def.url));
        std::fs::write(ggml_dir.join(SOURCE_MARKER), old_url).unwrap();
        assert!(is_model_outdated(ggml_id));
        std::fs::write(ggml_dir.join(SOURCE_MARKER), def.url).unwrap();
        assert!(!is_model_outdated(ggml_id));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_gguf_model_needs_its_magic_and_size() {
        let dir = std::env::temp_dir().join(format!("od-gguf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = super::super::ggml::model_path(&dir);
        let mut bytes = vec![0u8; MODEL_MIN_BYTES as usize + 16];
        std::fs::write(&path, &bytes).unwrap();
        assert!(!is_gguf_ready_in(&dir), "no magic");
        bytes[..4].copy_from_slice(b"GGUF");
        std::fs::write(&path, &bytes).unwrap();
        assert!(is_gguf_ready_in(&dir));
        std::fs::write(&path, b"GGUF").unwrap();
        assert!(!is_gguf_ready_in(&dir), "truncated");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "downloads a pinned TinyASR pack and its two helpers (39 MB)"]
    fn tiny_download_and_load() {
        let tmp = fixture("tiny-download");
        let _root = TestModelRoot::new(&tmp);
        let id = "tinyasr-en-ru-uk";
        let expected = download_size(model_def(id).unwrap());
        let mut received = 0;
        ensure_model(id, &mut |file, n, total| {
            assert_eq!(file, id);
            assert_eq!(total, expected);
            received = n;
        })
        .unwrap();
        assert_eq!(received, expected);
        assert!(is_model_installed(id));
        assert!(!is_model_outdated(id));
        let dir = model_dir_for(id);
        let engine = super::super::tiny::Tiny::load(&dir, None).unwrap();
        assert!(engine.transcribe(&[0.0; 16000], None).unwrap().is_empty());
        drop(engine);
        remove_model(id).unwrap();
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn tiny_packs_share_modes_and_require_complete_installs() {
        assert_eq!(TINY_MODELS.len(), 38);
        let mut ids = HashSet::new();
        for def in TINY_MODELS {
            assert!(ids.insert(def.id));
            assert_eq!(engine_kind(def.id), ModelKind::TinyAsr);
            assert_eq!(download_size(def), def.size_bytes + 5_814_857);
            assert_eq!(effective_language(def.id, "auto"), "auto");
            assert_eq!(streaming_language(def.id, "auto"), None);
            for &lang in def.languages.codes {
                assert_eq!(effective_language(def.id, lang), lang);
                assert_eq!(streaming_language(def.id, lang).as_deref(), Some(lang));
            }
        }
        let id = "tinyasr-hi-mr-ur";
        assert_eq!(effective_language(id, "fr"), "auto");
        assert_eq!(streaming_language(id, "fr"), None);
        let tmp = fixture("tinyasr");
        let _root = TestModelRoot::new(&tmp);
        let dir = model_dir_for(id);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["model.tzf", "silero_vad.onnx", "tinylid.bin"] {
            assert!(!is_model_installed(id));
            File::create(dir.join(name))
                .unwrap()
                .set_len(2_000_000)
                .unwrap();
        }
        assert!(
            !is_model_installed(id),
            "zero-filled files are not usable packs"
        );
        std::fs::write(dir.join(TINY_LENGTHS), "[2000000,2000000,2000000]").unwrap();
        assert!(!is_model_installed(id), "invalid file headers");
        for (file, header) in [
            ("model.tzf", "TZF3"),
            ("silero_vad.onnx", "\x08\x08\x12\x06silero"),
            ("tinylid.bin", "TLID"),
        ] {
            File::options()
                .write(true)
                .open(dir.join(file))
                .unwrap()
                .write_all(header.as_bytes())
                .unwrap();
        }
        assert!(is_model_installed(id));
        File::options()
            .write(true)
            .open(dir.join("model.tzf"))
            .unwrap()
            .set_len(1_999_999)
            .unwrap();
        assert!(!is_model_installed(id), "truncated after install");
        remove_model(id).unwrap();
        assert!(!dir.exists());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn every_catalog_entry_is_pinned_and_dispatchable() {
        for def in all_models() {
            if let Some(sha) = def.sha256 {
                assert_eq!(sha.len(), 64, "{}", def.id);
                assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()), "{}", def.id);
            }
            assert!(def.size_bytes > 0, "{}", def.id);
            if matches!(def.family, Family::TinyAsr | Family::Ggml | Family::Llm) {
                // One file from Hugging Face, pinned to a commit and a digest.
                let rest = def.url.strip_prefix("https://huggingface.co/").unwrap();
                let revision = rest.split('/').nth(3).unwrap();
                assert_eq!(rest.split('/').nth(2), Some("resolve"), "{}", def.id);
                assert_eq!(revision.len(), 40, "{}", def.id);
                assert!(
                    def.url.ends_with(if def.family == Family::TinyAsr {
                        ".tzf.gz"
                    } else {
                        ".gguf"
                    }),
                    "{}",
                    def.id
                );
                assert!(def.sha256.is_some(), "{}", def.id);
                assert!(placer_for(def.id).is_none(), "{}", def.id);
                continue;
            }
            assert!(def
                .url
                .starts_with("https://github.com/k2-fsa/sherpa-onnx/releases/download/"));
            if def.family != Family::Vad {
                assert!(placer_for(def.id).is_some(), "{}", def.id);
            }
        }
        assert_eq!(engine_kind(COHERE_TRANSCRIBE_2_MODEL_ID), ModelKind::Ggml);
        assert!(is_language_model(QWEN35_2B_MODEL_ID));
        assert!(!is_language_model(COHERE_TRANSCRIBE_2_NANO_MODEL_ID));
        // Digests the release API published must be pinned.
        for id in [
            STT_MODEL_ID,
            PARAKEET_TDT_V2_MODEL_ID,
            CANARY_180M_FLASH_MODEL_ID,
            QWEN3_ASR_MODEL_ID,
            NEMOTRON_35_STREAMING_MODEL_ID,
            VAD_MODEL_ID,
        ] {
            assert!(model_def(id).unwrap().sha256.is_some(), "{id}");
        }
        assert_eq!(engine_kind(CANARY_180M_FLASH_MODEL_ID), ModelKind::Canary);
        assert_eq!(engine_kind(QWEN3_ASR_MODEL_ID), ModelKind::Qwen3Asr);
        assert_eq!(engine_kind(MOONSHINE_TINY_MODEL_ID), ModelKind::Moonshine);
        assert_eq!(engine_kind(SENSE_VOICE_MODEL_ID), ModelKind::SenseVoice);
        assert_eq!(
            engine_kind(PARAKEET_TDT_V2_MODEL_ID),
            ModelKind::NemoTransducer
        );
        assert_eq!(
            engine_kind(PARAKEET_TDT_ULTRA_MODEL_ID),
            ModelKind::NemoTransducer
        );
        assert_eq!(
            engine_kind(PARAKEET_TDT_110M_TRANSDUCER_MODEL_ID),
            ModelKind::NemoTransducer
        );
        assert_eq!(
            engine_kind(WHISPER_DISTIL_LARGE_V35_MODEL_ID),
            ModelKind::Whisper
        );
        assert_eq!(engine_kind(STT_MODEL_ID), ModelKind::NemoCtc);
        assert!(is_streaming_model(NEMOTRON_STREAMING_EN_MODEL_ID));
        assert!(is_streaming_model(NEMOTRON_35_STREAMING_MODEL_ID));
    }

    #[test]
    fn language_setting_maps_to_what_each_model_takes() {
        assert_eq!(
            effective_language(WHISPER_DISTIL_LARGE_V35_MODEL_ID, "de"),
            "en"
        );
        assert_eq!(effective_language(WHISPER_BASE_MULTI_MODEL_ID, "de"), "de");
        assert_eq!(
            effective_language(WHISPER_BASE_MULTI_MODEL_ID, "auto"),
            "auto"
        );
        // Unsupported codes would exit the process inside sherpa-onnx.
        assert_eq!(
            effective_language(WHISPER_BASE_MULTI_MODEL_ID, "yue"),
            "auto"
        );
        assert_eq!(
            effective_language(WHISPER_SMALL_MULTI_MODEL_ID, "yue"),
            "auto"
        );
        assert_eq!(effective_language(WHISPER_TURBO_MODEL_ID, "yue"), "yue");
        assert_eq!(
            effective_language(WHISPER_BASE_MULTI_MODEL_ID, "fil"),
            "auto"
        );
        assert_eq!(effective_language(WHISPER_TURBO_MODEL_ID, ""), "auto");
        assert_eq!(effective_language(PARAKEET_TDT_06B_MODEL_ID, "de"), "auto");
        assert_eq!(effective_language(CANARY_180M_FLASH_MODEL_ID, "fr"), "fr");
        assert_eq!(
            streaming_language(NEMOTRON_35_STREAMING_MODEL_ID, "ja").as_deref(),
            Some("ja")
        );
        assert_eq!(
            streaming_language(NEMOTRON_35_STREAMING_MODEL_ID, "auto"),
            None
        );
        assert_eq!(
            streaming_language(NEMOTRON_35_STREAMING_MODEL_ID, "xx"),
            None
        );
        assert_eq!(
            streaming_language(NEMOTRON_STREAMING_EN_MODEL_ID, "de"),
            None
        );
        assert_eq!(streaming_language(QWEN3_ASR_MODEL_ID, "de"), None);
    }

    /// Hands out at most `step` bytes per read, like a pipe or a network file.
    struct ShortReads<'a> {
        data: &'a [u8],
        step: usize,
    }
    impl Read for ShortReads<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.step.min(out.len()).min(self.data.len());
            out[..n].copy_from_slice(&self.data[..n]);
            self.data = &self.data[n..];
            Ok(n)
        }
    }

    fn location_record(name: &str) -> Vec<u8> {
        let mut record = EXTERNAL_DATA_MARKER.to_vec();
        record.push(name.len() as u8);
        record.extend_from_slice(name.as_bytes());
        record
    }

    #[test]
    fn external_data_scan_finds_markers_at_every_chunk_offset() {
        const CHUNK: usize = 1024;
        let record = location_record("weights.data");
        // Every start position around the point where the old scanner stopped
        // searching (chunk end minus the overlap) and around the chunk end.
        let around = |centre: usize| centre.saturating_sub(24)..centre + 24;
        for start in around(CHUNK - EXTERNAL_DATA_SCAN_OVERLAP).chain(around(CHUNK)) {
            let mut bytes = vec![0u8; 3 * CHUNK];
            bytes[start..start + record.len()].copy_from_slice(&record);
            let refs = scan_onnx_external_data(&bytes[..], CHUNK).unwrap();
            assert_eq!(refs, vec!["weights.data".to_string()], "start={start}");
        }
    }

    #[test]
    fn external_data_scan_reads_the_tail_of_an_exact_multiple_of_the_chunk() {
        const CHUNK: usize = 1024;
        let record = location_record("tail.data");
        let mut bytes = vec![0u8; 4 * CHUNK];
        let start = bytes.len() - record.len();
        bytes[start..].copy_from_slice(&record);
        assert_eq!(
            scan_onnx_external_data(&bytes[..], CHUNK).unwrap(),
            vec!["tail.data".to_string()]
        );
        // The real file path takes the same route.
        let tmp = fixture("external-data-exact-multiple");
        std::fs::create_dir_all(&tmp).unwrap();
        let path = tmp.join("model.onnx");
        let mut file_bytes = vec![0u8; 2 * EXTERNAL_DATA_SCAN_CHUNK];
        let start = file_bytes.len() - record.len();
        file_bytes[start..].copy_from_slice(&record);
        std::fs::write(&path, &file_bytes).unwrap();
        assert_eq!(
            onnx_external_data_files(&path).unwrap(),
            vec!["tail.data".to_string()]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn external_data_scan_treats_short_reads_as_more_data() {
        const CHUNK: usize = 1024;
        let mut bytes = vec![0u8; 5 * CHUNK];
        let first = location_record("first.data");
        let second = location_record("second.data");
        bytes[100..100 + first.len()].copy_from_slice(&first);
        let late = 4 * CHUNK + 300;
        bytes[late..late + second.len()].copy_from_slice(&second);
        for step in [1, 7, 333, CHUNK - 1] {
            let reader = ShortReads { data: &bytes, step };
            assert_eq!(
                scan_onnx_external_data(reader, CHUNK).unwrap(),
                vec!["first.data".to_string(), "second.data".to_string()],
                "step={step}"
            );
        }
    }

    #[test]
    fn shared_external_weights_file_installs_once_for_encoder_and_decoder() {
        let tmp = fixture("shared-external-data");
        let extracted = tmp.join("extracted");
        let model_dir = tmp.join("installed");
        std::fs::create_dir_all(&extracted).unwrap();
        std::fs::create_dir_all(&model_dir).unwrap();
        let record = location_record("shared.weights");
        let mut onnx = vec![0u8; 4096];
        onnx[64..64 + record.len()].copy_from_slice(&record);
        std::fs::write(extracted.join("encoder.onnx"), &onnx).unwrap();
        std::fs::write(extracted.join("decoder.onnx"), &onnx).unwrap();
        std::fs::write(extracted.join("shared.weights"), vec![9u8; 2048]).unwrap();
        let mut files = Vec::new();
        collect_files(&extracted, &mut files);

        let mut installed = HashSet::new();
        for part in ["encoder.onnx", "decoder.onnx"] {
            install_external_data_for_onnx(
                "shared",
                &extracted.join(part),
                &files,
                &model_dir,
                &mut installed,
            )
            .unwrap_or_else(|e| panic!("{part}: {e}"));
        }
        assert_eq!(
            std::fs::read(model_dir.join("shared.weights")).unwrap(),
            vec![9u8; 2048]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cohere_archive_install_keeps_external_data_and_rejects_missing() {
        use bzip2::write::BzEncoder;
        use bzip2::Compression;
        use tar::Builder;

        let tmp = fixture("cohere-archive-install");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let _root = TestModelRoot::new(&tmp);

        let write_archive = |archive_path: &Path, include_external_data: bool| {
            let tar_bz2 = File::create(archive_path).unwrap();
            let enc = BzEncoder::new(tar_bz2, Compression::fast());
            let mut builder = Builder::new(enc);

            let mut append = |rel: &str, data: &[u8]| {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o644);
                header.set_cksum();
                builder.append_data(&mut header, rel, data).unwrap();
            };

            let mut encoder = vec![0u8; 1_200_000];
            let ext_marker = b"\x0a\x08location\x12\x16encoder.int8.onnx.data";
            encoder[64..64 + ext_marker.len()].copy_from_slice(ext_marker);
            append(
                "sherpa-onnx-cohere-transcribe-14-lang-int8-2026-04-01/encoder.int8.onnx",
                &encoder,
            );
            if include_external_data {
                append(
                    "sherpa-onnx-cohere-transcribe-14-lang-int8-2026-04-01/encoder.int8.onnx.data",
                    &vec![7u8; 4096],
                );
            }
            append(
                "sherpa-onnx-cohere-transcribe-14-lang-int8-2026-04-01/decoder.int8.onnx",
                &vec![0u8; 1_200_000],
            );
            append(
                "sherpa-onnx-cohere-transcribe-14-lang-int8-2026-04-01/tokens.txt",
                &[b'a'; 200],
            );
            builder.finish().unwrap();
        };

        let broken_archive = tmp.join("cohere-broken.tar.bz2");
        let extract_dir = tmp.join(".extract-cohere");
        write_archive(&broken_archive, false);
        let err = install_cohere_from_archive(
            COHERE_TRANSCRIBE_MODEL_ID,
            &broken_archive,
            &extract_dir,
            &|| false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("encoder.int8.onnx.data"));
        assert!(!is_model_installed(COHERE_TRANSCRIBE_MODEL_ID));

        let good_archive = tmp.join("cohere-good.tar.bz2");
        write_archive(&good_archive, true);
        install_cohere_from_archive(
            COHERE_TRANSCRIBE_MODEL_ID,
            &good_archive,
            &extract_dir,
            &|| false,
        )
        .unwrap();

        let installed_dir = model_dir_for(COHERE_TRANSCRIBE_MODEL_ID);
        assert!(installed_dir.join("encoder.int8.onnx").is_file());
        assert!(installed_dir.join("encoder.int8.onnx.data").is_file());
        assert!(installed_dir.join("decoder.int8.onnx").is_file());
        assert!(installed_dir.join("tokens.txt").is_file());
        assert!(is_model_installed(COHERE_TRANSCRIBE_MODEL_ID));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cancellation_aborts_immediately_and_cleans_up() {
        let tmp = fixture("cancel");
        let _root = TestModelRoot::new(&tmp);
        let is_cancelled = || true;
        let mut progress_called = false;
        let result = ensure_model_with_cancel(
            WHISPER_TINY_MODEL_ID,
            &mut |_, _, _| progress_called = true,
            &is_cancelled,
        );
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(result.is_err());
        assert!(!progress_called);
        let err_msg = result.unwrap_err().to_string();
        assert!(err_msg.contains("cancelled by user"));
    }

    #[test]
    fn whisper_turbo_install_state_detects_canonical_and_int8_files() {
        let tmp = fixture("whisper-turbo");
        let model_dir = tmp
            .join("opendictate")
            .join("models")
            .join(WHISPER_TURBO_MODEL_ID);
        std::fs::create_dir_all(&model_dir).unwrap();

        // 1. With turbo-*.int8.onnx and turbo-tokens.txt names
        std::fs::write(
            model_dir.join("turbo-encoder.int8.onnx"),
            vec![0u8; 6_000_000],
        )
        .unwrap();
        std::fs::write(
            model_dir.join("turbo-decoder.int8.onnx"),
            vec![0u8; 6_000_000],
        )
        .unwrap();
        std::fs::write(model_dir.join("turbo-tokens.txt"), vec![0u8; 500]).unwrap();

        let _root = TestModelRoot::new(&tmp);
        assert!(is_model_installed(WHISPER_TURBO_MODEL_ID));

        // 2. Also with canonical names encoder.onnx / decoder.onnx / tokens.txt
        let _ = std::fs::remove_dir_all(&model_dir);
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("encoder.onnx"), vec![0u8; 6_000_000]).unwrap();
        std::fs::write(model_dir.join("decoder.onnx"), vec![0u8; 6_000_000]).unwrap();
        std::fs::write(model_dir.join("tokens.txt"), vec![0u8; 500]).unwrap();

        assert!(is_model_installed(WHISPER_TURBO_MODEL_ID));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn whisper_turbo_archive_extraction_and_resolution() {
        use bzip2::write::BzEncoder;
        use bzip2::Compression;
        use tar::Builder;

        let tmp = fixture("whisper-turbo-archive");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let archive_path = tmp.join("whisper-turbo.tar.bz2");
        let extract_dir = tmp.join(".extract-whisper-turbo");

        // Build a mock tar.bz2 mimicking sherpa-onnx-whisper-turbo layout
        {
            let tar_bz2 = File::create(&archive_path).unwrap();
            let enc = BzEncoder::new(tar_bz2, Compression::fast());
            let mut builder = Builder::new(enc);

            // 1. Small stub unquantized encoder (< 5MB)
            let stub = vec![0u8; 700_000];
            let mut header = tar::Header::new_gnu();
            header.set_size(stub.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "sherpa-onnx-whisper-turbo/turbo-encoder.onnx",
                    &stub[..],
                )
                .unwrap();

            // 2. Full int8 encoder (6MB)
            let enc_int8 = vec![0u8; 6_000_000];
            let mut header = tar::Header::new_gnu();
            header.set_size(enc_int8.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "sherpa-onnx-whisper-turbo/turbo-encoder.int8.onnx",
                    &enc_int8[..],
                )
                .unwrap();

            // 3. Full int8 decoder (6MB)
            let dec_int8 = vec![0u8; 6_000_000];
            let mut header = tar::Header::new_gnu();
            header.set_size(dec_int8.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "sherpa-onnx-whisper-turbo/turbo-decoder.int8.onnx",
                    &dec_int8[..],
                )
                .unwrap();

            // 4. Tokens (>= 100 bytes)
            let tokens = [b'a'; 200];
            let mut header = tar::Header::new_gnu();
            header.set_size(tokens.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(
                    &mut header,
                    "sherpa-onnx-whisper-turbo/turbo-tokens.txt",
                    &tokens[..],
                )
                .unwrap();

            builder.finish().unwrap();
        }

        // Extract using our production extractor (which must create extract_dir if not present)
        extract_archive(&archive_path, &extract_dir, &|| false).unwrap();

        // Run file collection and resolution
        let mut files = Vec::new();
        collect_files(&extract_dir, &mut files);

        let find_part = |needle: &str| {
            let mut hits: Vec<_> = files
                .iter()
                .filter(|p| {
                    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                        let lower = n.to_lowercase();
                        lower.ends_with(".onnx")
                            && lower.contains(needle)
                            && valid_file_size(p, WHISPER_PART_MIN_BYTES).is_some()
                    })
                })
                .cloned()
                .collect();
            hits.sort_by_key(|p| !p.to_string_lossy().to_lowercase().contains(".int8."));
            hits.first().cloned()
        };

        let encoder = find_part("encoder").expect("must find int8 encoder");
        assert!(
            encoder
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains("turbo-encoder.int8.onnx"),
            "must pick int8 encoder, not small stub"
        );

        let decoder = find_part("decoder").expect("must find int8 decoder");
        assert!(decoder
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("turbo-decoder.int8.onnx"));

        let tokens = files
            .iter()
            .find(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    let lower = n.to_lowercase();
                    lower.contains("tokens") && lower.ends_with(".txt")
                })
            })
            .cloned()
            .expect("must find turbo-tokens.txt");

        // Install to target model directory
        let target_dir = tmp
            .join("opendictate")
            .join("models")
            .join(WHISPER_TURBO_MODEL_ID);
        std::fs::create_dir_all(&target_dir).unwrap();
        std::fs::copy(&encoder, target_dir.join("encoder.onnx")).unwrap();
        std::fs::copy(&decoder, target_dir.join("decoder.onnx")).unwrap();
        std::fs::copy(&tokens, target_dir.join("tokens.txt")).unwrap();

        let _root = TestModelRoot::new(&tmp);
        assert!(is_model_installed(WHISPER_TURBO_MODEL_ID));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_emits_initial_zero_progress_and_user_agent() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server_thread = std::thread::spawn(move || {
            let mut stream = accept_fixture(listener);
            let mut req_buf = [0u8; 2048];
            let n = std::io::Read::read(&mut stream, &mut req_buf).unwrap();
            let req_str = String::from_utf8_lossy(&req_buf[..n]);
            let expected_ua = format!("OpenDictate/{} (Desktop; Tauri)", env!("CARGO_PKG_VERSION"));
            assert!(
                req_str.contains(&format!("User-Agent: {expected_ua}"))
                    || req_str.contains(&format!("user-agent: {expected_ua}")),
                "Request missing User-Agent header: {req_str}"
            );

            let body = b"hello open dictate test payload";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                std::str::from_utf8(body).unwrap()
            );
            std::io::Write::write_all(&mut stream, response.as_bytes()).unwrap();
            std::io::Write::flush(&mut stream).unwrap();
        });

        let tmp = fixture("dl-progress");
        let dest = tmp.join("model.bin");
        let _ = std::fs::remove_dir_all(&tmp);

        let mut progress_events = Vec::new();
        let url = format!("http://127.0.0.1:{port}/model.bin");
        let result = download_to_with_progress_cancel(
            &url,
            &dest,
            &mut |received, total| progress_events.push((received, total)),
            &|| false,
        );

        server_thread.join().unwrap();
        assert!(result.is_ok(), "download failed: {:?}", result.err());

        // Verify initial 0 progress was emitted right away
        assert!(!progress_events.is_empty());
        assert_eq!(progress_events[0], (0, 31));
        assert_eq!(*progress_events.last().unwrap(), (31, 31));

        // Verify destination file exists and temp part file is gone
        assert!(dest.exists());
        let part_file = tmp.join("model.bin.part");
        assert!(!part_file.exists());
        assert_eq!(
            std::fs::read(&dest).unwrap(),
            b"hello open dictate test payload"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_cleans_up_part_file_on_cancel() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server_thread = std::thread::spawn(move || {
            let mut stream = accept_fixture(listener);
            let mut req_buf = [0u8; 2048];
            let _ = std::io::Read::read(&mut stream, &mut req_buf);

            let body = vec![b'x'; 256 * 1024]; // 256KB payload
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = std::io::Write::write_all(&mut stream, header.as_bytes());
            let _ = std::io::Write::write_all(&mut stream, &body);
        });

        let tmp = fixture("dl-cancel");
        let dest = tmp.join("model.bin");
        let _ = std::fs::remove_dir_all(&tmp);

        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let url = format!("http://127.0.0.1:{port}/model.bin");
        let result = download_to_with_progress_cancel(
            &url,
            &dest,
            &mut |received, _| {
                // Cancel once initial 0 progress is emitted
                if received == 0 {
                    cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            },
            &|| cancelled.load(std::sync::atomic::Ordering::SeqCst),
        );

        let _ = server_thread.join();
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("cancelled by user"));

        // Neither dest nor part file should exist
        assert!(!dest.exists(), "dest should not exist on cancel");
        let part_file = tmp.join("model.bin.part");
        assert!(
            !part_file.exists(),
            "part file should be cleaned up on cancel"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn download_cleans_up_part_file_on_io_error() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server_thread = std::thread::spawn(move || {
            let mut stream = accept_fixture(listener);
            let mut req_buf = [0u8; 2048];
            let _ = std::io::Read::read(&mut stream, &mut req_buf);

            let header = "HTTP/1.1 200 OK\r\nContent-Length: 50000\r\nConnection: close\r\n\r\n";
            let _ = std::io::Write::write_all(&mut stream, header.as_bytes());
            let _ = std::io::Write::write_all(&mut stream, b"incomplete");
            // Abruptly close socket by shutting down and dropping stream
            let _ = stream.shutdown(std::net::Shutdown::Both);
        });

        let tmp = fixture("dl-error");
        let dest = tmp.join("model.bin");
        let _ = std::fs::remove_dir_all(&tmp);

        let url = format!("http://127.0.0.1:{port}/model.bin");
        let result = download_to_with_progress_cancel(&url, &dest, &mut |_, _| {}, &|| false);

        let _ = server_thread.join();
        assert!(result.is_err());

        // Neither dest nor part file should exist
        assert!(!dest.exists(), "dest should not exist on error");
        let part_file = tmp.join("model.bin.part");
        assert!(
            !part_file.exists(),
            "part file should be cleaned up on error"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
