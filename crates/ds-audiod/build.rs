use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/shim.c");
    println!("cargo:rerun-if-changed=../../Drivers/BluetoothAudio/shared/ds5_shm.c");
    println!("cargo:rerun-if-changed=../../Drivers/BluetoothAudio/shared/ds5_ring.c");
    println!("cargo:rerun-if-changed=../../Drivers/BluetoothAudio/shared/ds5_port.c");
    println!("cargo:rerun-if-changed=../../Drivers/BluetoothAudio/shared/ds5_app.c");
    println!("cargo:rerun-if-changed=../../Drivers/BluetoothAudio/shared/include/ds5_shared.h");
    println!("cargo:rerun-if-changed=../../Drivers/BluetoothAudio/shared/include/ds5_shm.h");
    println!("cargo:rerun-if-changed=../../Drivers/BluetoothAudio/shared/include/ds5_ring.h");

    // Only macOS has XPC, Security, CoreFoundation and the Darwin notify(3) API. On other
    // targets main() is a stub so `cargo check --workspace` keeps working.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let shared = manifest_dir.join("../../Drivers/BluetoothAudio/shared");
    let include = shared.join("include");

    cc::Build::new()
        .file(shared.join("ds5_shm.c"))
        .file(shared.join("ds5_ring.c"))
        // The helper does not call these two; they are here for the tests in port_tests.rs.
        .file(shared.join("ds5_port.c"))
        .file(shared.join("ds5_app.c"))
        .file(manifest_dir.join("src/shim.c"))
        .include(&include)
        .flag("-std=c11")
        .flag("-fblocks")
        .flag("-Wall")
        .flag("-Wextra")
        .compile("ds5_shared");

    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=Security");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    // XPC and the Blocks runtime are re-exported by libSystem on macOS; there is no separate
    // -lxpc library to link in the SDK.
}
