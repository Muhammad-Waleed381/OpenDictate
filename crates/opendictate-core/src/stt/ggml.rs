//! Models run by transcribe.cpp, a ggml speech engine, instead of
//! sherpa-onnx. It runs Cohere Transcribe 2, which sherpa-onnx does not.
//!
//! A model is one GGUF file, `model.gguf` in its directory.
//!
//! GPU: macOS builds compile Metal in. On Linux and Windows the `vulkan`
//! feature builds transcribe.cpp as shared libraries whose compute backends
//! (the CPU variants and Vulkan) are modules loaded at runtime from the
//! directory of the transcribe library. A machine without a Vulkan driver
//! skips the Vulkan module and runs on the CPU. See docs/GPU.md.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use transcribe_cpp::{
    Backend, Device, DeviceType, Feature, Model, ModelOptions, RunOptions, Session, TranscriptStyle,
};

use crate::error::{CoreError, Result};

/// File name of the model inside its directory.
pub const MODEL_FILE: &str = "model.gguf";

/// True when this build can run the GGUF models on a Vulkan GPU.
pub const GPU_BUILD: bool = cfg!(all(feature = "vulkan", not(target_os = "macos")));

static BACKEND_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Where the app installed the backend modules (its resource directory).
/// They normally sit next to the transcribe library and are found without
/// this; it covers a package tool that moved that library, as linuxdeploy
/// can in the AppImage. Set it before the first model load.
pub fn set_backend_dir(dir: PathBuf) {
    let _ = BACKEND_DIR.set(dir);
}

/// Loads the backend modules of a `vulkan` build, once per process, before
/// the first model load. A no-op in the static builds.
fn init_backends() -> Result<()> {
    static INIT: std::sync::OnceLock<std::result::Result<(), String>> = std::sync::OnceLock::new();
    INIT.get_or_init(|| {
        if !GPU_BUILD {
            return Ok(());
        }
        let mut result = transcribe_cpp::init_backends_default().map_err(|e| e.to_string());
        if let (Err(e), Some(dir)) = (&result, BACKEND_DIR.get()) {
            log::info!(
                "no backend modules next to the transcribe library ({e}); trying {}",
                dir.display()
            );
            result = transcribe_cpp::init_backends(dir).map_err(|e| e.to_string());
        }
        let devices: Vec<String> = transcribe_cpp::devices()
            .into_iter()
            .map(|d| format!("{} [{}] {}", d.name, d.kind, d.description))
            .collect();
        log::info!("transcribe.cpp devices: {}", devices.join("; "));
        result
    })
    .clone()
    .map_err(|e| {
        CoreError::Transcription(format!("could not load the speech engine backends: {e}"))
    })
}

/// The kind of device a model landed on ("cpu", "vulkan", ...), as the
/// Models tab names it. The backend name is ggml's, such as "Vulkan0".
fn provider_of(model: &Model) -> &'static str {
    let kind = model
        .device()
        .map(|device| device.kind)
        .unwrap_or_else(|_| model.backend());
    provider_name(&kind)
}

fn provider_name(kind: &str) -> &'static str {
    let kind = kind.to_ascii_lowercase();
    ["cpu", "vulkan", "metal", "cuda"]
        .into_iter()
        .find(|name| kind.starts_with(name))
        .unwrap_or("gpu")
}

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

/// Which GPUs a GGUF model may run on (Linux and Windows; macOS always
/// uses Metal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuPolicy {
    /// The CPU only.
    Off,
    /// A discrete GPU, else the CPU. Integrated graphics are often slower
    /// than the processor beside them: Parakeet 0.6B ran 3.9x real time on
    /// an Intel UHD 620 against 6.8x on its i5-8350U, and Whisper Turbo was
    /// slower on the GPU too. This is what the `auto` setting uses.
    DiscreteOnly,
    /// Any GPU, a discrete one first. The `vulkan` setting, for integrated
    /// graphics that are fast enough.
    Any,
}

