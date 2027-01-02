//! `ds-core` — the platform-neutral heart of DS Control.
//!
//! Everything here is pure Rust: DualSense HID reports and Bluetooth framing, adaptive-trigger
//! encodings, the complete output-report state, haptic synthesis and mixing, voice loudness,
//! light-bar state, Bluetooth microphone policy, configuration documents and the input mapper.
//! No platform APIs, no I/O threads and no macOS-only dependencies live in this crate.
//!
//! Modules are public and their main types are re-exported at the crate root for convenience.

pub mod config;
pub mod haptic;
pub mod idle;
pub mod light;
pub mod link;
pub mod loudness;
pub mod mapper;
pub mod mic_policy;
pub mod output;
pub mod overlay;
pub mod protocol;
pub mod triggers;

pub use config::*;
pub use haptic::*;
pub use idle::*;
pub use light::*;
pub use link::*;
pub use loudness::*;
pub use mapper::*;
pub use mic_policy::*;
pub use output::*;
pub use overlay::*;
pub use protocol::*;
pub use triggers::*;
