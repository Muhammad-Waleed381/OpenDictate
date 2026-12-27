//! The built-in AI polish. A small language model runs in llama.cpp's
//! `llama-server`, started as a helper process on 127.0.0.1 and spoken to
//! over its OpenAI-compatible API.
//!
//! It is a separate process because llama.cpp and transcribe.cpp (the GGUF
//! speech engine) each link their own copy of ggml, and the two copies cannot
//! share one binary. The server comes from llama.cpp's own release builds,
//! pinned by checksum and downloaded with the first language model.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::{CoreError, Result};
use crate::stt::models;

/// The llama.cpp release the app downloads.
const BUILD: &str = "b13171";

struct Asset {
    /// The platform part of the release file name.
    name: &'static str,
    sha256: &'static str,
    size: u64,
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const ASSET: Option<Asset> = Some(Asset {
    name: "ubuntu-x64.tar.gz",
    sha256: "9dfd06783e12d2d03db426fa77497f380acea847b8b3ce1c24b9d6b11b401e9b",
    size: 23_947_989,
});
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const ASSET: Option<Asset> = Some(Asset {
    name: "ubuntu-arm64.tar.gz",
    sha256: "3e4742f96a224d3e28f5eddb9e35dbe69927e63f9abde50fd42231038c4e237d",
    size: 19_460_825,
});
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const ASSET: Option<Asset> = Some(Asset {
    name: "macos-arm64.tar.gz",
    sha256: "2aabc6be47f7287c30c734c6af2118a765b8e1db17bde84af3a34c134561d84b",
    size: 17_281_988,
});
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
const ASSET: Option<Asset> = Some(Asset {
    name: "macos-x64.tar.gz",
    sha256: "bae9cd399cb4d676a85c736edbc7c0ef4e186a5be615efd0b8d17bdaaff04b86",
    size: 12_864_698,
});
#[cfg(all(windows, target_arch = "x86_64"))]
const ASSET: Option<Asset> = Some(Asset {
    name: "win-cpu-x64.zip",
    sha256: "5d91f747a77f5418ba825ec7f6b7a51c31fdbada720a51ad6ba3c3982525fbef",
    size: 25_741_203,
});
#[cfg(all(windows, target_arch = "aarch64"))]
const ASSET: Option<Asset> = Some(Asset {
    name: "win-cpu-arm64.zip",
    sha256: "ce9979d10ef19cda45ffcec16fe32ccb390ab25b3316ddf2ccf4246cbbd12c98",
    size: 13_681_975,
});
#[cfg(not(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, any(target_arch = "x86_64", target_arch = "aarch64")),
)))]
const ASSET: Option<Asset> = None;

const SERVER_EXE: &str = if cfg!(windows) {
    "llama-server.exe"
} else {
    "llama-server"
};

/// Long enough for a 2B model to load from a slow disk.
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// The server unloads the model after this long without a request and loads
/// it again for the next one, so an idle app does not hold the memory.
const SLEEP_IDLE_SECONDS: &str = "600";
/// Room for a long dictation, the instructions and the answer.
const CONTEXT_TOKENS: &str = "8192";

/// llama.cpp publishes a server for this platform.
pub fn runtime_supported() -> bool {
    ASSET.is_some()
}

pub fn runtime_download_size() -> u64 {
    ASSET.as_ref().map_or(0, |asset| asset.size)
}

fn runtime_dir() -> PathBuf {
    models::models_dir().join(format!("llama-server-{BUILD}"))
}

pub fn is_runtime_ready() -> bool {
    runtime_dir().join(SERVER_EXE).is_file()
}

/// Downloads and unpacks the server for this platform.
pub fn install_runtime(
    on_progress: &mut dyn FnMut(u64, u64),
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let asset = ASSET.as_ref().ok_or_else(|| {
        CoreError::Download("the built-in AI polish is not available on this platform".into())
    })?;
    let url = format!(
        "https://github.com/ggml-org/llama.cpp/releases/download/{BUILD}/llama-{BUILD}-bin-{}",
        asset.name
    );
    let base = models::models_dir();
    let archive = base.join(format!(".llama-server-{BUILD}.download"));
    let staging = base.join(format!(".llama-server-{BUILD}.staging"));
    let _ = std::fs::remove_dir_all(&staging);
    let result = (|| {
        log::info!("downloading {url}");
        models::download_verified(
            &url,
            &archive,
            Some(models::Expected {
                sha256: asset.sha256,
                size: asset.size,
            }),
            on_progress,
            is_cancelled,
            models::DOWNLOAD_INACTIVITY,
        )?;
        if is_cancelled() {
            return Err(models::cancelled_error());
        }
        install_from_archive(
            &archive,
            &staging,
            asset.name.ends_with(".zip"),
            &runtime_dir(),
        )
    })();
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&staging);
    result?;
    remove_other_builds(&base);
    log::info!(
        "installed llama-server {BUILD} -> {}",
        runtime_dir().display()
    );
    Ok(())
}

