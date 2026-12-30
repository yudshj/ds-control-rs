//! Configuration persistence, split into two independent documents.
//!
//! The application-support directory (`~/Library/Application Support/com.hanyd.ds-control/`)
//! contains:
//!
//! * `preferences.json` — [`Preferences`] (language, launch/minimize behaviour, microphone
//!   policy, haptics, Bluetooth speaker, lights);
//! * `profiles.json` — [`ProfilesConfig`] (global profile, per-app overrides and passthrough).
//!
//! The two files are deliberately independent: saving a language change can never make the
//! profiles file fail validation, and a corrupt document falls back to its defaults with a log
//! line instead of blocking the UI. Every write goes to a temporary file in the same directory
//! and is then renamed into place, so a crash mid-save can never leave a half-written document.
//!
//! [`ConfigBundle`] is the portable `{ "preferences": …, "profiles": … }` format used by
//! export/import and returned by the reset/import commands.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ds_core::config::{default_preferences, default_profiles, Preferences, ProfilesConfig};
use serde::{Deserialize, Serialize};
use tracing::{warn, debug};

/// Application identifier used for the support directory and the LaunchAgent label.
pub const APP_IDENTIFIER: &str = "com.hanyd.ds-control";
/// Directory under `~/Library/Application Support` holding DS Control's JSON documents.
pub const SUPPORT_DIR_NAME: &str = "com.hanyd.ds-control";

/// Portable configuration bundle: `{ "preferences": …, "profiles": … }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigBundle {
    pub preferences: Preferences,
    pub profiles: ProfilesConfig,
}

impl ConfigBundle {
    pub fn new(preferences: Preferences, profiles: ProfilesConfig) -> Self {
        Self {
            preferences,
            profiles,
        }
    }

    pub fn defaults() -> Self {
        Self {
            preferences: default_preferences(),
            profiles: default_profiles(),
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The DeepSeek Control configuration root (`~/Library/Application Support/com.hanyd.ds-control`).
pub fn default_root() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| {
            warn!("HOME is not set; falling back to the system temporary directory for config");
            std::env::temp_dir()
        });
    home.join("Library")
        .join("Application Support")
        .join(SUPPORT_DIR_NAME)
}

/// Read/write access to the two JSON configuration files.
#[derive(Debug, Clone)]
pub struct Storage {
    preferences_path: PathBuf,
    profiles_path: PathBuf,
}

impl Storage {
    /// Create a storage handle for the default support directory, creating it if needed.
    ///
    /// Construction is infallible: a directory that cannot be created is logged and loading
    /// still falls back to defaults, so a filesystem problem can never block app startup.
    pub fn new() -> Self {
        Self::with_root(default_root())
    }

    /// Create a storage handle for an explicit root directory (used by tests).
    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        if let Err(error) = fs::create_dir_all(&root) {
            warn!(path = %root.display(), %error, "could not create configuration directory");
        } else {
            debug!(path = %root.display(), "configuration directory ready");
        }
        let preferences_path = root.join("preferences.json");
        let profiles_path = root.join("profiles.json");
        Self {
            preferences_path,
            profiles_path,
        }
    }

