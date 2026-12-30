//! ds-audiod — DS Control's root helper.
//!
//! The daemon owns the shared audio region, relays the HAL plug-in's IO leases to the App
//! (and the App's controller presence back to the plug-in), holds the 7.5 ms Bluetooth link
//! rhythm, and installs/repairs the HAL plug-in and launchd job. The wire protocol lives in
//! `Drivers/BluetoothAudio/shared/include/ds5_shared.h`; the decision logic lives in
//! [`helper_state`] and is pure Rust so it can be tested on every platform.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod helper_state;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macOS only");
}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}
