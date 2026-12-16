mod active_app;
mod audio;
mod autostart;
mod commands;
mod db;
mod dictation;
mod dock;
#[cfg(target_os = "macos")]
mod doubletap;
mod focus;
mod hotkey;
mod inject;
#[cfg(target_os = "linux")]
mod keymap;
mod media;
mod notify;
mod recordings;
mod session;
mod state;
mod tray;
mod update;
pub mod tray_icon;

use std::sync::{Arc, Mutex};

use state::AppState;
use tauri::{Manager, WindowEvent};

/// `GDK_BACKEND` as this process received it, recorded before
/// [`force_gdk_x11_backend`] replaced it. `None` until that runs.
#[cfg(target_os = "linux")]
static ORIGINAL_GDK_BACKEND: std::sync::OnceLock<Option<std::ffi::OsString>> =
    std::sync::OnceLock::new();

/// Runs OpenDictate's own windows through X11 (the dock needs absolute
/// positioning), remembering the user's value for the programs it starts.
/// Call before any thread is spawned.
#[cfg(target_os = "linux")]
pub fn force_gdk_x11_backend() {
    let _ = ORIGINAL_GDK_BACKEND.set(std::env::var_os("GDK_BACKEND"));
    std::env::set_var("GDK_BACKEND", "x11");
}

/// Gives a child process the `GDK_BACKEND` the user had, instead of the X11
/// backend this app forced on itself: an application or browser launched by a
/// voice command would otherwise run under Xwayland.
pub(crate) fn child_env(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(target_os = "linux")]
    if let Some(original) = ORIGINAL_GDK_BACKEND.get() {
        child_gdk_backend(command, original.as_deref());
    }
    command
}

