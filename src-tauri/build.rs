use std::path::PathBuf;
use std::process::Command;

fn main() {
    compile_video_mux();
    tauri_build::build();
}

/// Compile the AVFoundation muxer sidecar once. It is bundled by Tauri as an
/// external binary, so the shipped app does not depend on ffmpeg.
fn compile_video_mux() {
    println!("cargo:rerun-if-changed=swift/VideoMux.swift");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let source = manifest.join("swift/VideoMux.swift");
    if !source.is_file() {
        return;
    }
    let target = std::env::var("TARGET").unwrap_or_else(|_| "aarch64-apple-darwin".into());
    let binaries = manifest.join("binaries");
    let _ = std::fs::create_dir_all(&binaries);
    let output = binaries.join(format!("video-mux-{target}"));
    let stale = std::fs::metadata(&output)
        .and_then(|meta| meta.modified())
        .ok()
        .zip(
            std::fs::metadata(&source)
                .and_then(|meta| meta.modified())
                .ok(),
        )
        .map(|(out, src)| src > out)
        .unwrap_or(true);
    if stale {
        let status = Command::new("/usr/bin/swiftc")
            .arg("-O")
            .arg("-o")
            .arg(&output)
            .arg(&source)
            .status();
        if !matches!(status, Ok(status) if status.success()) {
            println!("cargo:warning=swiftc could not build the video muxer");
            return;
        }
    }
    // `tauri dev` runs the app from target/<profile>/ before the bundler has
    // copied externalBin; keep a sidecar beside the executable for that path.
    if let Ok(out_dir) = std::env::var("OUT_DIR") {
        let out = PathBuf::from(out_dir);
        if let Some(profile_dir) = out.ancestors().nth(3) {
            if profile_dir.is_dir() {
                let _ = std::fs::copy(&output, profile_dir.join("video-mux"));
            }
        }
    }
}
