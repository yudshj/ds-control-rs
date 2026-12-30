//! Installation, repair, legacy clean-up and App-bundle synchronisation.
//!
//! Installed paths (fixed by the App's packaging and the launchd job):
//!   helper      /Library/PrivilegedHelperTools/com.hanyd.ds-control.audiod
//!   plist       /Library/LaunchDaemons/com.hanyd.ds-control.audio.plist
//!   HAL plug-in /Library/Audio/Plug-Ins/HAL/DSControlNextAudio.driver
//!
//! `--install` copies the running helper itself (the copy embedded in the App) into place, writes
//! the LaunchDaemon plist and bootstraps it. `--reinstall` first clears this version's old state
//! and the legacy components. At daemon start the bundled plug-in's `CFBundleVersion` is compared
//! with the installed one; only when it differs is the bundle atomically swapped in and
//! coreaudiod restarted.

use std::ffi::{c_char, c_int, c_uint, CString};
use std::fs::{self, Permissions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::consts::*;
use super::ffi;
use super::link_rhythm::LinkRhythm;
use super::signing;

extern "C" {
    fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> c_int;
}

const RENAME_SWAP: c_uint = 0x0000_0002;

/// Legacy components from upstream `Lunar13737/ds-control` and the earlier experimental kit.
/// Their daemons would fight ours for the controller or load a second HAL driver.
const LEGACY_LABELS: [(&str, &str); 2] = [
    (
        "com.lunar13737.ds-control.audio",
        "/Library/LaunchDaemons/com.lunar13737.ds-control.audio.plist",
    ),
    (
        "com.psgrok.DualSenseAudio.helper",
        "/Library/LaunchDaemons/com.psgrok.DualSenseAudio.helper.plist",
    ),
];
const LEGACY_PATHS: [&str; 7] = [
    "/Library/LaunchDaemons/com.lunar13737.ds-control.audio.plist",
    "/Library/PrivilegedHelperTools/com.lunar13737.ds-control.audiod",
    "/Library/PrivilegedHelperTools/com.lunar13737.ds-control.audiod.new",
    "/Library/Audio/Plug-Ins/HAL/DSControlAudio.driver",
    "/Library/LaunchDaemons/com.psgrok.DualSenseAudio.helper.plist",
    "/Library/Audio/Plug-Ins/HAL/DualSenseAudio.driver",
    "/Library/Application Support/DualSenseAudio",
];

/// Identity of the running helper binary, used to notice that it was replaced on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BinaryIdentity {
    dev: u64,
    ino: u64,
    mtime: i64,
    mtime_nsec: i64,
    len: u64,
}

pub fn current_binary_identity() -> Option<BinaryIdentity> {
    let exe = std::env::current_exe().ok()?;
    let meta = fs::metadata(exe).ok()?;
    Some(BinaryIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
        mtime: meta.mtime(),
        mtime_nsec: meta.mtime_nsec(),
        len: meta.len(),
    })
}

pub fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

fn validate_app(app: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(app);
    if !path.is_dir() {
        return Err(format!("App bundle not found: {app}"));
    }
    Ok(path)
}

/// Resolve the App bundle the daemon serves: `--app <path>` when it still exists, else the usual
/// install location, else the `.app` around this executable for local runs.
pub fn resolve_app_bundle(arg: Option<&str>) -> PathBuf {
    let default = PathBuf::from(DEFAULT_APP_PATH);
    if let Some(raw) = arg {
        let candidate = PathBuf::from(raw);
        if candidate.is_dir() {
            return candidate;
        }
        // Installed for a path that is gone (translocated copy, App moved): the usual place still serves.
        return default;
    }
    if default.is_dir() {
        return default;
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            if ancestor.extension().and_then(|ext| ext.to_str()) == Some("app") {
                return ancestor.to_path_buf();
            }
        }
    }
    default
}

pub fn bundled_plugin_path(app: &Path) -> PathBuf {
    app.join(BUNDLED_PLUGIN_REL)
}

pub fn read_bundle_version(bundle: &Path) -> Option<String> {
    let info = bundle.join("Contents/Info.plist");
    ffi::plist_read_string(&info, "CFBundleVersion")
}

/// The helper's build stamp follows upstream: the App Info.plist `DSControlBuild` string, or
/// `"dev"` when absent. The App sends the same value in its `hello` so a mismatch tells the helper
/// that launchd should start a newer binary.
pub fn read_app_build(app: &Path) -> String {
    let info = app.join("Contents/Info.plist");
    match ffi::plist_read_string(&info, "DSControlBuild") {
        Some(value) if !value.is_empty() => value,
        _ => "dev".to_string(),
    }
}