#[cfg(any(target_os = "linux", test))]
fn child_gdk_backend(command: &mut std::process::Command, original: Option<&std::ffi::OsStr>) {
    match original {
        Some(value) => command.env("GDK_BACKEND", value),
        None => command.env_remove("GDK_BACKEND"),
    };
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_secs()
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::list_mics,
            commands::hold_to_talk_supported,
            commands::get_mic,
            commands::set_mic,
            commands::models_status,
            commands::models_catalog,
            commands::ensure_model,
            commands::remove_model,
            commands::start_recording,
            commands::stop_recording,
            commands::cancel_recording,
            commands::is_recording,
            commands::cancel_model_download,
            commands::play_test_sound,
            commands::reset_settings,
            commands::get_settings,
            commands::set_settings,
            commands::complete_onboarding,
            commands::get_history,
            commands::get_history_before,
            commands::search_history,
            commands::delete_history,
            commands::update_history,
            commands::clear_history,
            commands::get_history_audio,
            commands::reprocess_history,
            commands::last_active_app,
            commands::detect_active_app,
            commands::get_dictionary,
            commands::add_dictionary_word,
            commands::remove_dictionary_word,
            commands::list_snippets,
            commands::add_snippet,
            commands::update_snippet,
            commands::remove_snippet,
            commands::import_snippets,
            commands::export_snippets,
            commands::export_dictionary,
            commands::paste_clipboard,
            commands::test_snippet,
            commands::copy_text,
            commands::undo_last_insert,
            commands::warmup_model,
            update::check_for_update,
            update::install_update,
            update::open_update_page,
            commands::word_stats,
            commands::reset_word_stats,
            commands::export_history,
            commands::toggle_handsfree,
            commands::handsfree_running,
            commands::test_groq_api_key,
            commands::test_local_polish,
            commands::test_builtin_polish,
        ])
        // Must be the first plugin: it claims the instance lock before
        // anything else runs. Unix keeps its socket-based guard too (it
        // doubles as the GNOME toggle transport); this closes the gap on
        // Windows, which previously allowed any number of instances.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if args.iter().any(|arg| arg == "--toggle") {
                crate::hotkey::toggle_dictation(app);
                return;
            }
            if args.iter().any(|arg| arg == "--cancel") {
                crate::hotkey::cancel_dictation(app);
                return;
            }
            crate::tray::show_main(app);
        }))
        .setup(|app| {
            notify::init(&app.config().identifier);

            let data_dir = app.path().app_data_dir().expect("app data dir must exist");
            std::fs::create_dir_all(&data_dir)?;

            // The Vulkan build installs the GGUF engine's backend modules
            // with the app's resources (see build.rs).
            if let Ok(dir) = app.path().resource_dir() {
                opendictate_core::stt::ggml::set_backend_dir(dir);
            }

            let socket_path = data_dir.join("toggle.sock");
            if hotkey::is_another_instance(&socket_path) {
                log::info!("another instance is running; exiting");
                std::process::exit(0);
            }

            let conn = db::open(&data_dir.join("opendictate.db"))
                .map_err(|e| std::io::Error::other(format!("failed to open db: {e}")))?;
            let settings = db::load_settings(&conn);

            let state = AppState {
                sessions: Arc::new(session::SessionControl::default()),
                recording_token: Arc::new(Mutex::new(None)),
                continuous_queue: Arc::new(Mutex::new(None)),
                long_recording: Arc::new(Mutex::new(None)),
                recorder: Arc::new(opendictate_core::audio::capture::AudioRecorder::new()),
                test_mode: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                db: Arc::new(Mutex::new(conn)),
                settings: Arc::new(Mutex::new(settings.clone())),
                hotkey: Arc::new(Mutex::new(None)),
                continuous: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                stream: Arc::new(Mutex::new(None)),
                stream_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                last_inserted: Arc::new(Mutex::new(None)),
                stt_engine: Arc::new(Mutex::new(None)),
                stt_engine_load: Arc::new(Mutex::new(())),
                streaming_engine: Arc::new(Mutex::new(None)),
                caption_engine: Arc::new(Mutex::new(None)),
                caption_stream: Arc::new(Mutex::new(None)),
                caption_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                kws_engine: Arc::new(Mutex::new(None)),
                handsfree_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                handsfree_awake: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                handsfree_speaking: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user_dictation_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                streaming_rtf_x100: Arc::new(std::sync::atomic::AtomicU32::new(0)),
                gpu_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                vad: Arc::new(Mutex::new(None)),
                active_downloads: Arc::new(Mutex::new(std::collections::HashMap::new())),
                continuous_tail: Arc::new(Mutex::new(None)),
                last_active_app: Arc::new(Mutex::new(None)),
                pending_audio: Arc::new(Mutex::new(None)),
                recordings_dir: data_dir.join("recordings"),
            };
            app.manage(state);

            let handle = app.handle();
            dictation::init_status_events(handle);
            // Setup runs on the main thread, where the macOS keyboard-layout
            // API must be called.
            #[cfg(target_os = "macos")]
            inject::init_key_layout(handle);
            tray::build(handle)?;
            if let Ok(icon) =
                tauri::image::Image::from_bytes(include_bytes!("../icons/128x128.png"))
            {
                for window in app.webview_windows().values() {
                    let _ = window.set_icon(icon.clone());
                }
            }
            // A failed registration must not be silent: the most common
            // cause is a hotkey conflict, and the user needs to know the
            // app is running hotkey-less so they can pick another combo.
            if let Err(e) = hotkey::register(handle, &handle.state::<AppState>(), &settings.hotkey)
            {
                log::error!("hotkey registration failed: {e}");
                crate::notify::notify(
                    "Hotkey could not be registered",
                    &format!(
                        "{} is unavailable ({}). Open Settings to choose another combination.",
                        settings.hotkey, e
                    ),
                );
            }
            #[cfg(target_os = "linux")]
            hotkey::install_socket_toggle(handle.clone(), socket_path);
            dock::init(handle);
            // The dock must never keep the activation or the keyboard focus
            // away from the application the user is working in.
            focus::start_watchdog(handle);

            if settings.handsfree_mode {
                let state = handle.state::<AppState>();
                if let Err(error) = dictation::start_handsfree(handle, &state) {
                    log::error!("handsfree startup failed: {error}");
                    notify::notify("Handsfree could not start", &error);
                    // The preference stays on: a microphone missing at login
                    // must not turn it off for good, and the next settings
                    // save would persist that. `handsfree_active` (exposed
                    // as `handsfree_running`) says it is not running, and
                    // later settings changes retry the start.
                }
            }

            if std::env::args().any(|arg| arg == "--toggle") {
                if let Some(window) = handle.get_webview_window("main") {
                    let _ = window.hide();
                }
                hotkey::toggle_dictation(handle);
            }

            // Background maintenance: fetch the small caption engine if it is
            // missing, then measure how fast the selectable streaming STT
            // model decodes on this CPU (drives the "too slow" badge).
            let handle = handle.clone();
            std::thread::spawn(move || {
                let state = dictation::state_from_app(&handle);
                // Pre-warm the currently configured model and VAD in background
                dictation::warmup_current_model(&state);
                let polish_model = state.settings.lock().ok().and_then(|s| {
                    (s.polish_provider == "built_in").then(|| s.builtin_polish_model.clone())
                });
                if let Some(model) = polish_model {
                    if opendictate_core::stt::models::is_model_installed(&model) {
                        opendictate_core::llm::warm_up(&model);
                    }
                }

                if !opendictate_core::stt::models::is_caption_model_ready() {
                    log::info!("fetching caption model in background");
                    let _ = opendictate_core::stt::models::ensure_model(
                        opendictate_core::stt::models::CAPTION_MODEL_ID,
                        &mut |_, _, _| {},
                    );
                }
                // Benchmark the selectable streaming model whenever it is on
                // disk — independent of which model is currently selected —
                // so its Models-tab badge reflects this CPU's capability.
                use opendictate_core::stt::models;
                let streaming_id = models::PARAKEET_STREAMING_MODEL_ID;
                let version = env!("CARGO_PKG_VERSION");
                let measured = state.settings.lock().ok().and_then(|settings| {
                    (settings.streaming_rtf_version == version)
                        .then_some(settings.streaming_rtf_x100)
                });
                if let Some(rtf_x100) = measured {
                    // The benchmark loads a second copy of the model and takes
                    // every core for several seconds, so it runs once per version.
                    state
                        .streaming_rtf_x100
                        .store(rtf_x100, std::sync::atomic::Ordering::SeqCst);
                } else if models::is_model_installed(streaming_id) {
                    match opendictate_core::stt::streaming::StreamingRecognizer::benchmark_rtf(
                        &models::model_dir_for(streaming_id),
                    ) {
                        Ok(rtf) => {
                            let rtf_x100 = (rtf * 100.0) as u32;
                            state
                                .streaming_rtf_x100
                                .store(rtf_x100, std::sync::atomic::Ordering::SeqCst);
                            if let (Ok(mut settings), Ok(conn)) =
                                (state.settings.lock(), state.db.lock())
                            {
                                settings.streaming_rtf_x100 = rtf_x100;
                                settings.streaming_rtf_version = version.to_string();
                                if let Err(e) = db::save_settings(&conn, &settings) {
                                    log::warn!("could not save the streaming benchmark: {e}");
                                }
                            }
                        }
                        Err(e) => log::warn!("streaming benchmark failed: {e}"),
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| match window.label() {
            "main" => {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                    let app = window.app_handle();
                    dock::ensure_on_main(app);
                }
            }
            "dock" => match event {
                WindowEvent::CloseRequested { api, .. } => api.prevent_close(),
                WindowEvent::Moved(_)
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::Focused(_) => {
                    let app = window.app_handle();
                    dock::ensure_on_main(app);
                }
                _ => {}
            },
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_, event| {
            if let tauri::RunEvent::Exit = event {
                // The built-in polish server is a separate process.
                opendictate_core::llm::stop();
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn launched_programs_get_the_users_gdk_backend_back() {
        let env_of = |original: Option<&str>| {
            let mut command = std::process::Command::new("true");
            super::child_gdk_backend(&mut command, original.map(std::ffi::OsStr::new));
            command
                .get_envs()
                .find(|(key, _)| *key == "GDK_BACKEND")
                .map(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        };
        // Unset before the app forced X11: removed for the child.
        assert_eq!(env_of(None), Some(None));
        // The user's own value is restored, whatever it was.
        assert_eq!(env_of(Some("wayland")), Some(Some("wayland".into())));
        assert_eq!(env_of(Some("x11")), Some(Some("x11".into())));
    }
}
