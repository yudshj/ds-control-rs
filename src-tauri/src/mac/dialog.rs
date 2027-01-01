//! Native macOS alert dialogs used for menu-bar tray confirmations.

#[cfg(target_os = "macos")]
mod imp {
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication};
    use objc2_foundation::{MainThreadMarker, NSString};

    /// Present a native confirmation alert before powering off the Bluetooth controller.
    /// Must be called on the main AppKit thread (e.g. from a Tauri tray menu callback).
    pub fn confirm_power_off(zh: bool) -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        unsafe {
            let app = NSApplication::sharedApplication(mtm);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);

            let alert = NSAlert::new(mtm);
            alert.setAlertStyle(NSAlertStyle::Informational);
            let title = if zh {
                "关闭手柄电源？"
            } else {
                "Power off controller?"
            };
            let info = if zh {
                "将给出极短的收尾触感并关闭 DualSense 蓝牙电源。下次短按手柄 PS 键即可重新连接。"
            } else {
                "A brief tactile cue will play before powering off the DualSense over Bluetooth. Press the PS button anytime to reconnect."
            };
            let confirm = if zh { "关闭电源" } else { "Power Off" };
            let cancel = if zh { "取消" } else { "Cancel" };

            alert.setMessageText(&NSString::from_str(title));
            alert.setInformativeText(&NSString::from_str(info));
            alert.addButtonWithTitle(&NSString::from_str(confirm));
            alert.addButtonWithTitle(&NSString::from_str(cancel));
            alert.runModal() == NSAlertFirstButtonReturn
        }
    }

    /// Present a concise native informational alert from the tray menu.
    pub fn show_notice(zh: bool, title: &str, body: &str) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        unsafe {
            let app = NSApplication::sharedApplication(mtm);
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);

            let alert = NSAlert::new(mtm);
            alert.setAlertStyle(NSAlertStyle::Warning);
            alert.setMessageText(&NSString::from_str(title));
            alert.setInformativeText(&NSString::from_str(body));
            let ok = if zh { "知道了" } else { "OK" };
            alert.addButtonWithTitle(&NSString::from_str(ok));
            let _ = alert.runModal();
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub fn confirm_power_off(_zh: bool) -> bool {
        false
    }

    pub fn show_notice(_zh: bool, _title: &str, _body: &str) {}
}

pub use imp::{confirm_power_off, show_notice};