// MARK: - Small filesystem helpers

fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn set_owner_root_wheel(path: &Path, symlink: bool) -> Result<(), String> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| format!("path contains NUL: {}", path.display()))?;
    let status = unsafe {
        if symlink {
            libc::lchown(c_path.as_ptr(), 0, 0)
        } else {
            libc::chown(c_path.as_ptr(), 0, 0)
        }
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "chown root:wheel {}: {}",
            path.display(),
            std::io::Error::last_os_error()
        ))
    }
}

fn chown_recursive(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|error| format!("cannot stat {}: {error}", path.display()))?;
    set_owner_root_wheel(path, meta.file_type().is_symlink())?;
    if meta.is_dir() {
        let entries = fs::read_dir(path)
            .map_err(|error| format!("cannot list {}: {error}", path.display()))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            chown_recursive(&entry.path())?;
        }
    }
    Ok(())
}

fn ensure_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
    set_owner_root_wheel(path, false)?;
    fs::set_permissions(path, Permissions::from_mode(0o755))
        .map_err(|error| format!("chmod 755 {}: {error}", path.display()))?;
    Ok(())
}

/// Remove a file, symlink or directory tree. Returns whether something existed.
fn remove_path(path: &Path) -> Result<bool, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("cannot stat {}: {error}", path.display())),
    };
    let result = if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match result {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot remove {}: {error}", path.display())),
    }
}

fn copy_dir_tree(source: &Path, destination: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(source)
        .map_err(|error| format!("cannot stat {}: {error}", source.display()))?;
    let file_type = meta.file_type();
    if file_type.is_dir() {
        fs::create_dir_all(destination)
            .map_err(|error| format!("cannot create {}: {error}", destination.display()))?;
        let entries = fs::read_dir(source)
            .map_err(|error| format!("cannot list {}: {error}", source.display()))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("cannot read {}: {error}", source.display()))?;
            copy_dir_tree(&entry.path(), &destination.join(entry.file_name()))?;
        }
        fs::set_permissions(destination, Permissions::from_mode(0o755))
            .map_err(|error| format!("chmod 755 {}: {error}", destination.display()))?;
    } else if file_type.is_symlink() {
        let target = fs::read_link(source)
            .map_err(|error| format!("cannot read symlink {}: {error}", source.display()))?;
        std::os::unix::fs::symlink(&target, destination)
            .map_err(|error| format!("cannot create symlink {}: {error}", destination.display()))?;
    } else if file_type.is_file() {
        fs::copy(source, destination).map_err(|error| {
            format!(
                "cannot copy {} to {}: {error}",
                source.display(),
                destination.display()
            )
        })?;
    } else {
        return Err(format!(
            "unsupported file type in plug-in bundle: {}",
            source.display()
        ));
    }
    Ok(())
}

// MARK: - launchctl / coreaudiod

fn launchctl(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("/bin/launchctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run /bin/launchctl: {error}"))
}

fn bootout_quiet(label: &str) {
    let target = format!("system/{label}");
    if let Err(error) = launchctl(&["bootout", target.as_str()]) {
        ffi::log_error(&error);
    }
}

fn service_is_loaded(label: &str) -> bool {
    let target = format!("system/{label}");
    matches!(launchctl(&["print", target.as_str()]), Ok(output) if output.status.success())
}

