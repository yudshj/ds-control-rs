//! macOS platform layer for DS Control.
//!
//! Every submodule owns one hardware/OS concern:
//!
//! * [`hid`] — IOHIDManager transport for USB and Bluetooth DualSense reports;
//! * [`input`] — CGEvents for keyboard, mouse, scrolling and media keys;
//! * [`cursor_scale`] — automatic WindowServer cursor magnification and physical-mouse monitor;
//! * [`front_app`] — frontmost application lookup for per-app profiles;
//! * [`overlay`] — the click-through, never-focused L1 shortcut HUD panel;
//! * [`permissions`] — Accessibility / Input Monitoring checks and Settings links;
//! * [`audio_devices`] — CoreAudio input enumeration and the temporary default-input pin;
//! * [`xpc_audio`] — XPC bridge to `ds-audiod`, microphone decoding and speaker encoding;
//! * [`usb_coils`] — the `ds-coils` helper client and the USB DualSense microphone monitor.

// The platform layer exposes the complete macOS surface (diagnostics, test helpers and
// optional entry points) so it can be reused independently of the engine; not every item is
// called from the app wiring yet.
#![allow(dead_code)]

pub mod audio_devices;
pub mod cursor_scale;
pub mod dialog;
pub mod front_app;
pub mod hid;
pub mod input;
pub mod overlay;
pub mod permissions;
pub mod usb_coils;
pub mod xpc_audio;