    /// Load `preferences.json`, falling back to [`default_preferences`] on any error.
    ///
    /// A missing file is normal on first launch and is not logged as a warning. A malformed
    /// document is logged and ignored so the UI still starts with usable defaults.
    pub fn load_preferences(&self) -> Preferences {
        match fs::read_to_string(&self.preferences_path) {
            Ok(text) => match Preferences::from_json_str(&text) {
                Ok(prefs) => prefs,
                Err(error) => {
                    warn!(
                        path = %self.preferences_path.display(),
                        %error,
                        "invalid preferences.json; falling back to defaults"
                    );
                    default_preferences()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                debug!(path = %self.preferences_path.display(), "preferences.json not found; using defaults");
                default_preferences()
            }
            Err(error) => {
                warn!(
                    path = %self.preferences_path.display(),
                    %error,
                    "could not read preferences.json; falling back to defaults"
                );
                default_preferences()
            }
        }
    }

    /// Load `profiles.json`, falling back to [`default_profiles`] on any error.
    pub fn load_profiles(&self) -> ProfilesConfig {
        match fs::read_to_string(&self.profiles_path) {
            Ok(text) => match ProfilesConfig::from_json_str(&text) {
                Ok(profiles) => profiles,
                Err(error) => {
                    warn!(
                        path = %self.profiles_path.display(),
                        %error,
                        "invalid profiles.json; falling back to defaults"
                    );
                    default_profiles()
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                debug!(path = %self.profiles_path.display(), "profiles.json not found; using defaults");
                default_profiles()
            }
            Err(error) => {
                warn!(
                    path = %self.profiles_path.display(),
                    %error,
                    "could not read profiles.json; falling back to defaults"
                );
                default_profiles()
            }
        }
    }

    /// Atomically write `preferences.json`.
    pub fn save_preferences(&self, preferences: &Preferences) -> Result<(), String> {
        let mut text = serde_json::to_string_pretty(preferences)
            .map_err(|error| format!("无法序列化 preferences.json：{error}"))?;
        text.push('\n');
        atomic_write(&self.preferences_path, text.as_bytes())
            .map_err(|error| format!("无法保存 preferences.json：{error}"))
    }

    /// Atomically write `profiles.json`.
    pub fn save_profiles(&self, profiles: &ProfilesConfig) -> Result<(), String> {
        let mut text = serde_json::to_string_pretty(profiles)
            .map_err(|error| format!("无法序列化 profiles.json：{error}"))?;
        text.push('\n');
        atomic_write(&self.profiles_path, text.as_bytes())
            .map_err(|error| format!("无法保存 profiles.json：{error}"))
    }

    /// Serialize a portable `{ "preferences": …, "profiles": … }` document.
    pub fn export_bundle(&self, preferences: &Preferences, profiles: &ProfilesConfig) -> String {
        export_bundle(preferences, profiles)
    }

    /// Parse a portable `{ "preferences": …, "profiles": … }` document.
    pub fn import_bundle(&self, json: &str) -> Result<(Preferences, ProfilesConfig), String> {
        import_bundle(json)
    }
}

impl Default for Storage {
    fn default() -> Self {
        Self::new()
    }
}

/// Serialize `preferences` and `profiles` as `{ "preferences": …, "profiles": … }`.
pub fn export_bundle(preferences: &Preferences, profiles: &ProfilesConfig) -> String {
    let bundle = ConfigBundle::new(preferences.clone(), profiles.clone());
    match serde_json::to_string_pretty(&bundle) {
        Ok(text) => text,
        Err(error) => {
            warn!(%error, "could not serialize configuration bundle");
            "{}".to_string()
        }
    }
}

/// Parse `{ "preferences": …, "profiles": … }`.
///
/// Both top-level keys are required. The contents themselves are tolerant (`Preferences`
/// and `ProfilesConfig` default missing fields), matching the files on disk.
pub fn import_bundle(json: &str) -> Result<(Preferences, ProfilesConfig), String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| format!("配置 JSON 解析失败：{error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "配置 JSON 顶层必须是一个对象".to_string())?;
    if !object.contains_key("preferences") {
        return Err("配置 JSON 缺少 \"preferences\" 字段".to_string());
    }
    if !object.contains_key("profiles") {
        return Err("配置 JSON 缺少 \"profiles\" 字段".to_string());
    }
    let bundle: ConfigBundle = serde_json::from_value(value)
        .map_err(|error| format!("配置内容无效：{error}"))?;
    Ok((bundle.preferences, bundle.profiles))
}

/// Write `contents` to a temporary sibling file and rename it over `path`.
///
/// The temporary name includes the process id and a monotonic counter so two concurrent saves
/// can never clobber each other's staging file. The rename is atomic on the same volume.
pub fn atomic_write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| format!("无法创建目录 {}：{error}", parent.display()))?;
    let file_name = path
        .file_name()
        .ok_or_else(|| format!("无效的文件路径：{}", path.display()))?
        .to_string_lossy();
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(
        ".{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        counter
    ));
    let result = (|| -> Result<(), String> {
        let mut file = File::create(&temp_path)
            .map_err(|error| format!("无法创建临时文件 {}：{error}", temp_path.display()))?;
        file.write_all(contents)
            .map_err(|error| format!("无法写入临时文件 {}：{error}", temp_path.display()))?;
        file.flush()
            .map_err(|error| format!("无法刷新临时文件 {}：{error}", temp_path.display()))?;
        // Best-effort durability: sync errors (e.g. unusual filesystems) do not prevent the
        // atomic rename, but the file contents are already flushed.
        let _ = file.sync_all();
        drop(file);
        fs::rename(&temp_path, path).map_err(|error| {
            format!(
                "无法替换配置文件 {}（临时文件 {}）：{error}",
                path.display(),
                temp_path.display()
            )
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}