/// Unpacks `archive` into `staging` and moves the folder holding the server
/// to `live`. The archives keep everything in one folder (its name has
/// varied), with the libraries next to the program.
fn install_from_archive(archive: &Path, staging: &Path, zip: bool, live: &Path) -> Result<()> {
    unpack(archive, staging, zip)?;
    let mut files = Vec::new();
    models::collect_files(staging, &mut files);
    let exe = files
        .iter()
        .find(|path| path.file_name().is_some_and(|name| name == SERVER_EXE))
        .ok_or_else(|| {
            CoreError::Download(format!(
                "{SERVER_EXE} is missing from {}",
                archive.display()
            ))
        })?;
    let folder = exe.parent().unwrap_or(staging);
    if live.exists() {
        std::fs::remove_dir_all(live).map_err(CoreError::Io)?;
    }
    std::fs::rename(folder, live).map_err(CoreError::Io)
}

fn unpack(archive: &Path, dest: &Path, zip: bool) -> Result<()> {
    let failed = |e: &dyn std::fmt::Display| {
        CoreError::Download(format!("could not unpack {}: {e}", archive.display()))
    };
    std::fs::create_dir_all(dest).map_err(CoreError::Io)?;
    let file = std::fs::File::open(archive).map_err(CoreError::Io)?;
    if zip {
        // `extract` refuses entries that would land outside `dest`.
        zip::ZipArchive::new(file)
            .and_then(|mut zip| zip.extract(dest))
            .map_err(|e| failed(&e))
    } else {
        // So does `unpack`, for `..` paths and links.
        tar::Archive::new(flate2::read::GzDecoder::new(file))
            .unpack(dest)
            .map_err(|e| failed(&e))
    }
}

