//! Tauri commands exposed to the UI (`ui/src/lib/api.ts`).
//!
//! Command names and argument keys match the TypeScript wrappers exactly. Every argument here
//! is a single word, so Tauri's default camelCase argument mapping produces the same key the
//! frontend sends (`{ prefs }`, `{ profiles }`, `{ kind }`, `{ enabled }`, `{ open }`,
//! `{ cue }`, `{ side, effect }`, `{ json }`).
//!
//! Blocking work (CoreAudio queries, `osascript` privilege prompts, `open`) runs on the
//! blocking pool through [`tauri::async_runtime::spawn_blocking`], so the webview and the
//! engine thread are never stalled by an administrator password dialog.

use std::sync::Arc;

use ds_core::config::{Preferences, ProfilesConfig};
use ds_core::haptic::HapticCue;
use ds_core::triggers::{TriggerEffectConfig, TriggerSide};
use tauri::State;

use crate::engine::{AudioDriverStatus, ControllerEngine, PermissionStatus};
use crate::storage::ConfigBundle;

/// Read `preferences.json` (never fails: corrupt/missing files fall back to defaults).
#[tauri::command]
pub async fn get_preferences(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<Preferences, String> {
    Ok(state.preferences())
}

/// Persist `preferences.json`, update launch-at-login and apply the prefs live.
#[tauri::command]
pub async fn save_preferences(
    state: State<'_, Arc<ControllerEngine>>,
    prefs: Preferences,
) -> Result<(), String> {
    state.save_preferences(prefs)
}

/// Read `profiles.json` (never fails: corrupt/missing files fall back to defaults).
#[tauri::command]
pub async fn get_profiles(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<ProfilesConfig, String> {
    Ok(state.profiles())
}

/// Persist `profiles.json` and apply profile/passthrough changes live.
#[tauri::command]
pub async fn save_profiles(
    state: State<'_, Arc<ControllerEngine>>,
    profiles: ProfilesConfig,
) -> Result<(), String> {
    state.save_profiles(profiles)
}

/// Current runtime snapshot (also streamed every ~33 ms on `ds://status`).
#[tauri::command]
pub async fn get_live_status(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<crate::engine::LiveStatus, String> {
    Ok(state.get_live_status())
}

/// Bluetooth audio driver self-check plus the current default input and DualSense mic facts.
#[tauri::command]
pub async fn get_audio_driver_status(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<AudioDriverStatus, String> {
    let engine = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || engine.audio_driver_status())
        .await
        .map_err(|error| format!("读取音频驱动状态失败：{error}"))
}

/// Read the Accessibility and Input Monitoring grants (never prompts).
#[tauri::command]
pub async fn get_permissions(
    _state: State<'_, Arc<ControllerEngine>>,
) -> Result<PermissionStatus, String> {
    Ok(ControllerEngine::permissions())
}

/// Open the matching pane of System Settings.
#[tauri::command]
pub async fn open_permission_settings(kind: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || crate::mac::permissions::open_settings(&kind))
        .await
        .map_err(|error| format!("打开系统设置失败：{error}"))
}

/// Pause or resume desktop control (also clears held keys/mouse buttons).
#[tauri::command]
pub async fn set_desktop_enabled(
    state: State<'_, Arc<ControllerEngine>>,
    enabled: bool,
) -> Result<(), String> {
    state.set_desktop_enabled(enabled);
    Ok(())
}

/// The main window became visible or hidden; status is streamed only while it is visible.
#[tauri::command]
pub async fn set_ui_visible(
    state: State<'_, Arc<ControllerEngine>>,
    visible: bool,
) -> Result<(), String> {
    state.set_ui_visible(visible);
    Ok(())
}

/// Set the explicit manual microphone override.
#[tauri::command]
pub async fn set_manual_mic(
    state: State<'_, Arc<ControllerEngine>>,
    open: bool,
) -> Result<(), String> {
    state.set_manual_mic(open);
    Ok(())
}

/// Play a built-in haptic cue on the controller (Bluetooth coils or USB voice coils).
#[tauri::command]
pub async fn test_haptic(
    state: State<'_, Arc<ControllerEngine>>,
    cue: HapticCue,
) -> Result<(), String> {
    state.test_haptic(cue)
}

/// Preview a trigger effect briefly, then restore the active profile's effect.
#[tauri::command]
pub async fn preview_trigger(
    state: State<'_, Arc<ControllerEngine>>,
    side: TriggerSide,
    effect: TriggerEffectConfig,
) -> Result<(), String> {
    state.preview_trigger(side, effect)
}

/// Play a brief farewell haptic cue and power off the connected Bluetooth DualSense controller.
#[tauri::command]
pub async fn power_off_controller(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<(), String> {
    let engine = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || engine.power_off_controller())
        .await
        .map_err(|error| format!("关闭手柄电源失败：{error}"))?
}

/// Install/reinstall the privileged Bluetooth audio helper (prompts for admin rights).
#[tauri::command]
pub async fn install_audio_driver(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<String, String> {
    let engine = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || engine.install_audio_driver())
        .await
        .map_err(|error| format!("安装音频驱动失败：{error}"))?
}

/// Remove remnants of older DS Control audio drivers (prompts for admin rights).
#[tauri::command]
pub async fn clean_legacy_driver(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<String, String> {
    let engine = Arc::clone(&state);
    tauri::async_runtime::spawn_blocking(move || engine.clean_legacy_driver())
        .await
        .map_err(|error| format!("清理旧版驱动失败：{error}"))?
}

/// Restore both configuration documents to their defaults and return the new bundle.
#[tauri::command]
pub async fn reset_defaults(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<ConfigBundle, String> {
    state.reset_defaults()
}

/// Export `{ "preferences": …, "profiles": … }` as pretty-printed JSON.
#[tauri::command]
pub async fn export_config_json(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<String, String> {
    Ok(state.export_config_json())
}

/// Parse, persist and apply a `{ "preferences": …, "profiles": … }` JSON bundle.
#[tauri::command]
pub async fn import_config_json(
    state: State<'_, Arc<ControllerEngine>>,
    json: String,
) -> Result<ConfigBundle, String> {
    state.import_config_json(&json)
}

/// Return the latest L1 overlay snapshot if armed/shown, preventing a blank frame on cold start.
#[tauri::command]
pub async fn get_l1_overlay_snapshot(
    state: State<'_, Arc<ControllerEngine>>,
) -> Result<Option<ds_core::overlay::OverlaySnapshot>, String> {
    Ok(state.latest_overlay_snapshot())
}
