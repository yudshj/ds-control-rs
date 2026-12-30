use std::path::{Path, PathBuf};

fn collect_c_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                collect_c_files(&path, out);
            } else if path.extension().and_then(|s| s.to_str()) == Some("c") {
                out.push(path);
            }
        }
    }
}

fn main() {
    tauri_build::build();

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "macos" {
        return;
    }

    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .parent()
        .unwrap()
        .to_path_buf();
    let opus_dir = root.join("Vendor/opus");
    let bt_dir = root.join("Drivers/BluetoothAudio");

    // 1. Compile vendored Opus (portable float build, same flags as original Package.swift)
    let mut opus_files = Vec::new();
    collect_c_files(&opus_dir, &mut opus_files);
    let mut opus_build = cc::Build::new();
    opus_build
        .files(&opus_files)
        .include(&opus_dir)
        .include(opus_dir.join("include"))
        .include(opus_dir.join("celt"))
        .include(opus_dir.join("silk"))
        .include(opus_dir.join("silk/float"))
        .include(opus_dir.join("src"))
        .define("OPUS_BUILD", None)
        .define("USE_ALLOCA", None)
        .define("HAVE_LRINT", None)
        .define("HAVE_LRINTF", None)
        .define("FLOAT_APPROX", None)
        .opt_level(2)
        .warnings(false);
    opus_build.compile("ds_opus");

    // 2. Compile BluetoothAudio shared app-side ring/shm/protocol + Opus codec wrapper
    let mut audio_build = cc::Build::new();
    audio_build
        .file(bt_dir.join("shared/ds5_app.c"))
        .file(bt_dir.join("shared/ds5_ring.c"))
        .file(bt_dir.join("shared/ds5_shm.c"))
        .file(bt_dir.join("shared/ds5_protocol.c"))
        .file(bt_dir.join("codec/ds5_codec.c"))
        .include(bt_dir.join("shared/include"))
        .include(bt_dir.join("codec/include"))
        .include(opus_dir.join("include"))
        .opt_level(2)
        .flag("-std=c11")
        .warnings(false);
    audio_build.compile("ds_pad_audio");

    println!("cargo:rerun-if-changed={}", bt_dir.display());
    println!("cargo:rustc-link-lib=framework=IOKit");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    println!("cargo:rustc-link-lib=framework=CoreGraphics");
    println!("cargo:rustc-link-lib=framework=CoreAudio");
    println!("cargo:rustc-link-lib=framework=AudioToolbox");
    println!("cargo:rustc-link-lib=framework=ApplicationServices");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=Foundation");
}