/// The first discrete GPU the backends found.
fn discrete_gpu() -> Option<Device> {
    transcribe_cpp::devices()
        .into_iter()
        .find(|device| device.device_type == DeviceType::Gpu)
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
    /// Loads the model. A `vulkan` build tries the GPUs `gpu` allows first and
    /// falls back to the CPU when there is none or it fails. macOS always
    /// uses Metal when it can.
    pub fn load(model_dir: &Path, language: Option<String>, gpu: GpuPolicy) -> Result<Self> {
        if !cpu_supported() {
            return Err(CoreError::Transcription(
                "this model needs AVX2, FMA, F16C and BMI2 on x86 processors".to_string(),
            ));
        }
        let path = model_path(model_dir);
        if !path.is_file() {
            return Err(CoreError::Transcription(format!(
                "{MODEL_FILE} not found in {}",
                model_dir.display()
            )));
        }
        init_backends()?;
        let language = language.filter(|code| !code.is_empty() && code != "auto");
        if cfg!(target_os = "macos") {
            // Metal is compiled in on macOS and used when the GPU allows it.
            let model = load_model(&path, Backend::Auto)?;
            return Self::start(model, language, "metal");
        }
        let attempt = match gpu {
            _ if !GPU_BUILD => None,
            GpuPolicy::Off => None,
            GpuPolicy::Any => Some(load_model(&path, Backend::Auto)),
            GpuPolicy::DiscreteOnly => {
                let device = discrete_gpu();
                if device.is_none() {
                    log::info!("no discrete GPU; {} runs on the CPU", path.display());
                }
                device.map(|device| load_model_on(&path, Backend::Vulkan, Some(device)))
            }
        };
        if let Some(model) = attempt {
            match model.and_then(|model| {
                let provider = provider_of(&model);
                let engine = Self::start(model, language.clone(), provider)?;
                if provider != "cpu" {
                    // Compiles the GPU pipelines now rather than on the first
                    // dictation, and shows a driver that cannot run the model.
                    engine.warm_up()?;
                }
                Ok(engine)
            }) {
                Ok(engine) => return Ok(engine),
                Err(e) => log::warn!(
                    "GPU unavailable for {} ({e}); using the CPU",
                    path.display()
                ),
            }
        }
        let model = load_model(&path, Backend::Cpu)?;
        Self::start(model, language, "cpu")
    }

    fn start(model: Model, language: Option<String>, provider: &'static str) -> Result<Self> {
        let vocabulary = model.supports(Feature::Vocabulary);
        let style = model.supports(Feature::TranscriptStyle);
        let session = model
            .session()
            .map_err(|e| CoreError::Transcription(format!("could not start the model: {e}")))?;
        Ok(Self {
            session: Mutex::new(session),
            language,
            vocabulary,
            style,
            clean: AtomicBool::new(false),
            provider,
        })
    }

    /// Transcribes one second of silence. A decode stopped early still
    /// counts as working; only a failed run is an error.
    fn warm_up(&self) -> Result<()> {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        match session.run(&[0.0; 16_000], &RunOptions::default()) {
            Ok(_) => Ok(()),
            Err(error) if error.partial().is_some() => Ok(()),
            Err(error) => Err(CoreError::Transcription(format!(
                "warm-up run failed: {error}"
            ))),
        }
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
                _ => Err(CoreError::Transcription(format!(
                    "transcription failed: {error}"
                ))),
            },
        }
    }
}

fn load_model(path: &Path, backend: Backend) -> Result<Model> {
    load_model_on(path, backend, None)
}

fn load_model_on(path: &Path, backend: Backend, device: Option<Device>) -> Result<Model> {
    let options = ModelOptions {
        backend,
        device,
        ..Default::default()
    };
    Model::load_with(path, &options)
        .map_err(|e| CoreError::Transcription(format!("could not load {}: {e}", path.display())))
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
    fn backends_are_named_for_the_models_tab() {
        assert_eq!(provider_name("vulkan"), "vulkan");
        assert_eq!(provider_name("Vulkan0"), "vulkan");
        assert_eq!(provider_name("cpu"), "cpu");
        assert_eq!(provider_name("something-new"), "gpu");
    }

    /// Loads the backend modules; in a `vulkan` build the CPU must always
    /// register, with or without a Vulkan driver on this machine.
    #[test]
    fn backend_modules_load() {
        init_backends().unwrap();
        assert!(transcribe_cpp::backend_available(Backend::Cpu));
    }

    #[test]
    fn a_missing_model_fails_to_load() {
        let dir = std::env::temp_dir().join("opendictate-no-gguf-here");
        for gpu in [GpuPolicy::Off, GpuPolicy::DiscreteOnly, GpuPolicy::Any] {
            assert!(GgmlEngine::load(&dir, None, gpu).is_err());
        }
    }
}
