//! The 7.5 ms Bluetooth link rhythm (design 6).
//!
//! `bluetoothd` reads `com.apple.system.console_mode_changed` as "console mode": holding it at 1
//! lets the controller run its low-latency link rhythm. Only root may set it, and the App alone
//! decides when to hold it. We record the original value in `/var/run/ds-control-next-audiod.link`
//! before changing anything and always restore that value:
//!   * on release (`link fast=false`),
//!   * when the App goes away (HelperState emits `Link { fast: false }`),
//!   * on daemon start, which also recovers after a crash/SIGKILL of a previous helper,
//!   * on SIGTERM/SIGINT/SIGHUP and build-mismatch exit.
//!
//! `/var/run` is cleared at reboot, so a stale marker cannot outlive the state it described.

use std::ffi::{c_char, CString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use super::ffi;

pub const MARKER_PATH: &str = "/var/run/ds-control-next-audiod.link";
const NOTIFY_NAME: &str = "com.apple.system.console_mode_changed";
const NOTIFY_STATUS_OK: u32 = 0;

#[link(name = "System")]
extern "C" {
    fn notify_register_check(name: *const c_char, out_token: *mut i32) -> u32;
    fn notify_get_state(token: i32, state: *mut u64) -> u32;
    fn notify_set_state(token: i32, state: u64) -> u32;
    fn notify_post(name: *const c_char) -> u32;
    fn notify_cancel(token: i32) -> u32;
}

pub struct LinkRhythm {
    name: CString,
    token: i32,
    marker: PathBuf,
}

impl LinkRhythm {
    pub fn new() -> Self {
        Self {
            name: CString::new(NOTIFY_NAME).expect("notify name has no NUL"),
            token: -1,
            marker: PathBuf::from(MARKER_PATH),
        }
    }

    fn register(&mut self) -> bool {
        if self.token >= 0 {
            return true;
        }
        let mut token = -1;
        let status = unsafe { notify_register_check(self.name.as_ptr(), &mut token) };
        if status == NOTIFY_STATUS_OK && token >= 0 {
            self.token = token;
            true
        } else {
            ffi::log_error(&format!(
                "link rhythm: notify_register_check failed ({status})"
            ));
            false
        }
    }

    fn state(&mut self) -> Option<u64> {
        if !self.register() {
            return None;
        }
        let mut value: u64 = 0;
        let status = unsafe { notify_get_state(self.token, &mut value) };
        if status == NOTIFY_STATUS_OK {
            Some(value)
        } else {
            ffi::log_error(&format!("link rhythm: notify_get_state failed ({status})"));
            None
        }
    }

    fn set(&mut self, value: u64) -> bool {
        if self.state().is_none() {
            ffi::log_error("link rhythm: notification unavailable");
            return false;
        }
        let set_status = unsafe { notify_set_state(self.token, value) };
        let post_status = unsafe { notify_post(self.name.as_ptr()) };
        if set_status != NOTIFY_STATUS_OK || post_status != NOTIFY_STATUS_OK {
            ffi::log_error(&format!(
                "link rhythm: notify_set_state/notify_post failed ({set_status}/{post_status})"
            ));
            false
        } else {
            true
        }
    }

    /// Hold (`fast = true`) or release the fast rhythm. Holding records the original state once;
    /// releasing restores the recorded state and removes the marker.
    pub fn hold(&mut self, fast: bool) {
        if !fast {
            self.restore();
            return;
        }
        if self.marker.exists() {
            // Already held (or a crash left the marker; startup restore handles that before we listen).
            return;
        }
        let Some(original) = self.state() else {
            ffi::log_error("link rhythm: notification unavailable; not holding the fast rhythm");
            return;
        };
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.marker)
        {
            Ok(mut file) => {
                if let Err(error) = writeln!(file, "{original}").and_then(|_| file.sync_all()) {
                    ffi::log_error(&format!(
                        "link rhythm: cannot write {}: {error}",
                        self.marker.display()
                    ));
                    let _ = fs::remove_file(&self.marker);
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return,
            Err(error) => {
                ffi::log_error(&format!(
                    "link rhythm: cannot create {}: {error}",
                    self.marker.display()
                ));
                return;
            }
        }
        if self.set(1) {
            ffi::log_info(&format!(
                "link rhythm 7.5 ms (was {original}, marker {})",
                self.marker.display()
            ));
        } else {
            // Do not leave a marker claiming we changed something when we did not.
            let _ = fs::remove_file(&self.marker);
        }
    }

    /// Put back the value found before we set ours, if one was recorded (also after a crash).
    pub fn restore(&mut self) {
        let text = match fs::read_to_string(&self.marker) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                ffi::log_error(&format!(
                    "link rhythm: cannot read {}: {error}",
                    self.marker.display()
                ));
                return;
            }
        };
        let original = text.trim().parse::<u64>().unwrap_or(0);
        let restored = self.set(original);
        match fs::remove_file(&self.marker) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => ffi::log_error(&format!(
                "link rhythm: cannot remove {}: {error}",
                self.marker.display()
            )),
        }
        if restored {
            ffi::log_info(&format!("link rhythm restored to {original}"));
        } else {
            ffi::log_error("link rhythm: restore failed");
        }
    }
}

impl Default for LinkRhythm {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LinkRhythm {
    fn drop(&mut self) {
        self.restore();
        if self.token >= 0 {
            unsafe { notify_cancel(self.token) };
            self.token = -1;
        }
    }
}