/// Deletes the server once no language model is left to run.
pub fn remove_runtime() {
    stop();
    match std::fs::remove_dir_all(runtime_dir()) {
        Ok(()) => log::info!("removed llama-server {BUILD}"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("could not remove llama-server: {e}"),
    }
}

/// Servers from earlier app versions.
fn remove_other_builds(base: &Path) {
    let current = format!("llama-server-{BUILD}");
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("llama-server-b") && name != current {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

struct Server {
    child: Child,
    port: u16,
    api_key: String,
    model_id: String,
}

/// Where to send chat requests.
pub struct Endpoint {
    /// The OpenAI-compatible base URL, ending in `/v1`.
    pub url: String,
    pub api_key: String,
}

impl Server {
    fn endpoint(&self) -> Endpoint {
        Endpoint {
            url: format!("http://127.0.0.1:{}/v1", self.port),
            api_key: self.api_key.clone(),
        }
    }
}

static SERVER: Mutex<Option<Server>> = Mutex::new(None);

/// The running server for `model_id`, started (or restarted with another
/// model) when needed. Blocks while the model loads.
pub fn endpoint(model_id: &str) -> Result<Endpoint> {
    let mut server = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(running) = server.as_mut() {
        if running.model_id == model_id && matches!(running.child.try_wait(), Ok(None)) {
            return Ok(running.endpoint());
        }
    }
    if let Some(old) = server.take() {
        kill(old);
    }
    let started = start(model_id)?;
    let endpoint = started.endpoint();
    *server = Some(started);
    Ok(endpoint)
}

/// Starts the server in the background so the first polish does not wait for
/// the model to load.
pub fn warm_up(model_id: &str) {
    let model_id = model_id.to_string();
    let _ = std::thread::Builder::new()
        .name("opendictate-llm-warmup".into())
        .spawn(move || {
            if let Err(e) = endpoint(&model_id) {
                log::warn!("could not start the built-in polish model: {e}");
            }
        });
}

/// Stops the server if it runs `model_id`.
pub fn stop_serving(model_id: &str) {
    let mut server = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    if server.as_ref().is_some_and(|s| s.model_id == model_id) {
        if let Some(old) = server.take() {
            kill(old);
        }
    }
}

/// Stops the server. Call when the app quits.
pub fn stop() {
    let mut server = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = server.take() {
        kill(old);
    }
}

fn kill(mut server: Server) {
    let _ = server.child.kill();
    let _ = server.child.wait();
    let _ = std::fs::remove_file(pid_file());
    log::info!("stopped llama-server");
}

fn start(model_id: &str) -> Result<Server> {
    let fail = |message: String| CoreError::Transcription(message);
    if !models::is_language_model(model_id) {
        return Err(fail(format!("'{model_id}' is not a polish model")));
    }
    if !models::is_model_installed(model_id) {
        return Err(fail(format!(
            "the polish model '{model_id}' is not downloaded; download it in the Models tab"
        )));
    }
    if !is_runtime_ready() {
        return Err(fail(
            "the built-in polish runtime is missing; open Models and update the polish model"
                .into(),
        ));
    }
    stop_orphan();
    let model = crate::stt::ggml::model_path(&models::model_dir_for(model_id));
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .map_err(CoreError::Io)?
        .port();
    let api_key = new_api_key();
    let log_path = models::models_dir().join("llama-server.log");
    let log = std::fs::File::create(&log_path).map_err(CoreError::Io)?;
    let mut command = Command::new(runtime_dir().join(SERVER_EXE));
    command
        .arg("--model")
        .arg(&model)
        .args(["--host", "127.0.0.1", "--port", &port.to_string()])
        .args(["--ctx-size", CONTEXT_TOKENS, "--parallel", "1"])
        // Qwen3.5 thinks before it answers unless told not to; polish needs
        // the answer only, quickly.
        .args(["--reasoning", "off"])
        .args(["--sleep-idle-seconds", SLEEP_IDLE_SECONDS])
        .arg("--no-webui")
        // No web page may call it, and other programs need the key, which
        // the environment keeps out of the process list.
        .args(["--cors-origins", "localhost"])
        .env("LLAMA_API_KEY", &api_key)
        .current_dir(runtime_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone().map_err(CoreError::Io)?))
        .stderr(Stdio::from(log));
    hide_window(&mut command);
    log::info!(
        "starting llama-server with {} on port {port}",
        model.display()
    );
    let child = command
        .spawn()
        .map_err(|e| fail(format!("could not start llama-server: {e}")))?;
    let _ = std::fs::write(pid_file(), child.id().to_string());
    let mut server = Server {
        child,
        port,
        api_key,
        model_id: model_id.to_string(),
    };
    match wait_until_ready(&mut server, &log_path) {
        Ok(()) => Ok(server),
        Err(e) => {
            kill(server);
            Err(e)
        }
    }
}

fn wait_until_ready(server: &mut Server, log_path: &Path) -> Result<()> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(2)))
        .http_status_as_error(false)
        .build()
        .new_agent();
    let health = format!("http://127.0.0.1:{}/health", server.port);
    let started = Instant::now();
    loop {
        if let Ok(Some(status)) = server.child.try_wait() {
            return Err(CoreError::Transcription(format!(
                "llama-server exited ({status}): {}",
                log_tail(log_path)
            )));
        }
        // 503 while the model loads, 200 once it can answer.
        if agent
            .get(&health)
            .call()
            .is_ok_and(|resp| resp.status().is_success())
        {
            log::info!("llama-server ready in {:?}", started.elapsed());
            return Ok(());
        }
        if started.elapsed() > START_TIMEOUT {
            return Err(CoreError::Transcription(format!(
                "llama-server did not get ready within {START_TIMEOUT:?}: {}",
                log_tail(log_path)
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The last lines the server logged, for error messages.
fn log_tail(path: &Path) -> String {
    let mut text = String::new();
    if let Ok(mut file) = std::fs::File::open(path) {
        let len = file.metadata().map_or(0, |m| m.len());
        let _ = file.seek(SeekFrom::Start(len.saturating_sub(2048)));
        let mut bytes = Vec::new();
        let _ = file.read_to_end(&mut bytes);
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join(" / ")
}

/// Unguessable enough for a key that only guards a port on 127.0.0.1.
fn new_api_key() -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(std::process::id().to_le_bytes());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    hasher.update(now.as_nanos().to_le_bytes());
    let local = 0u8;
    hasher.update((&local as *const u8 as usize).to_le_bytes());
    hasher.update(format!("{:?}", Instant::now()).as_bytes());
    hasher
        .finalize()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Holds the server's process id while it runs, so a server left behind by a
/// crashed app can be stopped on the next start.
fn pid_file() -> PathBuf {
    models::models_dir().join("llama-server.pid")
}

fn stop_orphan() {
    let path = pid_file();
    let Some(pid) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
    else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    if is_llama_server(pid) {
        log::info!("stopping llama-server {pid} left by an earlier run");
        kill_pid(pid);
    }
}

#[cfg(unix)]
fn is_llama_server(pid: u32) -> bool {
    let mut command = Command::new("ps");
    command.args(["-p", &pid.to_string(), "-o", "comm="]);
    command.output().is_ok_and(|out| {
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .ends_with(SERVER_EXE)
    })
}

#[cfg(unix)]
fn kill_pid(pid: u32) {
    let _ = Command::new("kill").arg(pid.to_string()).status();
}

#[cfg(windows)]
fn is_llama_server(pid: u32) -> bool {
    let mut command = Command::new("tasklist");
    command.args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]);
    hide_window(&mut command);
    command.output().is_ok_and(|out| {
        String::from_utf8_lossy(&out.stdout)
            .to_ascii_lowercase()
            .contains(SERVER_EXE)
    })
}

#[cfg(windows)]
fn kill_pid(pid: u32) {
    let mut command = Command::new("taskkill");
    command.args(["/PID", &pid.to_string(), "/F"]);
    hide_window(&mut command);
    let _ = command.status();
}

#[cfg(not(any(unix, windows)))]
fn is_llama_server(_pid: u32) -> bool {
    false
}

#[cfg(not(any(unix, windows)))]
fn kill_pid(_pid: u32) {}

/// A console program started from a GUI app opens a console window on
/// Windows unless told not to.
fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_differ() {
        let a = new_api_key();
        assert_eq!(a.len(), 32);
        assert_ne!(a, new_api_key());
    }

    #[test]
    fn a_missing_model_is_reported() {
        let err = endpoint("qwen3.5-0.8b-not-a-model").err().unwrap();
        assert!(err.to_string().contains("not a polish model"));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("od-llm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_tar_archive_installs_the_folder_holding_the_server() {
        let dir = scratch("tar");
        let archive = dir.join("server.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(
                std::fs::File::create(&archive).unwrap(),
                flate2::Compression::fast(),
            );
            let mut tar = tar::Builder::new(gz);
            for (name, mode) in [(SERVER_EXE, 0o755), ("libllama.so", 0o644)] {
                let mut header = tar::Header::new_gnu();
                header.set_size(4);
                header.set_mode(mode);
                header.set_cksum();
                tar.append_data(&mut header, format!("llama-b1/{name}"), &b"test"[..])
                    .unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
        }
        let live = dir.join("llama-server-b1");
        install_from_archive(&archive, &dir.join("staging"), false, &live).unwrap();
        assert!(live.join(SERVER_EXE).is_file());
        assert!(live.join("libllama.so").is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(live.join(SERVER_EXE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111, "the server must stay executable");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zip_archive_installs_and_one_without_the_server_fails() {
        use std::io::Write;
        let dir = scratch("zip");
        let write_zip = |path: &Path, names: &[&str]| {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
            for name in names {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(b"test").unwrap();
            }
            zip.finish().unwrap();
        };
        let good = dir.join("good.zip");
        write_zip(&good, &[SERVER_EXE, "ggml.dll"]);
        let live = dir.join("live");
        install_from_archive(&good, &dir.join("staging"), true, &live).unwrap();
        assert!(live.join(SERVER_EXE).is_file());
        assert!(live.join("ggml.dll").is_file());

        let bad = dir.join("bad.zip");
        write_zip(&bad, &["readme.txt"]);
        let err = install_from_archive(&bad, &dir.join("staging2"), true, &dir.join("live2"))
            .unwrap_err();
        assert!(err.to_string().contains("missing"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_tail_keeps_the_last_lines() {
        let dir = std::env::temp_dir().join(format!("od-llm-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("server.log");
        std::fs::write(&path, "one\n\ntwo\nthree\nfour\nfive\n").unwrap();
        assert_eq!(log_tail(&path), "two / three / four / five");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
