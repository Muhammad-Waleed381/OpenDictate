//! Models run by transcribe.cpp, a ggml speech engine, instead of
//! sherpa-onnx. It runs Cohere Transcribe 2, which sherpa-onnx does not.
//!
//! A model is one GGUF file, `model.gguf` in its directory.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use transcribe_cpp::{Feature, Model, RunOptions, Session, TranscriptStyle};

use crate::error::{CoreError, Result};

/// File name of the model inside its directory.
pub const MODEL_FILE: &str = "model.gguf";

/// Whether this computer can run the engine.
///
/// The x86 builds are compiled for the AVX2 generation (Intel Haswell and
/// AMD Excavator, 2013 onward and nearly every PC sold since), so that they
/// do not crawl on the scalar code paths. Older processors would crash on
/// the first instruction they lack, so their models are shown as unavailable.
pub fn cpu_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
            && std::arch::is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

pub fn model_path(model_dir: &Path) -> PathBuf {
    model_dir.join(MODEL_FILE)
}

pub struct GgmlEngine {
    // The session borrows nothing from the model: both are reference counted
    // handles, and the session keeps the model alive.
    session: Mutex<Session>,
    /// `None` lets the model detect the language.
    language: Option<String>,
    vocabulary: bool,
    style: bool,
    clean: AtomicBool,
    pub provider: &'static str,
}

impl GgmlEngine {
    pub fn load(model_dir: &Path, language: Option<String>) -> Result<Self> {
        if !cpu_supported() {
            return Err(CoreError::Transcription(
                "this model needs a processor with AVX2 (2013 or newer)".to_string(),
            ));
        }
        let path = model_path(model_dir);
        if !path.is_file() {
            return Err(CoreError::Transcription(format!(
                "{MODEL_FILE} not found in {}",
                model_dir.display()
            )));
        }
        let model = Model::load(&path)
            .map_err(|e| CoreError::Transcription(format!("could not load {}: {e}", path.display())))?;
        let vocabulary = model.supports(Feature::Vocabulary);
        let style = model.supports(Feature::TranscriptStyle);
        let session = model
            .session()
            .map_err(|e| CoreError::Transcription(format!("could not start the model: {e}")))?;
        let language = language.filter(|code| !code.is_empty() && code != "auto");
        Ok(Self {
            session: Mutex::new(session),
            language,
            vocabulary,
            style,
            clean: AtomicBool::new(false),
            // Metal is compiled in on macOS and used when the GPU allows it.
            provider: if cfg!(target_os = "macos") { "metal" } else { "cpu" },
        })
    }

    /// Whether the model can leave out fillers, repetitions and false starts.
    pub fn supports_clean_transcript(&self) -> bool {
        self.style
    }

    /// Leave out fillers ("um", "uh"), repetitions and false starts, for
    /// models that can.
    pub fn set_clean_transcript(&self, clean: bool) {
        self.clean.store(clean, Ordering::Relaxed);
    }

    /// Transcribes 16 kHz mono audio. Long audio is split by the engine.
    pub fn transcribe(&self, audio: &[f32], hotwords: Option<&str>) -> Result<String> {
        let mut options = RunOptions {
            language: self.language.clone(),
            ..Default::default()
        };
        if self.style {
            options.transcript_style = if self.clean.load(Ordering::Relaxed) {
                TranscriptStyle::Clean
            } else {
                TranscriptStyle::Verbatim
            };
        }
        if self.vocabulary {
            options.vocabulary = vocabulary(hotwords);
        }
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        match session.run(audio, &options) {
            Ok(result) => Ok(result.text.trim().to_string()),
            // A decode stopped for running long or repeating itself keeps
            // what it wrote before; that beats losing the whole dictation.
            Err(error) => match error.partial() {
                Some(partial) if !partial.text.trim().is_empty() => {
                    log::warn!("transcription stopped early ({error}); keeping what was decoded");
                    Ok(partial.text.trim().to_string())
                }
                _ => Err(CoreError::Transcription(format!("transcription failed: {error}"))),
            },
        }
    }
}

/// The dictionary as a list of terms. Hotwords arrive one per line, each
/// optionally followed by ` :<boost>`.
fn vocabulary(hotwords: Option<&str>) -> Vec<String> {
    hotwords
        .unwrap_or_default()
        .lines()
        .map(|line| line.split(" :").next().unwrap_or_default().trim())
        .filter(|term| !term.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_terms_become_a_vocabulary_list() {
        assert_eq!(
            vocabulary(Some("OpenDictate :2.0\nKubernetes\n\n")),
            ["OpenDictate", "Kubernetes"]
        );
        assert!(vocabulary(None).is_empty());
    }

    #[test]
    fn a_missing_model_fails_to_load() {
        let dir = std::env::temp_dir().join("opendictate-no-gguf-here");
        assert!(GgmlEngine::load(&dir, None).is_err());
    }
}
