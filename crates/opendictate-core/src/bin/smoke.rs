use std::time::Duration;

use opendictate_core::audio::capture::AudioRecorder;
use opendictate_core::audio::vad::{apply_vad, compute_rms, SileroVad};
use opendictate_core::stt::engine::{ModelKind, SttEngine};
use opendictate_core::stt::models::{ensure_models, is_vad_ready, stt_model_dir, vad_model_path};
use opendictate_core::stt::streaming::StreamingRecognizer;

/// `smoke file <model-dir> <kind> <wav> [language] [hotwords]` transcribes a
/// 16 kHz wav with any engine kind, without a microphone. `<kind>` is
/// whisper, nemo-ctc, transducer, omnilingual, cohere, canary, qwen3,
/// moonshine, sense-voice, tinyasr, tinyasr-live, ggml (a GGUF for transcribe.cpp), or streaming
/// (online NeMo transducer/CTC). `OPENDICTATE_GPU` takes a GPU setting
/// (off, auto, cuda, vulkan) for the offline engines; the default is off.
fn transcribe_file(args: &[String]) -> Result<(), String> {
    let [dir, kind, wav, rest @ ..] = args else {
        return Err("usage: smoke file <model-dir> <kind> <wav> [language] [hotwords]".into());
    };
    let language = rest.first().cloned();
    let hotwords = rest.get(1).map(|h| h.replace('|', "\n"));
    let wave = sherpa_onnx::Wave::read(wav).ok_or("unreadable wav")?;
    if wave.sample_rate() != 16_000 {
        return Err(format!("{wav} is {} Hz; need 16 kHz", wave.sample_rate()));
    }
    let audio = wave.samples();
    let seconds = audio.len() as f32 / 16_000.0;
    let dir = std::path::Path::new(dir);
    if kind == "streaming" || kind == "tinyasr-live" {
        let started = std::time::Instant::now();
        let recognizer = StreamingRecognizer::new_for(
            dir,
            Some(if kind == "tinyasr-live" {
                "tinyasr"
            } else {
                "nemo_transducer"
            }),
        )
        .map_err(|e| e.to_string())?;
        println!("loaded in {:?}", started.elapsed());
        let mut session =
            recognizer.create_session_with_language(hotwords.as_deref(), language.as_deref());
        let started = std::time::Instant::now();
        let mut segments = Vec::new();
        for chunk in audio.chunks(1_600) {
            recognizer.accept(&session, chunk);
            recognizer.drain(&session);
            if recognizer.is_endpoint(&session) {
                let text = recognizer.result(&session);
                if !text.is_empty() {
                    segments.push(text);
                }
                recognizer.reset(&mut session);
            }
        }
        recognizer.finish(&session);
        let text = recognizer.result(&session);
        if !text.is_empty() {
            segments.push(text);
        }
        let elapsed = started.elapsed();
        println!(
            "TRANSCRIPT: {}\n{seconds:.1} s audio in {elapsed:?} (RTF {:.2})",
            segments.join(" | "),
            elapsed.as_secs_f32() / seconds
        );
        return Ok(());
    }
    let kind = match kind.as_str() {
        "whisper" => ModelKind::Whisper,
        "nemo-ctc" => ModelKind::NemoCtc,
        "transducer" => ModelKind::NemoTransducer,
        "omnilingual" => ModelKind::OmnilingualCtc,
        "cohere" => ModelKind::CohereTranscribe,
        "canary" => ModelKind::Canary,
        "qwen3" => ModelKind::Qwen3Asr,
        "moonshine" => ModelKind::Moonshine,
        "sense-voice" => ModelKind::SenseVoice,
        "tinyasr" => ModelKind::TinyAsr,
        "ggml" => ModelKind::Ggml,
        other => return Err(format!("unknown kind '{other}'")),
    };
    let gpu = std::env::var("OPENDICTATE_GPU").unwrap_or_default();
    let provider = opendictate_core::stt::provider::resolve(&gpu);
    let started = std::time::Instant::now();
    let engine =
        SttEngine::new_with_provider(dir, kind, language, provider).map_err(|e| e.to_string())?;
    println!("loaded in {:?} on {}", started.elapsed(), engine.provider);
    // The second run shows the speed once caches and GPU pipelines are warm.
    for run in ["first", "second"] {
        let started = std::time::Instant::now();
        let text = engine
            .transcribe(audio, hotwords.as_deref())
            .map_err(|e| e.to_string())?;
        let elapsed = started.elapsed();
        println!(
            "TRANSCRIPT: {text}\n{run} run: {seconds:.1} s audio in {elapsed:?} (RTF {:.2}, beam search: {})",
            elapsed.as_secs_f32() / seconds,
            engine.uses_beam_search()
        );
    }
    Ok(())
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("install") {
        // `smoke install <model-id>`: the app's download + install path
        // (set XDG_DATA_HOME to install somewhere disposable).
        let Some(id) = args.get(2) else {
            eprintln!("usage: smoke install <model-id>");
            std::process::exit(1);
        };
        let started = std::time::Instant::now();
        let mut last = 0u64;
        let result = opendictate_core::stt::models::ensure_model(id, &mut |_, received, total| {
            if received >= last + 50_000_000 || (total > 0 && received == total) {
                last = received;
                println!("  {received} / {total}");
            }
        });
        match result {
            Ok(()) => println!(
                "installed {id} -> {} in {:?} (installed: {}, outdated: {})",
                opendictate_core::stt::models::model_dir_for(id).display(),
                started.elapsed(),
                opendictate_core::stt::models::is_model_installed(id),
                opendictate_core::stt::models::is_model_outdated(id)
            ),
            Err(e) => {
                eprintln!("FAILED: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("file") {
        if let Err(e) = transcribe_file(&args[2..]) {
            eprintln!("FAILED: {e}");
            std::process::exit(1);
        }
        return;
    }
    let record_secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5);
    let countdown_secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3);

    println!("OpenDictate smoke test — record {record_secs}s, transcribe locally");

    match run(record_secs, countdown_secs) {
        Ok(text) => {
            println!("\nTRANSCRIPT: {text}");
            if text.trim().is_empty() {
                std::process::exit(2);
            }
        }
        Err(e) => {
            eprintln!("FAILED: {e}");
            std::process::exit(1);
        }
    }
}

fn run(record_secs: u64, countdown_secs: u64) -> Result<String, String> {
    println!(
        "Models dir: {}",
        opendictate_core::stt::models::models_dir().display()
    );
    ensure_models().map_err(|e| format!("model setup failed: {e}"))?;

    println!("Input devices:");
    for (i, name) in AudioRecorder::list_input_devices().iter().enumerate() {
        println!("  {i}: {name}");
    }

    for remaining in (1..=countdown_secs).rev() {
        println!("Recording starts in {remaining}...");
        std::thread::sleep(Duration::from_secs(1));
    }

    let recorder = AudioRecorder::new();
    recorder.start().map_err(|e| e.to_string())?;
    println!("Recording now — speak a short sentence.");
    std::thread::sleep(Duration::from_secs(record_secs));
    let audio = recorder.stop().map_err(|e| e.to_string())?;

    let rms = compute_rms(&audio);
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    println!(
        "Captured {} samples at 16 kHz (RMS {rms:.4}, peak {peak:.4})",
        audio.len()
    );
    if audio.len() < (16000 * record_secs / 2) as usize {
        return Err(format!(
            "captured too little audio ({} samples); is the microphone working?",
            audio.len()
        ));
    }

    let silero = if is_vad_ready() {
        Some(SileroVad::new(&vad_model_path()).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let vad_result = apply_vad(&audio, silero.as_ref(), 0.5);
    if !vad_result.has_speech {
        return Err(format!(
            "no speech detected (RMS {rms:.4}); speak during the recording window"
        ));
    }
    println!(
        "VAD: {} ms of speech ({} samples)",
        vad_result.speech_duration_ms,
        vad_result.trimmed_audio.len()
    );

    let engine =
        SttEngine::new(&stt_model_dir(), ModelKind::NemoCtc, None).map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    let text = engine
        .transcribe(&vad_result.trimmed_audio, None)
        .map_err(|e| e.to_string())?;
    println!("Transcribed in {:?}", started.elapsed());

    Ok(text)
}
