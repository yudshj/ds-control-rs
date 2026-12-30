//! Foreground application lookup for per-app profiles and hand-back decisions.
//!
//! `NSWorkspace.frontmostApplication` needs neither the main thread nor a
//! synchronous main-thread hop, so the engine can poll it from its own thread.
//! The Objective-C calls are wrapped in an autorelease pool, which makes the
//! lookup safe on background threads that otherwise have no pool.

/// Bundle identifier and localized display name of the frontmost application.
///
/// Returns `None` on non-macOS builds, when AppKit has no frontmost
/// application (for example the login window), or when that application has no
/// bundle identifier to key a profile by.
#[cfg(target_os = "macos")]
pub fn frontmost_app() -> Option<(String, String)> {
    use objc2_app_kit::NSWorkspace;

    objc2::rc::autoreleasepool(|_| {
        let workspace = unsafe { NSWorkspace::sharedWorkspace() };
        let app = unsafe { workspace.frontmostApplication() }?;
        let bundle_id = unsafe { app.bundleIdentifier() }?.to_string();
        if bundle_id.is_empty() {
            return None;
        }
        let name = unsafe { app.localizedName() }
            .map(|name| name.to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| bundle_id.clone());
        Some((bundle_id, name))
    })
}

/// Non-macOS stub: there is no AppKit foreground application to report.
#[cfg(not(target_os = "macos"))]
pub fn frontmost_app() -> Option<(String, String)> {
    None
}
