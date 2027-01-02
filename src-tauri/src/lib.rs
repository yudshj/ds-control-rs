//! DS Control — Tauri 2 application entry point.
//!
//! This crate wires the platform-neutral `ds-core` logic, the macOS platform layer
//! (`mac::*`), persistent storage and the runtime engine into the Tauri shell, then exposes
//! the 17 commands from `ui/src/lib/api.ts`, the `ds://status` live stream, the menu-bar tray
//! icon and the close-to-tray behaviour.

mod commands;
mod engine;
mod mac;
mod storage;

use std::sync::Arc;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, RunEvent, WindowEvent};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

pub use engine::ControllerEngine;

/// Initialize logging once. `RUST_LOG` overrides the default `info` filter.
fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

/// The web view also reports its own visibility (minimised, covered); these calls cover the
/// moments it cannot, such as being shown again after its process was suspended.
fn set_ui_visible(app: &tauri::AppHandle, visible: bool) {
    if let Some(engine) = app.try_state::<Arc<ControllerEngine>>() {
        engine.set_ui_visible(visible);
    }
}

/// Bring the main window back from hidden/minimized state.
fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        set_ui_visible(app, true);
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        // A hidden app may still be inactive after show(); ask macOS to bring it forward.
        #[cfg(target_os = "macos")]
        {
            let _ = app.show();
            let _ = window.set_focus();
        }
    }
}

/// Left-click behaviour: hide a focused visible window, otherwise reveal and focus it.
fn toggle_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let visible_and_focused = window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false);
    if visible_and_focused {
        let _ = window.hide();
        set_ui_visible(app, false);
    } else {
        show_main_window(app);
    }
}

/// Create the macOS menu-bar tray icon with its right-click menu and left-click handler.
#[allow(deprecated)]
fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "tray-open", "打开主窗口", true, None::<&str>)?;
    let desktop_item = MenuItem::with_id(
        app,
        "tray-desktop",
        "暂停/恢复桌面控制",
        true,
        None::<&str>,
    )?;
    let mic_item = MenuItem::with_id(app, "tray-mic", "手动开麦/闭麦", true, None::<&str>)?;
    let power_off_item = MenuItem::with_id(app, "tray-power-off", "关闭手柄电源…", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", "退出 DS Control RS", true, None::<&str>)?;
    let separator_one = PredefinedMenuItem::separator(app)?;
    let separator_two = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &separator_one,
            &desktop_item,
            &mic_item,
            &power_off_item,
            &separator_two,
            &quit_item,
        ],
    )?;

    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray@2x.png"))?;
    TrayIconBuilder::with_id("ds-control-tray")
        .icon(icon)
        .icon_as_template(true)
        .tooltip("DS Control RS")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            if event.id() == "tray-open" {
                show_main_window(app);
            } else if event.id() == "tray-desktop" {
                if let Some(engine) = app.try_state::<Arc<ControllerEngine>>() {
                    engine.toggle_desktop();
                }
            } else if event.id() == "tray-mic" {
                if let Some(engine) = app.try_state::<Arc<ControllerEngine>>() {
                    engine.toggle_manual_mic();
                }
            } else if event.id() == "tray-power-off" {
                if let Some(engine) = app.try_state::<Arc<ControllerEngine>>() {
                    let engine = Arc::clone(engine.inner());
                    let prefs = engine.preferences();
                    let zh = !matches!(prefs.language, ds_core::config::Language::En);
                    let status = engine.get_live_status();
                    if !status.connected {
                        mac::dialog::show_notice(
                            zh,
                            if zh { "手柄未连接" } else { "No controller connected" },
                            if zh {
                                "当前没有已连接的蓝牙 DualSense 手柄。"
                            } else {
                                "Connect a DualSense controller over Bluetooth first."
                            },
                        );
                    } else if status.transport != Some(ds_core::protocol::Transport::Bluetooth) {
                        mac::dialog::show_notice(
                            zh,
                            if zh { "有线模式无法关机" } else { "Unavailable over USB" },
                            if zh {
                                "仅蓝牙连接时支持关闭手柄电源，有线连接请直接拔下 USB 线。"
                            } else {
                                "Powering off is only supported over Bluetooth. Unplug the USB cable to turn off a wired controller."
                            },
                        );
                    } else if mac::dialog::confirm_power_off(zh) {
                        let app_handle = app.clone();
                        std::thread::spawn(move || {
                            if let Err(error) = engine.power_off_controller() {
                                let _ = app_handle.run_on_main_thread(move || {
                                    mac::dialog::show_notice(
                                        zh,
                                        if zh { "关闭手柄电源失败" } else { "Could not power off controller" },
                                        &error,
                                    );
                                });
                            }
                        });
                    }
                }
            } else if event.id() == "tray-quit" {
                if let Some(engine) = app.try_state::<Arc<ControllerEngine>>() {
                    engine.shutdown();
                }
                app.exit(0);
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    info!("menu-bar tray icon ready");
    Ok(())
}

/// Start the Tauri application.
pub fn run() {
    init_logging();
    info!("starting DS Control RS");

    let builder = tauri::Builder::default()
        .setup(|app| {
            // Before the engine: its first `arm` needs the panel.
            #[cfg(target_os = "macos")]
            if let Err(error) = mac::overlay::install(app.handle()) {
                warn!(%error, "could not prepare the L1 HUD");
            }
            let engine = ControllerEngine::new(app.handle().clone());
            app.manage(Arc::clone(&engine));
            if let Err(error) = setup_tray(app) {
                warn!(%error, "could not create the menu-bar tray icon");
            }
            info!("DS Control RS is ready");
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let minimize_to_tray = window
                    .app_handle()
                    .try_state::<Arc<ControllerEngine>>()
                    .map(|engine| engine.minimize_to_tray())
                    .unwrap_or(false);
                if minimize_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                    set_ui_visible(window.app_handle(), false);
                } else {
                    // The hidden overlay window would otherwise keep the app running.
                    if let Some(engine) = window.app_handle().try_state::<Arc<ControllerEngine>>() {
                        engine.shutdown();
                    }
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_preferences,
            commands::save_preferences,
            commands::get_profiles,
            commands::save_profiles,
            commands::get_live_status,
            commands::get_audio_driver_status,
            commands::get_permissions,
            commands::open_permission_settings,
            commands::set_desktop_enabled,
            commands::set_manual_mic,
            commands::set_ui_visible,
            commands::test_haptic,
            commands::preview_trigger,
            commands::power_off_controller,
            commands::install_audio_driver,
            commands::clean_legacy_driver,
            commands::reset_defaults,
            commands::export_config_json,
            commands::import_config_json,
            commands::get_l1_overlay_snapshot,
        ]);

    let app = match builder.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "failed to build the Tauri application");
            return;
        }
    };

    app.run(|app_handle, event| match event {
        RunEvent::Exit => {
            if let Some(engine) = app_handle.try_state::<Arc<ControllerEngine>>() {
                engine.shutdown();
            }
        }
        // Clicking the Dock icon after the window was sent to the menu bar should bring it back.
        RunEvent::Reopen { .. } => show_main_window(app_handle),
        _ => {}
    });
}
