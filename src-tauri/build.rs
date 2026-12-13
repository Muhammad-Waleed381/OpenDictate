use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=OPENDICTATE_LINUX_RPATH");
    // Linux GPU builds: the shared sherpa-onnx/onnxruntime libraries install
    // to a fixed directory via bundle.linux.deb.files, and CI exports this
    // env var so the binary carries a matching rpath. Unset everywhere else
    // (default builds, other platforms), so this is a no-op for them.
    #[cfg(target_os = "linux")]
    {
        if let Ok(dir) = std::env::var("OPENDICTATE_LINUX_RPATH") {
            if !dir.is_empty() {
                // -bins targets the executable specifically; the plain
                // variant is kept for toolchain differences.
                println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{dir}");
                println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
            }
        }
    }
    stage_gguf_runtime();
    link_clang_runtime();
    tauri_build::build()
}

/// macOS: links clang's runtime library for `__isPlatformVersionAtLeast`.
///
/// ggml's Metal code checks `@available(macOS 15, ...)`, which clang turns
/// into calls to that function when the app targets an older macOS (10.15).
/// Rust's std defines it, but the release profile's fat LTO drops it as
/// unused by Rust, and the link then fails with an undefined symbol. The
/// archive's member is only pulled in when the symbol is still missing, so
/// builds where std keeps it are unaffected.
fn link_clang_runtime() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    println!("cargo:rerun-if-env-changed=CC");
    let clang = std::env::var("CC").unwrap_or_else(|_| "clang".into());
    let output = |args: &[&str]| {
        std::process::Command::new(&clang)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    // `-print-runtime-dir` names lib/darwin directly; older clangs only list
    // the resource directory among their search paths.
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = output(&["-print-runtime-dir"]) {
        dirs.push(PathBuf::from(dir.trim()));
    }
    if let Some(text) = output(&["--print-search-dirs"]) {
        for line in text.lines() {
            if let Some(paths) = line.strip_prefix("libraries: =") {
                dirs.extend(paths.split(':').map(|p| Path::new(p).join("lib/darwin")));
            }
        }
    }
    match dirs.iter().map(|d| d.join("libclang_rt.osx.a")).find(|p| p.is_file()) {
        Some(archive) => println!("cargo:rustc-link-arg={}", archive.display()),
        None => println!(
            "cargo:warning=libclang_rt.osx.a not found next to {clang}; a release build may fail to link __isPlatformVersionAtLeast"
        ),
    }
}

/// The `vulkan` build links transcribe.cpp (the GGUF speech engine) as shared
/// libraries, with its compute backends as modules it loads at runtime. This
/// copies them to `gguf-runtime/`, which `bundle.resources` installs:
///
/// - Windows: next to the executable, where Windows finds the DLLs.
/// - Linux: in the resource directory, `/usr/lib/OpenDictate` (the AppImage
///   has the same tree), which the RUNPATH below names.
///
/// Other builds link transcribe.cpp statically and leave the folder empty,
/// which the bundler skips. It must exist either way, since the resource
/// entry names it.
fn stage_gguf_runtime() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let stage = manifest_dir.join("gguf-runtime");
    std::fs::create_dir_all(&stage).expect("create gguf-runtime");

    // Set by the transcribe-cpp crate in its shared builds only.
    println!("cargo:rerun-if-env-changed=DEP_TRANSCRIBE_CPP_RUNTIME_DIR");
    println!("cargo:rerun-if-env-changed=DEP_TRANSCRIBE_CPP_MODULE_DIR");
    let mut dirs = Vec::new();
    for var in ["DEP_TRANSCRIBE_CPP_RUNTIME_DIR", "DEP_TRANSCRIBE_CPP_MODULE_DIR"] {
        if let Some(dir) = std::env::var_os(var) {
            let dir = PathBuf::from(dir);
            println!("cargo:rerun-if-changed={}", dir.display());
            dirs.push(dir);
        }
    }
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let mut wanted = std::collections::BTreeMap::new();
    for dir in &dirs {
        if !dir.is_dir() {
            panic!("transcribe.cpp runtime folder {} is missing", dir.display());
        }
        wanted.extend(runtime_files(dir, windows));
    }
    if !dirs.is_empty() && wanted.is_empty() {
        panic!("no transcribe.cpp libraries found in {dirs:?}");
    }

    // Remove what this build does not ship, so a library from an earlier
    // build never reaches an installer.
    for entry in std::fs::read_dir(&stage).expect("read gguf-runtime").flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !wanted.contains_key(&name) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    for (name, path) in &wanted {
        let dest = stage.join(name);
        // Copies the file a version link points to, under the link's name,
        // with its time: tauri-build reruns this script when a resource is
        // newer than the last run, so a fresh time would rebuild every time.
        let source = std::fs::metadata(path).expect("read a transcribe.cpp library");
        let current = std::fs::metadata(&dest).ok();
        if current.is_some_and(|c| c.len() == source.len() && c.modified().ok() == source.modified().ok()) {
            continue;
        }
        std::fs::copy(path, &dest)
            .unwrap_or_else(|e| panic!("copy {} to {}: {e}", path.display(), dest.display()));
        if let Ok(modified) = source.modified() {
            let _ = std::fs::File::options()
                .write(true)
                .open(&dest)
                .and_then(|f| f.set_modified(modified));
        }
    }
    if wanted.is_empty() {
        return;
    }

    // The executable finds libtranscribe in the resource directory; the
    // AppImage's linuxdeploy may set its own path and copy the library to
    // usr/lib, and the app then points the engine at the modules (see
    // `stt::ggml::set_backend_dir`). `cargo run` and `cargo test` find the
    // libraries through LD_LIBRARY_PATH.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN/../lib/OpenDictate");
    }
}

/// The files of a transcribe.cpp install folder needed at runtime, by the
/// name to install them under.
///
/// Windows: every DLL. Linux: the backend modules (`libggml-cpu-haswell.so`)
/// and each versioned library under the name programs load it by. CMake
/// installs `libggml-base.so` -> `libggml-base.so.1` -> `libggml-base.so.1.1.0`,
/// and the middle name, the link to the real file, is the SONAME. The bare
/// `.so` link only matters for linking.
fn runtime_files(dir: &Path, windows: bool) -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();
    let mut linked = Vec::new();
    let entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read the transcribe.cpp install")
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    for (name, path) in &entries {
        if windows {
            if name.to_ascii_lowercase().ends_with(".dll") {
                files.push((name.clone(), path.clone()));
            }
            continue;
        }
        if !name.starts_with("lib") || !name.contains(".so") {
            continue;
        }
        match std::fs::read_link(path) {
            // A link to a real file: the SONAME.
            Ok(target) => {
                if dir.join(&target).symlink_metadata().is_ok_and(|m| m.is_file()) {
                    files.push((name.clone(), path.clone()));
                    linked.push(target.to_string_lossy().into_owned());
                }
            }
            Err(_) => files.push((name.clone(), path.clone())),
        }
    }
    // A real file some link names is installed under that link's name.
    files.retain(|(name, _)| !linked.contains(name));
    files
}
