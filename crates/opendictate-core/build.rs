//! Build script of the core crate. See `link_clang_runtime`.

use std::path::{Path, PathBuf};

fn main() {
    link_clang_runtime();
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
        // Passed to every final link that uses this crate (the app, its
        // tests, `smoke`), not bundled into the rlib.
        Some(archive) => {
            let dir = archive.parent().expect("archive has a folder");
            println!("cargo:rustc-link-search=native={}", dir.display());
            println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
        }
        None => println!(
            "cargo:warning=libclang_rt.osx.a not found next to {clang}; a release build may fail to link __isPlatformVersionAtLeast"
        ),
    }
}
