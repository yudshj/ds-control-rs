//! Code-signing policy for peers and files installed by the helper.
//!
//! * A signed helper pins its own leaf certificate: ordinary-user peers must be signed with that
//!   same certificate and identifier `com.hanyd.ds-control`; there is no certificate fallback.
//!   Files copied into privileged locations (HAL plug-in, replacement helper) must carry the
//!   helper's leaf certificate and their expected identifier.
//! * An ad-hoc/unsigned development helper has no certificate to pin. Peer validation then requires
//!   the App's bundle identifier, and the server additionally accepts a peer executable living
//!   inside the configured `--app` bundle so a local Tauri dev build can connect. Only explicit
//!   administrator `--install`/`--reinstall` may copy an unsigned helper/plug-in; daemons never
//!   auto-update in ad-hoc mode.
//!
//! The actual SecCodeCopyGuestWithAttributes / SecCodeCheckValidity / SecCodeCopySigningInformation
//! calls live in `shim.c` so CF ownership and OSStatus handling stay in one small, reviewed place.

use std::path::Path;
use std::sync::OnceLock;

use super::ffi;

static LEAF_SHA1: OnceLock<Option<String>> = OnceLock::new();

pub fn init() {
    match leaf_sha1() {
        Some(hash) => ffi::log_info(&format!(
            "helper leaf certificate SHA-1 {hash}; peers must match this certificate and identifier"
        )),
        None => ffi::log_info(
            "helper is ad-hoc/unsigned (no certificate to pin); development signing policy in effect",
        ),
    }
}

/// SHA-1 (uppercase hex) of the helper's own leaf signing certificate, or `None` for an ad-hoc or
/// unsigned build. Cached for the process lifetime.
pub fn leaf_sha1() -> Option<String> {
    LEAF_SHA1.get_or_init(ffi::self_leaf_sha1).clone()
}

pub fn helper_is_signed() -> bool {
    leaf_sha1().is_some()
}

/// Validate an ordinary-user peer using the XPC connection's audit token
/// (`kSecGuestAttributeAudit`), so PID reuse cannot redirect the check.
pub fn check_peer(connection: ffi::XpcConnection, identifier: &str) -> Result<(), String> {
    let leaf = leaf_sha1();
    ffi::check_peer(connection, identifier, leaf.as_deref())
}

/// Validate a file or bundle against the helper's pinned leaf certificate. `identifier` is `None`
/// only when no identifier check is wanted; callers installing privileged files pass the expected
/// signing identifier (helper or HAL driver). An ad-hoc helper has no certificate to pin and
/// accepts the path, so its callers must gate automatic copies on `helper_is_signed()`.
pub fn static_accepts(path: &Path, identifier: Option<&str>) -> Result<(), String> {
    let leaf = leaf_sha1();
    ffi::check_static_path(path, identifier, leaf.as_deref())
}