fn bootstrap_daemon() -> Result<(), String> {
    let target = format!("system/{DAEMON_LABEL}");
    let _ = launchctl(&["bootout", target.as_str()]);
    let mut last_error = String::new();
    for attempt in 0..3 {
        match launchctl(&["bootstrap", "system", PLIST_PATH]) {
            Ok(output) if output.status.success() => return Ok(()),
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                last_error = format!("exit {:?}: {stderr}", output.status.code());
            }
            Err(error) => last_error = error,
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Err(format!(
        "launchctl bootstrap system {PLIST_PATH} failed: {last_error}"
    ))
}

/// With SIP on, launchd refuses to kickstart coreaudiod in some states; root may still end it and
/// launchd starts it again. Mirrors upstream `Installation.restartCoreAudio`.
pub fn restart_coreaudiod() {
    let kickstart = Command::new("/bin/launchctl")
        .args(["kickstart", "-k", "system/com.apple.audio.coreaudiod"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if matches!(kickstart, Ok(status) if status.success()) {
        ffi::log_info("coreaudiod restarted (launchctl kickstart)");
        return;
    }
    let kill = Command::new("/usr/bin/killall")
        .arg("coreaudiod")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match kill {
        Ok(status) if status.success() => ffi::log_info("coreaudiod restarted (killall)"),
        Ok(status) => ffi::log_error(&format!(
            "coreaudiod restart failed (killall exit {:?})",
            status.code()
        )),
        Err(error) => ffi::log_error(&format!("coreaudiod restart failed: {error}")),
    }
}

// MARK: - Legacy kits

/// Stop and delete the old upstream daemon/helper/driver and the earlier experimental kit.
/// Returns true when anything was stopped or removed (the caller decides whether coreaudiod must
/// restart).
pub fn remove_legacy_kit() -> bool {
    let mut changed = false;
    for (label, plist) in LEGACY_LABELS {
        let loaded = service_is_loaded(label);
        if !loaded && !path_exists(Path::new(plist)) {
            continue;
        }
        let target = format!("system/{label}");
        match launchctl(&["bootout", target.as_str()]) {
            Ok(output) if output.status.success() => {
                if loaded {
                    changed = true;
                    ffi::log_info(&format!("stopped legacy daemon {label}"));
                }
            }
            Ok(output) if loaded => ffi::log_error(&format!(
                "legacy daemon {label} bootout exit {:?}",
                output.status.code()
            )),
            Ok(_) => {}
            Err(error) => ffi::log_error(&error),
        }
    }
    for raw in LEGACY_PATHS {
        match remove_path(Path::new(raw)) {
            Ok(true) => {
                changed = true;
                ffi::log_info(&format!("removed legacy component {raw}"));
            }
            Ok(false) => {}
            Err(error) => ffi::log_error(&error),
        }
    }
    if changed {
        ffi::log_info("legacy Bluetooth audio components removed");
    }
    changed
}

// MARK: - HAL plug-in installation

fn swap_paths(first: &Path, second: &Path) -> Result<(), String> {
    let first_c = CString::new(first.as_os_str().as_bytes())
        .map_err(|_| "staging path contains NUL".to_string())?;
    let second_c = CString::new(second.as_os_str().as_bytes())
        .map_err(|_| "installed path contains NUL".to_string())?;
    let status = unsafe { renamex_np(first_c.as_ptr(), second_c.as_ptr(), RENAME_SWAP) };
    if status == 0 {
        return Ok(());
    }
    let swap_error = std::io::Error::last_os_error();
    ffi::log_error(&format!(
        "atomic plug-in swap failed ({swap_error}); using backup-and-rename fallback"
    ));
    let backup = PathBuf::from(HAL_DIR).join(format!(".{PLUGIN_NAME}.old"));
    let _ = remove_path(&backup);
    fs::rename(second, &backup)
        .map_err(|error| format!("cannot move the old plug-in aside: {error}"))?;
    if let Err(error) = fs::rename(first, second) {
        let _ = fs::rename(&backup, second);
        return Err(format!("cannot move staged plug-in into place: {error}"));
    }
    let _ = remove_path(&backup);
    Ok(())
}

fn install_plugin_bundle(bundled: &Path) -> Result<(), String> {
    ensure_dir(Path::new(HAL_DIR))?;
    let staging = PathBuf::from(HAL_DIR).join(format!(".{PLUGIN_NAME}.new"));
    let _ = remove_path(&staging);
    let result = (|| -> Result<(), String> {
        copy_dir_tree(bundled, &staging)?;
        // coreaudiod only loads plug-ins owned by root: copying out of the user's App keeps the
        // user's ownership unless we chown the whole bundle.
        chown_recursive(&staging)?;
        // Authenticate the root-owned staging copy, not the user-writable source: this closes
        // the verify-then-copy TOCTOU window. A signed helper requires its pinned leaf
        // certificate plus the plug-in bundle identifier; an ad-hoc helper has no certificate to
        // pin and only reaches here through an explicit administrator --install/--reinstall.
        if let Err(reason) = signing::static_accepts(&staging, Some(PLUGIN_BUNDLE_ID)) {
            return Err(format!(
                "staged HAL plug-in failed the signing check: {reason}"
            ));
        }
        let installed = PathBuf::from(PLUGIN_PATH);
        if path_exists(&installed) {
            swap_paths(&staging, &installed)?;
            // After the swap `staging` holds the previous bundle; remove its old copy.
            let _ = remove_path(&staging);
        } else {
            fs::rename(&staging, &installed)
                .map_err(|error| format!("cannot move staged plug-in into place: {error}"))?;
        }
        chown_recursive(&installed)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = remove_path(&staging);
    }
    result
}

/// Compare the bundled plug-in's `CFBundleVersion` with the installed one and atomically replace
/// the bundle when the version changed, or (for a signed helper) when the installed bundle no
/// longer passes the pinned-certificate check (corrupt/tampered/foreign signer). Returns true
/// when coreaudiod must restart. Verification is performed on the root-owned staging copy inside
/// [`install_plugin_bundle`], never on the user-writable source path.
///
/// `allow_ad_hoc_install` is true only for explicit administrator `--install`/`--reinstall`.
/// Daemon startup passes false: an ad-hoc/unsigned helper must not automatically copy an unsigned
/// plug-in out of the (user-writable) App bundle.
pub fn sync_plugin(app: &Path, allow_ad_hoc_install: bool) -> bool {
    if !signing::helper_is_signed() && !allow_ad_hoc_install {
        ffi::log_info(
            "ad-hoc helper: automatic HAL plug-in sync skipped; use administrator --install/--reinstall to install an unsigned plug-in",
        );
        return false;
    }
    let bundled = bundled_plugin_path(app);
    let Some(want) = read_bundle_version(&bundled) else {
        ffi::log_error(&format!(
            "no bundled HAL plug-in with CFBundleVersion at {}; leaving the installed plug-in untouched",
            bundled.display()
        ));
        return false;
    };
    let installed = Path::new(PLUGIN_PATH);
    let have = read_bundle_version(installed);
    let mut needs_install = have.as_deref() != Some(want.as_str());
    if !needs_install && signing::helper_is_signed() {
        // Same CFBundleVersion is not enough: a tampered/damaged bundle or one signed by a
        // different certificate must be replaced and coreaudiod restarted. An ad-hoc development
        // helper has no certificate to pin, so it keeps the version-only rule.
        if let Err(reason) = signing::static_accepts(installed, Some(PLUGIN_BUNDLE_ID)) {
            ffi::log_error(&format!(
                "installed HAL plug-in failed the signing check at version {want}; replacing it: {reason}"
            ));
            needs_install = true;
        }
    }
    if !needs_install {
        return false;
    }
    // `install_plugin_bundle` copies to a root-owned staging path, chowns it recursively and
    // verifies that staging copy before swapping it in; do not trust `bundled` beforehand.
    match install_plugin_bundle(&bundled) {
        Ok(()) => {
            ffi::log_info(&format!(
                "installed HAL plug-in {PLUGIN_NAME} (version {} -> {want})",
                have.as_deref().unwrap_or("none")
            ));
            true
        }
        Err(error) => {
            ffi::log_error(&format!("HAL plug-in install failed: {error}"));
            false
        }
    }
}

/// Daemon startup maintenance: remove legacy components, then sync the HAL plug-in. An ad-hoc or
/// unsigned helper skips the automatic plug-in install entirely; only explicit administrator
/// `--install`/`--reinstall` may place an unsigned plug-in. The caller restarts coreaudiod once
/// when this returns true.
pub fn startup_sync(app: &Path) -> bool {
    let legacy_changed = remove_legacy_kit();
    let plugin_changed = sync_plugin(app, false);
    legacy_changed || plugin_changed
}

// MARK: - Helper copy / self-update

fn copy_helper_atomic(source: &Path) -> Result<(), String> {
    ensure_dir(Path::new(PRIVILEGED_HELPER_DIR))?;
    let staging = PathBuf::from(format!("{HELPER_PATH}.new"));
    let _ = fs::remove_file(&staging);
    if let Err(error) = fs::copy(source, &staging) {
        let _ = fs::remove_file(&staging);
        return Err(format!(
            "cannot copy helper from {} to {}: {error}",
            source.display(),
            staging.display()
        ));
    }
    if let Err(error) = (|| -> Result<(), String> {
        set_owner_root_wheel(&staging, false)?;
        fs::set_permissions(&staging, Permissions::from_mode(0o755))
            .map_err(|error| format!("chmod 755 {}: {error}", staging.display()))?;
        Ok(())
    })() {
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    // Verify the root-owned staging copy after copying/chowning/chmodding it, before it can
    // replace the installed helper. This closes the verify-then-copy TOCTOU window and pins the
    // helper's signing identifier as well as the helper's leaf certificate.
    if let Err(reason) = signing::static_accepts(&staging, Some(HELPER_SIGNING_ID)) {
        let _ = fs::remove_file(&staging);
        return Err(format!(
            "staged helper failed the signing check as {HELPER_SIGNING_ID}: {reason}"
        ));
    }
    fs::rename(&staging, HELPER_PATH).map_err(|error| {
        let _ = fs::remove_file(&staging);
        format!("cannot replace {HELPER_PATH}: {error}")
    })?;
    Ok(())
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn daemon_plist_xml(app: &Path) -> String {
    let app_text = xml_escape(&app.to_string_lossy());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
\t<key>Label</key>\n\
\t<string>{DAEMON_LABEL}</string>\n\
\t<key>ProgramArguments</key>\n\
\t<array>\n\
\t\t<string>{HELPER_PATH}</string>\n\
\t\t<string>--app</string>\n\
\t\t<string>{app_text}</string>\n\
\t</array>\n\
\t<key>MachServices</key>\n\
\t<dict>\n\
\t\t<key>{DAEMON_LABEL}</key>\n\
\t\t<true/>\n\
\t</dict>\n\
\t<key>RunAtLoad</key>\n\
\t<true/>\n\
</dict>\n\
</plist>\n"
    )
}

fn write_daemon_plist(app: &Path) -> Result<(), String> {
    ensure_dir(Path::new(LAUNCH_DAEMON_DIR))?;
    let staging = PathBuf::from(format!("{PLIST_PATH}.new"));
    let _ = fs::remove_file(&staging);
    let xml = daemon_plist_xml(app);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&staging)
        .map_err(|error| format!("cannot write {}: {error}", staging.display()))?;
    if let Err(error) = file.write_all(xml.as_bytes()).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&staging);
        return Err(format!("cannot write {}: {error}", staging.display()));
    }
    drop(file);
    if let Err(error) = (|| -> Result<(), String> {
        set_owner_root_wheel(&staging, false)?;
        fs::set_permissions(&staging, Permissions::from_mode(0o644))
            .map_err(|error| format!("chmod 644 {}: {error}", staging.display()))?;
        Ok(())
    })() {
        let _ = fs::remove_file(&staging);
        return Err(error);
    }
    fs::rename(&staging, PLIST_PATH).map_err(|error| {
        let _ = fs::remove_file(&staging);
        format!("cannot replace {PLIST_PATH}: {error}")
    })?;
    Ok(())
}

/// Take a newer helper from the App bundle when this daemon runs from the installed helper path
/// and the root-owned staging copy verifies as signed with this helper's certificate and the
/// helper signing identifier. No password prompt; after replying to the App's hello the daemon
/// exits so launchd starts the replacement binary.
///
/// Only a signed helper may replace itself this way. An ad-hoc/unsigned helper has no certificate
/// to pin, so it must never auto-copy a binary from the (user-writable) App bundle over the
/// root-owned installed helper: updates then require an explicit administrator
/// `--install`/`--reinstall`.
pub fn update_helper_from_app(app: &Path) -> bool {
    if !signing::helper_is_signed() {
        return false;
    }
    let installed = Path::new(HELPER_PATH);
    let running_installed = match std::env::current_exe() {
        Ok(exe) => {
            exe == installed
                || match (fs::canonicalize(&exe), fs::canonicalize(installed)) {
                    (Ok(a), Ok(b)) => a == b,
                    _ => false,
                }
        }
        Err(_) => false,
    };
    if !running_installed {
        return false;
    }
    let candidates = [
        app.join("Contents/MacOS/ds-audiod"),
        app.join("Contents/MacOS/ds-control-audiod"),
        app.join("Contents/Library/PrivilegedHelperTools/com.hanyd.ds-control.audiod"),
        app.join("Contents/Resources/com.hanyd.ds-control.audiod"),
        app.join("Contents/Helpers/com.hanyd.ds-control.audiod"),
    ];
    let current_bytes = fs::read(installed).ok();
    for source in candidates {
        if !source.is_file() {
            continue;
        }
        if let (Ok(a), Ok(b)) = (fs::canonicalize(&source), fs::canonicalize(installed)) {
            if a == b {
                continue;
            }
        }
        let Some(new_bytes) = fs::read(&source).ok() else {
            continue;
        };
        if current_bytes.as_deref() == Some(new_bytes.as_slice()) {
            continue;
        }
        // Signature/identifier verification happens inside copy_helper_atomic on the root-owned
        // staging copy, never on this user-writable source.
        match copy_helper_atomic(&source) {
            Ok(()) => {
                ffi::log_info(&format!("helper updated from {}", source.display()));
                return true;
            }
            Err(error) => {
                ffi::log_error(&format!("helper update failed: {error}"));
            }
        }
    }
    false
}

// MARK: - CLI entry points

pub fn cmd_install(app: &str) -> Result<(), String> {
    let app_path = validate_app(app)?;
    // A previous daemon stopped mid-install may have left the fast rhythm held; restore it so a
    // failed bootstrap cannot leave console mode stuck on.
    let mut rhythm = LinkRhythm::new();
    rhythm.restore();
    let exe =
        std::env::current_exe().map_err(|error| format!("cannot locate this helper: {error}"))?;
    copy_helper_atomic(&exe)?;
    write_daemon_plist(&app_path)?;
    // Explicit administrator install: allowed to place an unsigned plug-in when this helper is
    // ad-hoc; a signed helper still verifies the staging copy against its pinned certificate.
    let plugin_changed = sync_plugin(&app_path, true);
    if plugin_changed {
        restart_coreaudiod();
    }
    bootstrap_daemon()?;
    ffi::log_info(&format!(
        "installed helper {HELPER_PATH} and daemon {DAEMON_LABEL} for {}",
        app_path.display()
    ));
    Ok(())
}

/// Clear this version's daemon/helper (and the installed plug-in when it is not already this App's
/// own matching version), clear legacy kits, then install and bootstrap again. This explicit
/// administrator path syncs the HAL plug-in itself (allowing an unsigned plug-in in ad-hoc mode)
/// and restarts coreaudiod once when the plug-in or legacy components changed.
pub fn cmd_reinstall(app: &str) -> Result<(), String> {
    let app_path = validate_app(app)?;
    bootout_quiet(DAEMON_LABEL);
    // The old daemon may have been stopped while holding the fast rhythm.
    let mut rhythm = LinkRhythm::new();
    rhythm.restore();

    for stale in [
        PathBuf::from(PLIST_PATH),
        PathBuf::from(HELPER_PATH),
        PathBuf::from(format!("{HELPER_PATH}.new")),
        PathBuf::from(format!("{PLIST_PATH}.new")),
    ] {
        if let Err(error) = remove_path(&stale) {
            ffi::log_error(&format!("reinstall: {error}"));
        }
    }

    let legacy_changed = remove_legacy_kit();

    let bundled_plugin = bundled_plugin_path(&app_path);
    let want = read_bundle_version(&bundled_plugin);
    let have = read_bundle_version(Path::new(PLUGIN_PATH));
    let installed_plugin = Path::new(PLUGIN_PATH);
    let keep_plugin = match (&want, &have) {
        (Some(want_version), Some(have_version)) if want_version == have_version => {
            signing::static_accepts(installed_plugin, Some(PLUGIN_BUNDLE_ID)).is_ok()
        }
        _ => false,
    };
    // Remove a missing/changed/foreign plug-in so the explicit CLI sync below installs a fresh
    // root-owned staging copy. (The daemon startup sync skips ad-hoc automatic installs.)
    let reinstall_plugin = want.is_some() && !keep_plugin;
    if reinstall_plugin && path_exists(installed_plugin) {
        match remove_path(installed_plugin) {
            Ok(true) => {
                ffi::log_info("reinstall: removed the installed HAL plug-in for a clean copy");
            }
            Ok(false) => {}
            Err(error) => return Err(format!("cannot remove installed HAL plug-in: {error}")),
        }
    } else if keep_plugin {
        ffi::log_info("installed HAL plug-in is this App's own matching build; kept");
    }

    let exe =
        std::env::current_exe().map_err(|error| format!("cannot locate this helper: {error}"))?;
    copy_helper_atomic(&exe)?;
    write_daemon_plist(&app_path)?;
    // Explicit administrator repair: install the plug-in through the root-owned staging path.
    // Unsigned plug-ins are allowed only here and in --install when the helper is ad-hoc.
    let plugin_changed = sync_plugin(&app_path, true);
    if legacy_changed || plugin_changed {
        restart_coreaudiod();
    }
    bootstrap_daemon()?;
    ffi::log_info(&format!(
        "reinstalled helper {HELPER_PATH} and daemon {DAEMON_LABEL} for {}",
        app_path.display()
    ));
    Ok(())
}
