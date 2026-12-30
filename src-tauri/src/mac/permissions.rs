//! macOS privacy permission checks and System Settings deep-links.
//!
//! Both checks are read-only and never prompt: the UI decides what to show
//! and calls [`open_settings`] when the user asks to grant access.

/// Whether the process is trusted for Accessibility (needed for AX reads and
/// posting CGEvents into other applications).
pub fn check_accessibility() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::check_accessibility()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Whether the process has Input Monitoring access (`IOHIDCheckAccess` for
/// listening to HID events, needed to read the DualSense).
pub fn check_input_monitoring() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::check_input_monitoring()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Open the relevant pane of System Settings.
///
/// `kind` is matched loosely: anything containing `input` or `listen` (and the
/// Chinese `输入监控`) opens Input Monitoring; everything else, including
/// `accessibility`, `AX` and `辅助功能`, opens Accessibility. Only the two
/// fixed `Privacy_ListenEvent` / `Privacy_Accessibility` URLs are ever passed
/// to `/usr/bin/open`; no caller-supplied URL is forwarded. A no-op on
/// non-macOS builds.
pub fn open_settings(kind: &str) {
    #[cfg(target_os = "macos")]
    {
        macos::open_settings(kind);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::os::raw::c_int;
    use std::process::Command;

    const ACCESSIBILITY_URL: &str =
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    const INPUT_MONITORING_URL: &str =
        "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent";

    /// `kIOHIDRequestTypeListenEvent` (IOHIDLib.h: PostEvent = 0, ListenEvent = 1).
    const K_IOHID_REQUEST_TYPE_LISTEN_EVENT: c_int = 1;
    /// `kIOHIDAccessTypeGranted` (IOHIDLib.h: Granted = 0, Denied = 1, Unknown = 2).
    const K_IOHID_ACCESS_TYPE_GRANTED: c_int = 0;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        /// `Boolean AXIsProcessTrusted(void)` — `Boolean` is `unsigned char`.
        fn AXIsProcessTrusted() -> u8;
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        /// `IOHIDAccessType IOHIDCheckAccess(IOHIDRequestType)`; both enums are
        /// C `int`s.
        fn IOHIDCheckAccess(request_type: c_int) -> c_int;
    }

    pub(super) fn check_accessibility() -> bool {
        // Safe from any thread; does not show a prompt.
        unsafe { AXIsProcessTrusted() != 0 }
    }

    pub(super) fn check_input_monitoring() -> bool {
        // Safe from any thread; does not show a prompt.
        unsafe {
            IOHIDCheckAccess(K_IOHID_REQUEST_TYPE_LISTEN_EVENT) == K_IOHID_ACCESS_TYPE_GRANTED
        }
    }

    pub(super) fn open_settings(kind: &str) {
        let normalized: String = kind
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        // Strict whitelist: choose between two compile-time constants and
        // never pass caller-supplied text to `/usr/bin/open`.
        let url = if normalized.contains("input")
            || normalized.contains("listen")
            || normalized.contains("输入")
        {
            INPUT_MONITORING_URL
        } else {
            ACCESSIBILITY_URL
        };
        // The legacy `x-apple.systempreferences:` scheme is still handled by
        // System Settings on current macOS releases and opens the right pane.
        let _ = Command::new("/usr/bin/open").arg(url).status();
    }
}
