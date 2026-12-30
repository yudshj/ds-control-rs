//! ds-coils — DS Control's USB voice-coil player, packaged as `DS Control Coils.app`.
//!
//! Why a process of its own: macOS decides which App takes AirPods from a phone App by App
//! (bundle identifier), whatever devices it uses. One that only plays or only records stays
//! below a phone playing music; one that does both goes above it. The coil output is always open
//! over USB, so it must not live in the App that records notes and listens for the light. The App
//! starts this helper and talks to it over stdin/stdout using the simple binary frames in
//! [`protocol`]; closing stdin ends the helper cleanly.
//!
//! On macOS it opens only the USB DualSense CoreAudio output device through an AUHAL output
//! unit (never the system default device) and renders channels 3/4 (indices 2/3) to the left and
//! right voice coils. Channels 1/2 are always silenced.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod protocol;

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
