//! The runtime engine: HID input, desktop mapping, triggers, lights, haptics, battery,
//! microphone policy and Bluetooth audio, all wired together on one low-latency thread.
//!
//! Threading model:
//!
//! * the HID thread owned by [`HidManager`] posts [`HidEvent`]s into the engine channel and
//!   hands Bluetooth microphone packets **directly** to [`XpcAudio::handle_mic_report`] without
//!   crossing a channel or the main thread;
//! * the single engine thread drains HID events and commands, runs the Bluetooth 10.67 ms audio
//!   slot loop, the 40 ms microphone policy tick, the ~30 Hz light/output tick and the 250 ms
//!   front-application poll;
//! * the XPC audio callback thread decodes/forwards 48 kHz mono microphone PCM into the shared
//!   [`VoiceLoudness`] meter (used by the reactive lightbar);
//! * Tauri commands only read immutable config snapshots, update atomics and post small
//!   commands; blocking driver installation runs off the UI thread.
//!
//! The engine itself is split into [`ControllerEngine`] (cheap shared handle used by commands
//! and the tray) and [`EngineShared`] (state that outlives the thread) so the engine thread
//! never owns an `Arc<ControllerEngine>` and shutdown cannot deadlock.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use ds_core::config::{Binding, InputId, MediaKey, MouseButton, Preferences, Profile, ProfilesConfig};
use ds_core::haptic::{synthesize_cue, HapticCue};
use ds_core::idle::{idle_power_off_timeout, is_user_activity, IdleInput, IdleWatch};
use ds_core::light::{compute_light, LightFrame, LightInput};
use ds_core::link::{FastLinkGate, LinkCommand, LinkInput};
use ds_core::loudness::VoiceLoudness;
use ds_core::mapper::{InputMapper, MapperEvent};
use ds_core::mic_policy::{MicPolicyEngine, MicPolicyInput, MicReason};
use ds_core::output::PadOutputState;
use ds_core::overlay::{
    extra_rows, is_overlay_shortcut, overlay_bindings, OverlayBinding, OverlayCommand, OverlayGate,
    OverlayInput, OverlaySnapshot,
};
use ds_core::protocol::{
    build_bt_audio_config, build_bt_mic_control, build_bt_power_off_feature_report,
    build_usb_unlock_report, coil_pcm_from_48k, parse_bt_input, parse_usb_input,
    BluetoothComposer, Buttons, ImuCalibration, InputState, Transport,
    BT_POWER_OFF_FEATURE_REPORT_ID,
};
use ds_core::triggers::{TriggerEffectConfig, TriggerSide};
use parking_lot::{Condvar, Mutex, RwLock};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tracing::{debug, error, info, warn};

use crate::mac::audio_devices::{self, TemporaryInputPin};
use crate::mac::cursor_scale::{CursorScaleController, PhysicalMouseMonitor};
use crate::mac::front_app;
use crate::mac::hid::{HidEvent, HidManager};
use crate::mac::input::MacInputInjector;
use crate::mac::overlay;
use crate::mac::permissions;
use crate::mac::usb_coils::{UsbCoilsClient, UsbMicMonitor};
use crate::mac::xpc_audio::XpcAudio;
use crate::storage::{self, ConfigBundle, Storage};

/// The status event emitted ~30 times per second for the UI, while its window is visible.
pub const STATUS_EVENT: &str = "ds://status";
pub const MAIN_WINDOW_LABEL: &str = "main";
/// Snapshot event for the L1 HUD window; sent on changes only.
pub const L1_OVERLAY_EVENT: &str = "ds://l1-overlay";

/// Cadence of the light/output/status tick (~30 Hz).
const LIGHT_INTERVAL: Duration = Duration::from_millis(33);
/// Cadence of the microphone policy tick.
const MIC_TICK: Duration = Duration::from_millis(40);
/// Cadence of the frontmost-application poll.
const FRONT_POLL: Duration = Duration::from_millis(250);
/// One Bluetooth audio slot: 32 coil samples at 3 kHz = 32/3000 s ≈ 10.67 ms.
const BT_SLOT: Duration = Duration::from_nanos(10_666_667);
/// How long a `preview_trigger` effect stays applied before the profile effect returns.
const PREVIEW_DURATION: Duration = Duration::from_millis(1200);
/// Delay before re-sending the Bluetooth microphone enable sequence when no packet arrived.
const MIC_RESEND_DELAY: Duration = Duration::from_millis(500);
/// Maximum number of microphone enable re-sends per open edge.
const MIC_RESEND_LIMIT: u8 = 3;
/// Cadence of the background CoreAudio active-client poller (off the real-time engine thread).
const CLIENT_POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Cooldown between pin/restore retries after a CoreAudio failure, so a missing device cannot
/// turn the 40 ms microphone tick into a CoreAudio IPC storm.
const PIN_RETRY_DELAY: Duration = Duration::from_secs(1);
/// Minimum interval between repeated pin/restore failure log lines.
const PIN_ERROR_LOG_INTERVAL: Duration = Duration::from_secs(5);
/// Retry cadence for HID startup when Input Monitoring is missing or another instance holds
/// the controller; also the cooldown between USB voice-coil helper health checks.
const HID_RETRY_DELAY: Duration = Duration::from_secs(2);
/// Cooldown between USB voice-coil helper `is_running` / `ensure_started` retries.
const USB_COILS_RETRY_DELAY: Duration = Duration::from_secs(2);
/// Minimum interval between repeated USB voice-coil reconnect failure log lines.
const USB_COILS_ERROR_LOG_INTERVAL: Duration = Duration::from_secs(10);
/// `InputMapper` reports scroll in wheel units; the macOS injector posts pixel-unit wheel
/// events. At the default `scroll_speed` of 12 units/s this gives ~1200 px/s, matching the
/// cursor's default sensitivity.
const SCROLL_PIXELS_PER_UNIT: f64 = 100.0;
/// Ratchet pitch for right-stick scroll haptics: one crisp `ScrollTick` pulse per 120 px moved.
const SCROLL_RATCHET_PITCH_PX: f64 = 120.0;
/// Minimum interval between consecutive scroll ticks (max 20 Hz, prevents blurring into a buzz).
const SCROLL_RATCHET_MIN_GAP: Duration = Duration::from_millis(50);
/// Idle pause after which the ratchet accumulator resets so the next gentle nudge clicks crisply.
const SCROLL_RATCHET_RESET_IDLE: Duration = Duration::from_millis(180);

#[derive(Default)]
struct ScrollRatchet {
    accum_px: f64,
    last_move: Option<Instant>,
    last_click: Option<Instant>,
}

impl ScrollRatchet {
    fn moved(&mut self, distance_px: f64, now: Instant) -> bool {
        let step = distance_px.abs();
        if !step.is_finite() || step <= 0.0 {
            return false;
        }
        if self
            .last_move
            .is_some_and(|prev| now.saturating_duration_since(prev) >= SCROLL_RATCHET_RESET_IDLE)
        {
            self.accum_px = 0.0;
        }
        self.last_move = Some(now);
        self.accum_px += step;
        if self.accum_px < SCROLL_RATCHET_PITCH_PX {
            return false;
        }
        self.accum_px %= SCROLL_RATCHET_PITCH_PX;
        if self
            .last_click
            .is_some_and(|prev| now.saturating_duration_since(prev) < SCROLL_RATCHET_MIN_GAP)
        {
            return false;
        }
        self.last_click = Some(now);
        true
    }

    fn reset(&mut self) {
        self.accum_px = 0.0;
        self.last_move = None;
        self.last_click = None;
    }
}

/// Frontend `LiveStatus` contract (see `ui/src/lib/api.ts`); every field name is snake_case
/// and matches the TypeScript interface exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveStatus {
    pub connected: bool,
    pub transport: Option<Transport>,
    pub dual_link_bt_coils: bool,
    pub battery: u8,
    pub charging: bool,
    pub fast_link_7_5ms: bool,
    pub desktop_enabled: bool,
    pub active_profile_name: String,
    pub front_app_bundle_id: Option<String>,
    pub passthrough_active: bool,
    pub mic_open: bool,
    pub mic_reason: String,
    pub hal_lease_active: bool,
    pub voice_level: f32,
    pub lightbar_rgb: [u8; 3],
    pub left_x: f64,
    pub left_y: f64,
    pub right_x: f64,
    pub right_y: f64,
    pub l2: f64,
    pub r2: f64,
    pub pressed_buttons: Vec<String>,
}

impl Default for LiveStatus {
    fn default() -> Self {
        Self {
            connected: false,
            transport: None,
            dual_link_bt_coils: false,
            battery: 0,
            charging: false,
            fast_link_7_5ms: false,
            desktop_enabled: true,
            active_profile_name: "Global".to_string(),
            front_app_bundle_id: None,
            passthrough_active: false,
            mic_open: false,
            mic_reason: "none".to_string(),
            hal_lease_active: false,
            voice_level: 0.0,
            lightbar_rgb: [0, 0, 0],
            left_x: 0.0,
            left_y: 0.0,
            right_x: 0.0,
            right_y: 0.0,
            l2: 0.0,
            r2: 0.0,
            pressed_buttons: Vec::new(),
        }
    }
}

/// Frontend `AudioDriverStatus` contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioDriverStatus {
    pub helper_installed: bool,
    pub helper_connected: bool,
    pub hal_plugin_installed: bool,
    pub legacy_driver_detected: bool,
    pub legacy_details: Vec<String>,
    pub current_default_input: Option<String>,
    pub dualsense_mic_available: bool,
}

/// Frontend `PermissionStatus` contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionStatus {
    pub accessibility: bool,
    pub input_monitoring: bool,
}

/// Messages from Tauri commands and the tray into the engine thread.
enum EngineCommand {
    /// Wake the loop to re-check atomics / timers.
    Wake,
    PlayHaptic(HapticCue),
    PreviewTrigger {
        side: TriggerSide,
        effect: TriggerEffectConfig,
    },
    PreferencesUpdated(Preferences),
    ProfilesUpdated(ProfilesConfig),
    /// Physical mouse or trackpad input detected by the listen-only event tap.
    PhysicalMouseActivity,
    /// User closed the microphone manually: clear the mapper's latched binding toggle too.
    ClearMicToggle,
    /// Play a brief farewell haptic cue over Bluetooth and power off the controller via feature report 0x08.
    PowerOffController(Sender<Result<(), String>>),
    Shutdown,
}

struct PendingPowerOff {
    fire_at: Instant,
    reply: Sender<Result<(), String>>,
}

struct ConfigState {
    preferences: Preferences,
    profiles: ProfilesConfig,
}

/// Active input-client lists collected off the real-time engine thread.
#[derive(Default)]
struct AudioClientCache {
    /// `active_input_client_names()` for the Bluetooth/DualSense virtual microphone path.
    bt_clients: Vec<String>,
    /// `active_usb_dualsense_mic_clients()` for the physical USB DualSense microphone path.
    usb_clients: Vec<String>,
}

/// Lightweight 250 ms background poller for CoreAudio active-input clients.
///
/// CoreAudio process-object queries can block on `coreaudiod`; keeping them out of the engine
/// loop protects the 10.67 ms Bluetooth slots and desktop input latency. The engine only reads
/// the cached vectors.
struct AudioClientPoller {
    connected: AtomicBool,
    bt_link_active: AtomicBool,
    hal_lease_active: Arc<AtomicBool>,
    cache: RwLock<AudioClientCache>,
    stop: AtomicBool,
    wait_lock: Mutex<()>,
    wait_cv: Condvar,
}

impl AudioClientPoller {
    fn new(hal_lease_active: Arc<AtomicBool>) -> Self {
        Self {
            connected: AtomicBool::new(false),
            bt_link_active: AtomicBool::new(false),
            hal_lease_active,
            cache: RwLock::new(AudioClientCache::default()),
            stop: AtomicBool::new(false),
            wait_lock: Mutex::new(()),
            wait_cv: Condvar::new(),
        }
    }

    fn set_link(&self, connected: bool, bt_link_active: bool) {
        self.connected.store(connected, Ordering::Relaxed);
        self.bt_link_active.store(bt_link_active, Ordering::Relaxed);
        let _guard = self.wait_lock.lock();
        self.wait_cv.notify_all();
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let _guard = self.wait_lock.lock();
        self.wait_cv.notify_all();
    }

    fn bt_clients(&self) -> Vec<String> {
        self.cache.read().bt_clients.clone()
    }

    fn usb_clients(&self) -> Vec<String> {
        self.cache.read().usb_clients.clone()
    }

    fn run(self: Arc<Self>) {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let connected = self.connected.load(Ordering::Relaxed);
            let bt = self.bt_link_active.load(Ordering::Relaxed);
            let hal = self.hal_lease_active.load(Ordering::Relaxed);
            // BT/dual-link clients are only meaningful while the HAL plugin holds a lease;
            // pure USB always watches the physical DualSense microphone's recording clients.
            let (bt_clients, usb_clients) = if connected && (hal || !bt) {
                if bt {
                    let clients = if hal {
                        audio_devices::active_input_client_names()
                    } else {
                        Vec::new()
                    };
                    (clients, Vec::new())
                } else {
                    (Vec::new(), audio_devices::active_usb_dualsense_mic_clients())
                }
            } else {
                (Vec::new(), Vec::new())
            };
            // Never hold the cache lock across CoreAudio calls: the engine reads it every 40 ms.
            {
                let mut cache = self.cache.write();
                if cache.bt_clients != bt_clients {
                    cache.bt_clients = bt_clients;
                }
                if cache.usb_clients != usb_clients {
                    cache.usb_clients = usb_clients;
                }
            }
            let mut guard = self.wait_lock.lock();
            if !self.stop.load(Ordering::Relaxed) {
                let _ = self.wait_cv.wait_for(&mut guard, CLIENT_POLL_INTERVAL);
            }
        }
    }
}

/// State shared between the engine thread, commands and audio/HID callbacks.
struct EngineShared {
    app: AppHandle,
    xpc_audio: Arc<XpcAudio>,
    voice_loudness: Arc<Mutex<VoiceLoudness>>,
    config: RwLock<ConfigState>,
    live: RwLock<LiveStatus>,
    latest_overlay: RwLock<Option<OverlaySnapshot>>,
    desktop_enabled: AtomicBool,
    /// The main window can be seen. Status is only streamed to a window someone can look at:
    /// a hidden web view is woken by every event and costs far more than the engine itself.
    ui_visible: AtomicBool,
    manual_mic: AtomicBool,
    hal_lease_active: Arc<AtomicBool>,
    speaker_lease: Arc<AtomicBool>,
    mic_packets: Arc<AtomicU64>,
    clients: Arc<AudioClientPoller>,
    cmd_tx: Sender<EngineCommand>,
    started: Instant,
}

/// Shared engine handle used by Tauri commands and the tray icon.
pub struct ControllerEngine {
    shared: Arc<EngineShared>,
    storage: Storage,
    /// Serialises configuration persistence (save / reset / import) so concurrent commands
    /// cannot overwrite each other or interleave LaunchAgent changes.
    persist_lock: Mutex<()>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl ControllerEngine {
    /// Create the engine, load configuration, install XPC callbacks and start its thread.
    pub fn new(app: AppHandle) -> Arc<Self> {
        let storage = Storage::new();
        let preferences = storage.load_preferences();
        let profiles = storage.load_profiles();
        let config = ConfigState {
            preferences,
            profiles,
        };

        let xpc_audio = Arc::new(XpcAudio::new());
        let voice_loudness = Arc::new(Mutex::new(VoiceLoudness::new()));
        let hal_lease_active = Arc::new(AtomicBool::new(false));
        let speaker_lease = Arc::new(AtomicBool::new(false));
        let mic_packets = Arc::new(AtomicU64::new(0));
        let clients = Arc::new(AudioClientPoller::new(Arc::clone(&hal_lease_active)));
        let (cmd_tx, cmd_rx) = unbounded::<EngineCommand>();
        let desktop_enabled = AtomicBool::new(true);
        let manual_mic = AtomicBool::new(false);

        // Helper lease -> microphone policy / Bluetooth speaker. The callback runs on the XPC
        // dispatch queue, so it only flips atomics and wakes the engine.
        {
            let hal_lease = Arc::clone(&hal_lease_active);
            let speaker_lease = Arc::clone(&speaker_lease);
            let wake = cmd_tx.clone();
            xpc_audio.set_lease_callback(move |mic, speaker| {
                hal_lease.store(mic, Ordering::Relaxed);
                speaker_lease.store(speaker, Ordering::Relaxed);
                let _ = wake.send(EngineCommand::Wake);
            });
        }
        // Decoded/forwarded 48 kHz mono microphone PCM feeds the shared loudness meter.
        {
            let loudness = Arc::clone(&voice_loudness);
            xpc_audio.set_voice_pcm_callback(move |pcm: &[f32]| {
                loudness.lock().push_f32(pcm);
            });
        }
        {
            let wake = cmd_tx.clone();
            xpc_audio.set_connection_callback(move |ready| {
                info!(ready, "audio helper connection changed");
                let _ = wake.send(EngineCommand::Wake);
            });
        }

        let initial_live = LiveStatus::default();
        let shared = Arc::new(EngineShared {
            app,
            xpc_audio,
            voice_loudness,
            config: RwLock::new(config),
            live: RwLock::new(initial_live),
            latest_overlay: RwLock::new(None),
            desktop_enabled,
            ui_visible: AtomicBool::new(true),
            manual_mic,
            hal_lease_active,
            speaker_lease,
            mic_packets,
            clients,
            cmd_tx,
            started: Instant::now(),
        });

        let engine = Arc::new(Self {
            shared,
            storage,
            persist_lock: Mutex::new(()),
            join: Mutex::new(None),
        });
        let thread_shared = Arc::clone(&engine.shared);
        match thread::Builder::new()
            .name("ds-control-engine".to_string())
            .spawn(move || engine_main(thread_shared, cmd_rx))
        {
            Ok(handle) => {
                *engine.join.lock() = Some(handle);
            }
            Err(error) => {
                error!(%error, "could not spawn engine thread");
                let _ = engine.shared.live.write().mic_reason = "none".to_string();
            }
        }
        engine
    }

    // MARK: - Configuration commands

    pub fn preferences(&self) -> Preferences {
        self.shared.config.read().preferences.clone()
    }

    pub fn profiles(&self) -> ProfilesConfig {
        self.shared.config.read().profiles.clone()
    }

    /// Tell the engine whether the main window can be seen; see `EngineShared::ui_visible`.
    pub fn set_ui_visible(&self, visible: bool) {
        let was = self.shared.ui_visible.swap(visible, Ordering::Relaxed);
        if visible && !was {
            // Send the status the window missed right away.
            let _ = self.shared.cmd_tx.send(EngineCommand::Wake);
        }
    }

    pub fn minimize_to_tray(&self) -> bool {
        self.shared.config.read().preferences.minimize_to_tray
    }

    /// Save `preferences.json`, update the LaunchAgent and apply the new preferences live.
    ///
    /// Profiles live in a separate file, so changing the language or any other preference can
    /// never invalidate or rewrite the profiles document. The LaunchAgent is updated only when
    /// `launch_at_login` actually changes (and only after the JSON was persisted and applied), so
    /// an ordinary preference save can never fail on LaunchAgents permissions.
    pub fn save_preferences(&self, prefs: Preferences) -> Result<(), String> {
        let _persist_guard = self.persist_lock.lock();
        let previous_launch_at_login = self.shared.config.read().preferences.launch_at_login;
        self.storage.save_preferences(&prefs)?;
        {
            let mut config = self.shared.config.write();
            config.preferences = prefs.clone();
        }
        let launch_changed = prefs.launch_at_login != previous_launch_at_login;
        let launch_at_login = prefs.launch_at_login;
        let _ = self
            .shared
            .cmd_tx
            .send(EngineCommand::PreferencesUpdated(prefs.clone()));
        if launch_changed {
            if let Err(error) = apply_launch_at_login(launch_at_login) {
                // Keep every other saved field (e.g. language) but roll the LaunchAgent flag
                // back so JSON, memory and the system agree on the old launch-at-login state.
                warn!(%error, "could not update launch-at-login; rolling back launch_at_login");
                let mut rolled_back = prefs;
                rolled_back.launch_at_login = previous_launch_at_login;
                if let Err(rollback_error) = self.storage.save_preferences(&rolled_back) {
                    error!(%rollback_error, "could not persist the launch_at_login rollback");
                }
                {
                    let mut config = self.shared.config.write();
                    config.preferences = rolled_back.clone();
                }
                let _ = self
                    .shared
                    .cmd_tx
                    .send(EngineCommand::PreferencesUpdated(rolled_back));
                return Err(format!("无法更新登录时启动设置，已保留原值：{error}"));
            }
        }
        Ok(())
    }

    /// Save `profiles.json` and apply the new profile/passthrough state live.
    pub fn save_profiles(&self, profiles: ProfilesConfig) -> Result<(), String> {
        let _persist_guard = self.persist_lock.lock();
        self.storage.save_profiles(&profiles)?;
        {
            let mut config = self.shared.config.write();
            config.profiles = profiles.clone();
        }
        let _ = self.shared.cmd_tx.send(EngineCommand::ProfilesUpdated(profiles));
        Ok(())
    }

    /// Restore both documents to their shipped defaults.
    pub fn reset_defaults(&self) -> Result<ConfigBundle, String> {
        let _persist_guard = self.persist_lock.lock();
        let previous_launch_at_login = self.shared.config.read().preferences.launch_at_login;
        let bundle = ConfigBundle::defaults();
        self.storage.save_preferences(&bundle.preferences)?;
        self.storage.save_profiles(&bundle.profiles)?;
        self.apply_config_bundle(&bundle);
        if bundle.preferences.launch_at_login != previous_launch_at_login {
            apply_launch_at_login(bundle.preferences.launch_at_login)?;
        }
        Ok(bundle)
    }

    /// Parse, persist and apply a portable `{ preferences, profiles }` bundle.
    pub fn import_config_json(&self, json: &str) -> Result<ConfigBundle, String> {
        let _persist_guard = self.persist_lock.lock();
        let previous_launch_at_login = self.shared.config.read().preferences.launch_at_login;
        let (preferences, profiles) = self.storage.import_bundle(json)?;
        self.storage.save_preferences(&preferences)?;
        self.storage.save_profiles(&profiles)?;
        let bundle = ConfigBundle::new(preferences, profiles);
        self.apply_config_bundle(&bundle);
        if bundle.preferences.launch_at_login != previous_launch_at_login {
            apply_launch_at_login(bundle.preferences.launch_at_login)?;
        }
        Ok(bundle)
    }

    /// Serialize the current configuration as `{ preferences, profiles }`.
    pub fn export_config_json(&self) -> String {
        let config = self.shared.config.read();
        self.storage.export_bundle(&config.preferences, &config.profiles)
    }

    fn apply_config_bundle(&self, bundle: &ConfigBundle) {
        {
            let mut config = self.shared.config.write();
            config.preferences = bundle.preferences.clone();
            config.profiles = bundle.profiles.clone();
        }
        let _ = self
            .shared
            .cmd_tx
            .send(EngineCommand::PreferencesUpdated(bundle.preferences.clone()));
        let _ = self
            .shared
            .cmd_tx
            .send(EngineCommand::ProfilesUpdated(bundle.profiles.clone()));
    }

    // MARK: - Live status & runtime commands

    pub fn get_live_status(&self) -> LiveStatus {
        let mut status = self.shared.live.read().clone();
        status.desktop_enabled = self.shared.desktop_enabled.load(Ordering::Relaxed);
        status.hal_lease_active = self.shared.hal_lease_active.load(Ordering::Relaxed);
        status
    }

    /// Latest L1 overlay snapshot, fetched once when the overlay WebView finishes mounting.
    pub fn latest_overlay_snapshot(&self) -> Option<OverlaySnapshot> {
        self.shared.latest_overlay.read().clone()
    }

    pub fn desktop_enabled(&self) -> bool {
        self.shared.desktop_enabled.load(Ordering::Relaxed)
    }

    pub fn set_desktop_enabled(&self, enabled: bool) {
        self.shared.desktop_enabled.store(enabled, Ordering::Relaxed);
        self.shared.live.write().desktop_enabled = enabled;
        let _ = self.shared.cmd_tx.send(EngineCommand::Wake);
    }

    pub fn toggle_desktop(&self) -> bool {
        let next = !self.desktop_enabled();
        self.set_desktop_enabled(next);
        next
    }

    pub fn manual_mic(&self) -> bool {
        self.shared.manual_mic.load(Ordering::Relaxed)
    }

    pub fn set_manual_mic(&self, open: bool) {
        self.shared.manual_mic.store(open, Ordering::Relaxed);
        // Closing manually must also clear the controller's latched ToggleMic binding so a
        // Mute-key toggle cannot hold the microphone open against the UI/tray switch.
        let command = if open {
            EngineCommand::Wake
        } else {
            EngineCommand::ClearMicToggle
        };
        let _ = self.shared.cmd_tx.send(command);
    }

    /// Toggle the manual microphone based on the microphone's current state.
    pub fn toggle_manual_mic(&self) -> bool {
        let open = self.shared.live.read().mic_open;
        let next = !open;
        self.set_manual_mic(next);
        next
    }

    pub fn test_haptic(&self, cue: HapticCue) -> Result<(), String> {
        self.shared
            .cmd_tx
            .send(EngineCommand::PlayHaptic(cue))
            .map_err(|_| "引擎已停止".to_string())
    }

    pub fn preview_trigger(&self, side: TriggerSide, effect: TriggerEffectConfig) -> Result<(), String> {
        self.shared
            .cmd_tx
            .send(EngineCommand::PreviewTrigger { side, effect })
            .map_err(|_| "引擎已停止".to_string())
    }

    /// Play a short farewell haptic pulse and power off the active Bluetooth DualSense controller.
    pub fn power_off_controller(&self) -> Result<(), String> {
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(1);
        self.shared
            .cmd_tx
            .send(EngineCommand::PowerOffController(reply_tx))
            .map_err(|_| "引擎已停止".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "关闭手柄电源超时".to_string())?
    }

    // MARK: - Audio driver & permissions

    /// Read-only driver self-check plus CoreAudio device facts (may block briefly).
    pub fn audio_driver_status(&self) -> AudioDriverStatus {
        let driver = self.shared.xpc_audio.check_driver_status();
        let current_default_input = audio_devices::default_input_device().map(|device| device.name);
        let dualsense_mic_available = audio_devices::find_dualsense_mic().is_some();
        AudioDriverStatus {
            helper_installed: driver.helper_installed,
            helper_connected: driver.helper_connected,
            hal_plugin_installed: driver.hal_plugin_installed,
            legacy_driver_detected: driver.legacy_driver_detected,
            legacy_details: driver.legacy_details,
            current_default_input,
            dualsense_mic_available,
        }
    }

    /// Install/reinstall the Bluetooth audio helper (prompts for administrator rights; blocking).
    pub fn install_audio_driver(&self) -> Result<String, String> {
        XpcAudio::install_driver_elevated()
    }

    /// Remove remnants of older DS Control audio drivers (prompts for administrator rights).
    pub fn clean_legacy_driver(&self) -> Result<String, String> {
        XpcAudio::clean_legacy_driver_elevated()
    }

    pub fn permissions() -> PermissionStatus {
        PermissionStatus {
            accessibility: crate::mac::permissions::check_accessibility(),
            input_monitoring: crate::mac::permissions::check_input_monitoring(),
        }
    }

    // MARK: - Shutdown

    /// Stop the engine thread, HID manager and helpers. Safe to call more than once.
    pub fn shutdown(&self) {
        let _ = self.shared.cmd_tx.send(EngineCommand::Shutdown);
        let handle = self.join.lock().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for ControllerEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// MARK: - LaunchAgent (launch at login)

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

fn launch_agent_path() -> Option<PathBuf> {
    Some(
        home_dir()?
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{}.plist", storage::APP_IDENTIFIER)),
    )
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Write or remove the lightweight LaunchAgent plist for the current executable.
fn apply_launch_at_login(enabled: bool) -> Result<(), String> {
    let path = launch_agent_path().ok_or_else(|| "无法确定 LaunchAgents 目录（HOME 未设置）".to_string())?;
    if !enabled {
        return match fs::remove_file(&path) {
            Ok(()) => {
                debug!(path = %path.display(), "launch-at-login disabled");
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("无法移除登录启动项 {}：{error}", path.display())),
        };
    }
    let executable = std::env::current_exe()
        .map_err(|error| format!("无法确定当前可执行文件路径：{error}"))?;
    let escaped = xml_escape(&executable.to_string_lossy());
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
\t<key>Label</key>\n\
\t<string>{label}</string>\n\
\t<key>ProgramArguments</key>\n\
\t<array>\n\
\t\t<string>{escaped}</string>\n\
\t</array>\n\
\t<key>RunAtLoad</key>\n\
\t<true/>\n\
\t<key>LimitLoadToSessionType</key>\n\
\t<string>Aqua</string>\n\
</dict>\n\
</plist>\n",
        label = storage::APP_IDENTIFIER,
    );
    if fs::read(&path).is_ok_and(|existing| existing == plist.as_bytes()) {
        return Ok(());
    }
    storage::atomic_write(&path, plist.as_bytes())
        .map_err(|error| format!("无法写入登录启动项 {}：{error}", path.display()))?;
    debug!(path = %path.display(), "launch-at-login enabled");
    Ok(())
}

// MARK: - Engine state & loop

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OutputSnapshot {
    lightbar: [u8; 3],
    player_leds: u8,
    mic_led: u8,
    left_trigger: [u8; 11],
    right_trigger: [u8; 11],
}

impl OutputSnapshot {
    fn of(output: &PadOutputState) -> Self {
        Self {
            lightbar: output.lightbar,
            player_leds: output.player_leds,
            mic_led: output.mic_led,
            left_trigger: output.left_trigger,
            right_trigger: output.right_trigger,
        }
    }
}

struct EngineState {
    prefs: Preferences,
    profiles: ProfilesConfig,
    active_profile: Profile,
    active_profile_name: String,
    front_bundle: Option<String>,
    front_name: Option<String>,

    connected: bool,
    transport: Option<Transport>,
    dual_link_bt: bool,
    bt_link_active: bool,
    calibration: ImuCalibration,
    last_input: Option<InputState>,

    mapper: InputMapper,
    injector: MacInputInjector,
    cursor_boost: CursorScaleController,
    mouse_monitor: Option<PhysicalMouseMonitor>,
    mouse_monitor_retry_at: Option<Instant>,
    last_mouse_monitor_error_at: Option<Instant>,
    scroll_ratchet: ScrollRatchet,
    overlay: OverlayGate,
    /// Content captured when the HUD was armed, and the profile bindings it came from.
    overlay_content: Vec<OverlayBinding>,
    overlay_source: Vec<Binding>,
    output: PadOutputState,
    composer: BluetoothComposer,
    mic_policy: MicPolicyEngine,
    pin: TemporaryInputPin,
    usb_coils: UsbCoilsClient,
    usb_monitor: UsbMicMonitor,

    binding_mic_hold: bool,
    binding_mic_toggle: bool,
    passthrough_active: bool,
    mic_open: bool,
    mic_reason: MicReason,
    last_desktop: bool,

    last_light_rgb: [u8; 3],
    last_written: Option<OutputSnapshot>,
    force_output: bool,
    last_output_error_at: Option<Instant>,
    last_bt_write_log: Option<Instant>,
    previews: [Option<Instant>; 2],

    bt_mic_packet_snapshot: u64,
    bt_mic_resend_at: Option<Instant>,
    bt_mic_resend_count: u8,
    speaker_active: bool,
    pin_retry_after: Option<Instant>,
    last_pin_error_at: Option<Instant>,
    usb_coils_retry_at: Option<Instant>,
    last_usb_coils_error_at: Option<Instant>,

    last_mapper_at: Option<Instant>,
    pending_power_off: Option<PendingPowerOff>,
    /// Counts from the last use of a Bluetooth controller; see `tick_idle_power_off`.
    idle: IdleWatch,
    /// Requests the 7.5 ms Bluetooth link and checks that it is in effect.
    fast_link: FastLinkGate,
    next_mic: Instant,
    next_light: Instant,
    next_front: Instant,
    next_slot: Instant,
}

/// Create a fresh HID event channel and start the HID thread.
///
/// The channel is returned only on success; on failure the dropped sender is harmless because
/// the engine keeps a `never()` receiver and retries later.
fn start_hid(shared: &EngineShared) -> Result<(HidManager, Receiver<HidEvent>), String> {
    let (hid_tx, hid_rx) = unbounded::<HidEvent>();
    let xpc = Arc::clone(&shared.xpc_audio);
    let packets = Arc::clone(&shared.mic_packets);
    let mic_cb: Arc<dyn Fn(&[u8]) + Send + Sync> = Arc::new(move |bytes: &[u8]| {
        // Runs on the HID thread: decode and push straight into the microphone ring and
        // voice meter with no channel/main-thread hop.
        let stats = xpc.handle_mic_report(bytes);
        if stats.received > 0 || stats.concealed > 0 || stats.reset {
            packets.fetch_add(1, Ordering::Relaxed);
        }
    });
    let manager = HidManager::start(hid_tx, mic_cb)?;
    Ok((manager, hid_rx))
}

fn engine_main(shared: Arc<EngineShared>, cmd_rx: Receiver<EngineCommand>) {
    // A missing Input Monitoring grant (or another instance holding the controller) must never
    // kill the engine thread: keep `hid` optional, use a receiver that never disconnects, and
    // retry every 2 seconds once permission is granted.
    let mut hid: Option<HidManager> = None;
    let mut hid_rx: Receiver<HidEvent> = crossbeam_channel::never();
    let mut hid_retry_at = Instant::now();
    let mut last_hid_error_log: Option<Instant> = None;
    match start_hid(&shared) {
        Ok((manager, receiver)) => {
            info!("DualSense HID manager started");
            hid = Some(manager);
            hid_rx = receiver;
        }
        Err(error) => {
            warn!(%error, "DualSense HID manager could not start; engine stays running and will retry every 2 s");
            last_hid_error_log = Some(Instant::now());
            hid_retry_at = Instant::now() + HID_RETRY_DELAY;
        }
    }

    let (initial_prefs, initial_profiles) = {
        let config = shared.config.read();
        (config.preferences.clone(), config.profiles.clone())
    };

    let mut usb_monitor = UsbMicMonitor::new();
    {
        let loudness = Arc::clone(&shared.voice_loudness);
        usb_monitor.set_voice_pcm_callback_arc(Arc::new(move |pcm: &[f32]| {
            loudness.lock().push_f32(pcm);
        }));
    }

    let now = Instant::now();
    let initial_front = front_app::frontmost_app();
    let front_bundle = initial_front.as_ref().map(|(bundle, _)| bundle.clone());
    let front_name = initial_front.as_ref().map(|(_, name)| name.clone());
    let (active_profile, passthrough_active, active_profile_name) =
        resolve_active(&initial_profiles, front_bundle.as_deref());
    let desktop = shared.desktop_enabled.load(Ordering::Relaxed);
    let mut mapper = InputMapper::new();
    let _ = mapper.set_desktop_enabled(desktop);
    let mut st = EngineState {
        prefs: initial_prefs,
        profiles: initial_profiles,
        active_profile,
        active_profile_name,
        front_bundle,
        front_name,
        connected: false,
        transport: None,
        dual_link_bt: false,
        bt_link_active: false,
        calibration: ImuCalibration::identity(),
        last_input: None,
        mapper,
        injector: MacInputInjector::new(),
        cursor_boost: CursorScaleController::new(),
        mouse_monitor: None,
        mouse_monitor_retry_at: None,
        last_mouse_monitor_error_at: None,
        scroll_ratchet: ScrollRatchet::default(),
        overlay: OverlayGate::new(),
        overlay_content: Vec::new(),
        overlay_source: Vec::new(),
        output: PadOutputState::new(),
        composer: BluetoothComposer::new(),
        mic_policy: MicPolicyEngine::new(),
        pin: TemporaryInputPin::new(),
        usb_coils: UsbCoilsClient::new(),
        usb_monitor,
        binding_mic_hold: false,
        binding_mic_toggle: false,
        passthrough_active,
        mic_open: false,
        mic_reason: MicReason::None,
        last_desktop: desktop,
        last_light_rgb: [0, 0, 0],
        last_written: None,
        force_output: false,
        last_output_error_at: None,
        last_bt_write_log: None,
        previews: [None, None],
        bt_mic_packet_snapshot: 0,
        bt_mic_resend_at: None,
        bt_mic_resend_count: 0,
        speaker_active: false,
        pin_retry_after: None,
        last_pin_error_at: None,
        usb_coils_retry_at: None,
        last_usb_coils_error_at: None,
        last_mapper_at: None,
        pending_power_off: None,
        idle: IdleWatch::new(now),
        fast_link: FastLinkGate::new(),
        next_mic: now,
        next_light: now,
        next_front: now + FRONT_POLL,
        next_slot: now,
    };

    if let Some(manager) = hid.as_ref() {
        manager.set_passthrough(st.passthrough_active);
    }
    if st.prefs.cursor_boost_enabled {
        ensure_mouse_monitor(&mut st, &shared, now);
    }

    // CoreAudio active-client polling runs here, off the real-time loop, and stops with the engine.
    let poller_handle = {
        let poller = Arc::clone(&shared.clients);
        match thread::Builder::new()
            .name("ds-control-audio-clients".to_string())
            .spawn(move || poller.run())
        {
            Ok(handle) => Some(handle),
            Err(error) => {
                error!(%error, "could not spawn the audio-client poller thread");
                None
            }
        }
    };

    let mut shutdown = false;
    let mut last_status_emit: Option<Instant> = None;

    while !shutdown {
        let now = Instant::now();
        if hid.is_none() && now >= hid_retry_at {
            hid_retry_at = now + HID_RETRY_DELAY;
            // Retry only once Input Monitoring is granted; a controller still held by an old
            // instance will fail fast and be retried again on the next 2 s tick.
            if permissions::check_input_monitoring() {
                match start_hid(&shared) {
                    Ok((manager, receiver)) => {
                        info!("DualSense HID manager restarted");
                        manager.set_passthrough(st.passthrough_active);
                        hid = Some(manager);
                        hid_rx = receiver;
                        last_hid_error_log = None;
                    }
                    Err(error) => {
                        if last_hid_error_log
                            .map_or(true, |last| now.duration_since(last) >= Duration::from_secs(10))
                        {
                            warn!(%error, "DualSense HID manager restart failed; will retry");
                            last_hid_error_log = Some(now);
                        } else {
                            debug!(%error, "DualSense HID manager restart failed");
                        }
                    }
                }
            }
        }
        sync_desktop(&mut st, &shared, now);
        if st.prefs.cursor_boost_enabled && st.mouse_monitor.is_none() {
            ensure_mouse_monitor(&mut st, &shared, now);
        }
        maybe_reconnect_usb_coils(&mut st, now);
        if now >= st.next_front {
            poll_front(&mut st, &shared, hid.as_ref(), now);
            st.next_front = now + FRONT_POLL;
        }
        tick_overlay(&mut st, &shared, now);
        if now >= st.next_mic {
            tick_mic(&mut st, &shared, hid.as_ref(), now);
            st.next_mic = now + MIC_TICK;
        }
        maybe_bt(&mut st, &shared, hid.as_ref(), now);
        tick_fast_link(&mut st, &shared, hid.as_ref(), now);
        tick_idle_power_off(&mut st, &shared, hid.as_ref(), now);
        tick_pending_power_off(&mut st, &shared, hid.as_ref(), now);
        let light_due = now >= st.next_light;
        if light_due || st.force_output {
            tick_light_output(&mut st, &shared, hid.as_ref(), now);
            if light_due || last_status_emit.map_or(true, |last| now.duration_since(last) >= LIGHT_INTERVAL) {
                emit_status(&mut st, &shared);
                last_status_emit = Some(now);
            }
            if light_due {
                st.next_light = now + LIGHT_INTERVAL;
            }
        }

        let deadline = next_deadline(&st, &shared);
        let timeout = deadline.saturating_duration_since(Instant::now());
        crossbeam_channel::select! {
            recv(hid_rx) -> message => {
                match message {
                    Ok(event) => handle_hid_event(&mut st, &shared, hid.as_ref(), event, Instant::now()),
                    Err(_) => {
                        // A live HID thread ended unexpectedly: never exit the engine; drop the
                        // manager, reset controller state and schedule an automatic restart.
                        if hid.is_some() || st.connected {
                            warn!("DualSense HID manager stopped unexpectedly; scheduling restart");
                            hid = None;
                            hid_rx = crossbeam_channel::never();
                            if st.connected {
                                handle_disconnected(&mut st, &shared, None, Instant::now());
                            }
                            hid_retry_at = Instant::now();
                        }
                    }
                }
            }
            recv(cmd_rx) -> message => {
                match message {
                    Ok(command) => {
                        if handle_command(&mut st, &shared, hid.as_ref(), command, Instant::now()) {
                            shutdown = true;
                        }
                    }
                    Err(_) => break,
                }
            }
            recv(crossbeam_channel::after(timeout)) -> _ => {}
        }
    }

    cleanup(&mut st, &shared, hid.as_ref());
    shared.clients.set_link(false, false);
    shared.clients.stop();
    if let Some(handle) = poller_handle {
        let _ = handle.join();
    }
    drop(hid);
    debug!("engine thread stopped");
}

fn next_deadline(st: &EngineState, shared: &EngineShared) -> Instant {
    let mut deadline = st.next_light.min(st.next_front).min(st.next_mic);
    let bt_running = st.connected
        && st.bt_link_active
        && (st.composer.coiling()
            || st.speaker_active
            || (st.prefs.bt_speaker_enabled && shared.speaker_lease.load(Ordering::Relaxed)));
    if bt_running {
        deadline = deadline.min(st.next_slot);
    }
    if let Some(at) = st.overlay.deadline() {
        deadline = deadline.min(at);
    }
    if let Some(pending) = st.pending_power_off.as_ref() {
        deadline = deadline.min(pending.fire_at);
    }
    if let Some(at) = st.fast_link.deadline() {
        deadline = deadline.min(at);
    }
    deadline
}

fn handle_command(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    command: EngineCommand,
    now: Instant,
) -> bool {
    match command {
        EngineCommand::Wake => {
            st.next_mic = now;
            st.next_light = now;
            false
        }
        EngineCommand::PlayHaptic(cue) => {
            play_haptic(st, shared, cue);
            false
        }
        EngineCommand::PreviewTrigger { side, effect } => {
            if st.connected && !st.passthrough_active {
                st.output.set_trigger(side, &effect);
                st.previews[trigger_side_index(side)] = Some(now + PREVIEW_DURATION);
                st.force_output = true;
                st.next_light = now;
            }
            false
        }
        EngineCommand::PreferencesUpdated(prefs) => {
            // Turning the timer on, or shortening it, must not power off a controller that
            // has already been idle that long: count from the change.
            if (prefs.idle_power_off_enabled, prefs.idle_power_off_minutes)
                != (st.prefs.idle_power_off_enabled, st.prefs.idle_power_off_minutes)
            {
                st.idle.touch(now);
            }
            st.prefs = prefs;
            sync_cursor_boost_preferences(st, shared, now);
            st.next_mic = now;
            st.next_light = now;
            false
        }
        EngineCommand::PhysicalMouseActivity => {
            restore_cursor_boost(st);
            false
        }
        EngineCommand::ProfilesUpdated(profiles) => {
            st.profiles = profiles;
            recompute_active_profile(st, shared, hid, now, false);
            st.next_mic = now;
            st.next_light = now;
            false
        }
        EngineCommand::ClearMicToggle => {
            st.mapper.clear_mic_toggle();
            st.binding_mic_toggle = false;
            st.next_mic = now;
            st.next_light = now;
            false
        }
        EngineCommand::PowerOffController(reply) => {
            begin_power_off(st, shared, hid, now, reply);
            false
        }
        EngineCommand::Shutdown => true,
    }
}

fn handle_hid_event(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    event: HidEvent,
    now: Instant,
) {
    match event {
        HidEvent::Connected {
            transport,
            dual_link_bt,
            calibration,
        } => handle_connected(st, shared, hid, transport, dual_link_bt, calibration, now),
        HidEvent::Disconnected => handle_disconnected(st, shared, hid, now),
        HidEvent::InputReport {
            transport,
            report_id,
            bytes,
        } => handle_input_report(st, shared, hid, transport, report_id, &bytes, now),
    }
}

// MARK: - Connection lifecycle

fn handle_connected(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    transport: Transport,
    dual_link_bt: bool,
    calibration: ImuCalibration,
    now: Instant,
) {
    // A repeated Connected with the same links is just an IMU calibration refresh.
    let same_link = st.connected
        && st.transport == Some(transport)
        && st.dual_link_bt == dual_link_bt;
    st.calibration = calibration;
    if same_link {
        return;
    }

    // Transport or dual-link changed without a preceding Disconnected (for example the
    // Bluetooth twin appearing while USB is active): close whatever the previous link held.
    if st.connected {
        if st.composer.microphone {
            if let Some(manager) = hid {
                let packet = build_bt_mic_control(false, st.composer.take_counter());
                let _ = manager.write_bt_raw(0x32, &packet);
            }
        }
        st.usb_monitor.stop();
        if st.pin.is_pinned() {
            if let Err(error) = st.pin.restore() {
                warn!(%error, "could not restore the default input device while switching links");
            }
        }
        shared.xpc_audio.mic_end();
        shared.xpc_audio.capture("idle");
    }

    st.connected = true;
    st.transport = Some(transport);
    st.dual_link_bt = dual_link_bt;
    st.bt_link_active = transport == Transport::Bluetooth || dual_link_bt;
    shared.clients.set_link(true, st.bt_link_active);
    st.last_input = None;
    st.last_mapper_at = None;

    // Let go of anything a previous connection may still hold.
    let events = st.mapper.release_all();
    execute_mapper_events(st, shared, events, now);
    st.injector.release_all();
    restore_cursor_boost(st);
    st.scroll_ratchet.reset();
    st.binding_mic_hold = false;
    st.binding_mic_toggle = false;

    st.mic_policy.reset();
    st.mic_open = false;
    st.mic_reason = MicReason::None;
    shared.voice_loudness.lock().reset();
    st.bt_mic_packet_snapshot = 0;
    st.bt_mic_resend_at = None;
    st.bt_mic_resend_count = 0;
    st.composer.reset();
    st.speaker_active = false;
    st.pin_retry_after = None;
    st.last_pin_error_at = None;
    st.usb_coils_retry_at = None;
    st.last_usb_coils_error_at = None;
    st.previews = [None, None];
    st.last_written = None;
    st.last_output_error_at = None;
    st.last_bt_write_log = None;
    st.output.reset_for_passthrough();

    if transport == Transport::Usb {
        if let Some(manager) = hid {
            let unlock = build_usb_unlock_report();
            if let Err(error) = manager.write_output(&unlock) {
                debug!(%error, "could not send USB voice-coil unlock report");
            }
        }
        if let Err(error) = st.usb_coils.ensure_started() {
            warn!(%error, "USB voice-coil helper is unavailable; will retry automatically");
            st.last_usb_coils_error_at = Some(now);
        }
        st.usb_coils_retry_at = Some(now + USB_COILS_RETRY_DELAY);
    }

    if st.bt_link_active {
        // `tick_fast_link` asks for the 7.5 ms link once the connection has settled.
        shared.xpc_audio.set_presence(true);
    } else {
        shared.xpc_audio.set_presence(false);
        release_fast_link(st, shared);
        shared.hal_lease_active.store(false, Ordering::Relaxed);
        shared.speaker_lease.store(false, Ordering::Relaxed);
    }

    let (profile, passthrough, name) = resolve_active(&st.profiles, st.front_bundle.as_deref());
    st.active_profile = profile;
    st.passthrough_active = passthrough;
    st.active_profile_name = name;
    if let Some(manager) = hid {
        manager.set_passthrough(passthrough);
    }

    let desktop = shared.desktop_enabled.load(Ordering::Relaxed);
    let events = st.mapper.set_desktop_enabled(desktop);
    st.last_desktop = desktop;
    execute_mapper_events(st, shared, events, now);

    if passthrough {
        let report = st.output.passthrough_release_report();
        if let Some(manager) = hid {
            match manager.write_output(&report) {
                Ok(()) => st.last_written = Some(OutputSnapshot::of(&st.output)),
                Err(error) => debug!(%error, "could not send passthrough release report"),
            }
        }
    } else {
        apply_profile_triggers(st);
        let frame = compute_light_for(st, shared, now);
        st.last_light_rgb = frame.rgb;
        apply_light_frame(&mut st.output, frame);
        st.force_output = true;
        flush_output_if_needed(st, hid, now);
    }

    st.next_mic = now;
    st.next_light = now;
    st.next_front = now;
    st.next_slot = now;
    emit_status(st, shared);
}

fn handle_disconnected(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    // Best-effort close of the Bluetooth microphone while the link may still exist.
    if st.bt_link_active && st.composer.microphone {
        if let Some(manager) = hid {
            let packet = build_bt_mic_control(false, st.composer.take_counter());
            if let Err(error) = manager.write_bt_raw(0x32, &packet) {
                debug!(%error, "could not send Bluetooth microphone close on disconnect");
            }
        }
    }

    let events = st.mapper.release_all();
    execute_mapper_events(st, shared, events, now);
    st.injector.release_all();
    restore_cursor_boost(st);
    st.binding_mic_hold = false;
    st.binding_mic_toggle = false;

    shared.xpc_audio.mic_end();
    shared.xpc_audio.capture("idle");
    shared.xpc_audio.set_presence(false);
    release_fast_link(st, shared);
    st.usb_monitor.stop();
    shared.voice_loudness.lock().reset();
    if st.pin.is_pinned() {
        if let Err(error) = st.pin.restore() {
            warn!(%error, "could not restore the default input device on disconnect");
        }
    }
    st.mic_policy.reset();
    st.mic_open = false;
    st.mic_reason = MicReason::None;
    st.bt_mic_resend_at = None;
    st.bt_mic_resend_count = 0;
    st.pin_retry_after = None;
    st.last_pin_error_at = None;
    st.usb_coils_retry_at = None;
    st.last_usb_coils_error_at = None;
    shared.hal_lease_active.store(false, Ordering::Relaxed);
    shared.speaker_lease.store(false, Ordering::Relaxed);
    shared.manual_mic.store(false, Ordering::Relaxed);

    st.composer.reset();
    st.usb_coils.stop();
    st.previews = [None, None];
    st.force_output = false;
    st.last_written = None;
    st.output.reset_for_passthrough();
    st.last_input = None;
    st.last_mapper_at = None;
    st.connected = false;
    st.transport = None;
    st.dual_link_bt = false;
    st.bt_link_active = false;
    shared.clients.set_link(false, false);
    if let Some(pending) = st.pending_power_off.take() {
        let _ = pending.reply.send(Ok(()));
    }

    st.next_mic = now;
    st.next_light = now;
    st.next_front = now;
    st.next_slot = now;
    emit_status(st, shared);
}

// MARK: - Input mapping

fn handle_input_report(
    st: &mut EngineState,
    shared: &EngineShared,
    _hid: Option<&HidManager>,
    transport: Transport,
    report_id: u32,
    bytes: &[u8],
    now: Instant,
) {
    let state = match transport {
        Transport::Usb => parse_usb_input(report_id, bytes, &st.calibration),
        Transport::Bluetooth => parse_bt_input(report_id, bytes, &st.calibration),
    };
    let Some(state) = state else {
        return;
    };
    sync_desktop(st, shared, now);
    // Before the passthrough return: playing a game is use too.
    if is_user_activity(&state) {
        st.idle.touch(now);
    }
    st.last_input = Some(state.clone());
    if st.passthrough_active || st.pending_power_off.is_some() {
        return;
    }

    let dt = match st.last_mapper_at {
        Some(last) => now.duration_since(last).as_secs_f64().clamp(0.0, 0.25) as f32,
        None => 0.0,
    };
    st.last_mapper_at = Some(now);

    let output = st.mapper.process(&state, &st.active_profile, dt);
    // A push just past the deadzone moves the pointer without reaching the raw thresholds.
    if !output.events.is_empty() {
        st.idle.touch(now);
    }
    let previous_hold = st.binding_mic_hold;
    let previous_toggle = st.binding_mic_toggle;
    st.binding_mic_hold = output.binding_mic_hold;
    st.binding_mic_toggle = output.binding_mic_toggle;
    if output.desktop_enabled != st.last_desktop {
        shared
            .desktop_enabled
            .store(output.desktop_enabled, Ordering::Relaxed);
        st.last_desktop = output.desktop_enabled;
        if !output.desktop_enabled {
            restore_cursor_boost(st);
        }
        st.next_light = now;
    }
    execute_mapper_events(st, shared, output.events, now);
    if previous_hold != st.binding_mic_hold || previous_toggle != st.binding_mic_toggle {
        st.next_mic = now;
        st.next_light = now;
    }
}

fn execute_mapper_events(
    st: &mut EngineState,
    shared: &EngineShared,
    events: Vec<MapperEvent>,
    now: Instant,
) {
    for event in events {
        match event {
            MapperEvent::KeyDown { key, modifiers } => {
                let modifier_refs: Vec<&str> = modifiers.iter().map(String::as_str).collect();
                if let Err(error) = st.injector.key_down(&key, &modifier_refs) {
                    debug!(%error, %key, "key_down ignored");
                }
            }
            MapperEvent::KeyUp { key, .. } => {
                if let Err(error) = st.injector.key_up(&key) {
                    debug!(%error, %key, "key_up ignored");
                }
            }
            MapperEvent::MouseMove { dx, dy } => {
                if let Err(error) = st.injector.mouse_move(f64::from(dx), f64::from(dy)) {
                    debug!(%error, "mouse_move ignored");
                } else if dx != 0 || dy != 0 {
                    activate_cursor_boost(st, shared, now);
                }
            }
            MapperEvent::MouseDown { button } => {
                if let Err(error) = st.injector.mouse_down(mouse_button_name(button)) {
                    debug!(%error, "mouse_down ignored");
                }
            }
            MapperEvent::MouseUp { button } => {
                if let Err(error) = st.injector.mouse_up(mouse_button_name(button)) {
                    debug!(%error, "mouse_up ignored");
                }
            }
            MapperEvent::Scroll { dx, dy } => {
                let px_dx = f64::from(dx) * SCROLL_PIXELS_PER_UNIT;
                let px_dy = f64::from(dy) * SCROLL_PIXELS_PER_UNIT;
                if let Err(error) = st.injector.scroll(px_dx, px_dy) {
                    debug!(%error, "scroll ignored");
                }
                let distance = px_dx.hypot(px_dy);
                if st.scroll_ratchet.moved(distance, now) {
                    play_haptic(st, shared, HapticCue::ScrollTick);
                }
            }
            MapperEvent::MediaKey { key } => {
                if let Err(error) = st.injector.media_key(media_key_name(key)) {
                    debug!(%error, "media key ignored");
                }
            }
            MapperEvent::ToggleDesktop => {
                let enabled = st.mapper.desktop_enabled();
                shared.desktop_enabled.store(enabled, Ordering::Relaxed);
                st.last_desktop = enabled;
                if !enabled {
                    st.binding_mic_hold = false;
                    st.binding_mic_toggle = false;
                    st.scroll_ratchet.reset();
                    restore_cursor_boost(st);
                }
                st.next_mic = now;
                st.next_light = now;
            }
            MapperEvent::ToggleMic => {
                // The mapper's latched `binding_mic_toggle` is the sole source for controller
                // toggles; the manual override (UI/tray) is completely independent.
                st.next_mic = now;
                st.next_light = now;
            }
            MapperEvent::Haptic(cue) => play_haptic(st, shared, cue),
        }
    }
}

fn mouse_button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
        MouseButton::Back => "back",
        MouseButton::Forward => "forward",
    }
}

fn media_key_name(key: MediaKey) -> &'static str {
    match key {
        MediaKey::PlayPause => "play_pause",
        MediaKey::Next => "next",
        MediaKey::Prev => "prev",
        MediaKey::VolumeUp => "volume_up",
        MediaKey::VolumeDown => "volume_down",
        MediaKey::Mute => "mute",
    }
}

fn sync_desktop(st: &mut EngineState, shared: &EngineShared, now: Instant) {
    let external = shared.desktop_enabled.load(Ordering::Relaxed);
    if external == st.last_desktop {
        return;
    }
    let events = st.mapper.set_desktop_enabled(external);
    st.last_desktop = external;
    execute_mapper_events(st, shared, events, now);
    if !external {
        st.binding_mic_hold = false;
        st.binding_mic_toggle = false;
        restore_cursor_boost(st);
    }
    st.next_mic = now;
    st.next_light = now;
}

// MARK: - Controller cursor magnification

fn ensure_mouse_monitor(st: &mut EngineState, shared: &EngineShared, now: Instant) {
    if st.mouse_monitor.is_some() || !st.prefs.cursor_boost_enabled {
        return;
    }
    if st.mouse_monitor_retry_at.is_some_and(|retry| now < retry) {
        return;
    }
    st.mouse_monitor_retry_at = Some(now + HID_RETRY_DELAY);
    let tx = shared.cmd_tx.clone();
    let callback: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = tx.send(EngineCommand::PhysicalMouseActivity);
    });
    match PhysicalMouseMonitor::start(callback) {
        Ok(monitor) => {
            if st.cursor_boost.is_boosted() {
                monitor.arm();
            }
            st.mouse_monitor = Some(monitor);
            st.mouse_monitor_retry_at = None;
            st.last_mouse_monitor_error_at = None;
            info!("physical mouse activity monitor started");
        }
        Err(error) => {
            if st.last_mouse_monitor_error_at.map_or(true, |last| {
                now.duration_since(last) >= USB_COILS_ERROR_LOG_INTERVAL
            }) {
                debug!(%error, "physical mouse monitor unavailable; will retry");
                st.last_mouse_monitor_error_at = Some(now);
            }
        }
    }
}

fn activate_cursor_boost(st: &mut EngineState, shared: &EngineShared, now: Instant) {
    if !st.prefs.cursor_boost_enabled || st.passthrough_active || !st.last_desktop {
        return;
    }
    if st.cursor_boost.is_boosted() {
        return;
    }
    // Never enlarge the cursor unless the physical-mouse monitor is ready to
    // detect when the user returns to a real mouse or trackpad.
    if st.mouse_monitor.is_none() {
        ensure_mouse_monitor(st, shared, now);
    }
    let Some(monitor) = st.mouse_monitor.as_ref() else {
        return;
    };
    match st.cursor_boost.activate(st.prefs.cursor_boost_scale) {
        Ok(true) => monitor.arm(),
        Ok(false) => {}
        Err(error) => warn!(%error, "could not enlarge cursor"),
    }
}

fn restore_cursor_boost(st: &mut EngineState) {
    if let Some(monitor) = st.mouse_monitor.as_ref() {
        monitor.disarm();
    }
    if let Err(error) = st.cursor_boost.restore() {
        warn!(%error, "could not restore cursor scale");
    }
}

fn sync_cursor_boost_preferences(st: &mut EngineState, shared: &EngineShared, now: Instant) {
    if !st.prefs.cursor_boost_enabled {
        restore_cursor_boost(st);
        if let Some(mut monitor) = st.mouse_monitor.take() {
            monitor.stop();
        }
        st.mouse_monitor_retry_at = None;
        st.last_mouse_monitor_error_at = None;
        return;
    }
    ensure_mouse_monitor(st, shared, now);
    if let Err(error) = st
        .cursor_boost
        .update_preferences(true, st.prefs.cursor_boost_scale)
    {
        warn!(%error, "could not update cursor boost scale");
    }
    if !st.cursor_boost.is_boosted() {
        if let Some(monitor) = st.mouse_monitor.as_ref() {
            monitor.disarm();
        }
    }
}

// MARK: - Front application & profile switching

fn resolve_active(profiles: &ProfilesConfig, front_bundle: Option<&str>) -> (Profile, bool, String) {
    let (profile, passthrough) = profiles.resolve(front_bundle);
    let name = front_bundle
        .and_then(|bundle_id| profiles.app(bundle_id))
        .map(|app| {
            if app.name.trim().is_empty() {
                app.bundle_id.clone()
            } else {
                app.name.clone()
            }
        })
        .unwrap_or_else(|| "Global".to_string());
    (profile.clone(), passthrough, name)
}

fn poll_front(st: &mut EngineState, shared: &EngineShared, hid: Option<&HidManager>, now: Instant) {
    let Some((bundle, name)) = front_app::frontmost_app() else {
        return;
    };
    let bundle_changed = st.front_bundle.as_deref() != Some(bundle.as_str());
    let name_changed = st.front_name.as_deref() != Some(name.as_str());
    if !bundle_changed && !name_changed {
        return;
    }
    st.front_bundle = Some(bundle);
    st.front_name = Some(name);
    recompute_active_profile(st, shared, hid, now, bundle_changed);
}

fn recompute_active_profile(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
    from_app_switch: bool,
) {
    let (profile, passthrough, name) = resolve_active(&st.profiles, st.front_bundle.as_deref());
    let profile_changed = profile != st.active_profile;
    let passthrough_changed = passthrough != st.passthrough_active;
    let bindings_changed = profile.bindings != st.active_profile.bindings;
    st.active_profile = profile;
    st.active_profile_name = name;

    if !profile_changed && !passthrough_changed {
        return;
    }

    if passthrough_changed {
        st.passthrough_active = passthrough;
        if passthrough {
            enter_passthrough(st, shared, hid, now);
        } else {
            exit_passthrough(st, shared, hid, now, true);
        }
        return;
    }

    // Same passthrough state; a game in passthrough is never touched.
    if passthrough {
        st.next_light = now;
        return;
    }

    if from_app_switch || bindings_changed {
        let events = st.mapper.release_all();
        execute_mapper_events(st, shared, events, now);
        st.injector.release_all();
        st.binding_mic_hold = false;
        st.binding_mic_toggle = false;
    }
    st.previews = [None, None];
    apply_profile_triggers(st);
    st.force_output = true;
    st.next_light = now;
    st.next_mic = now;
    if from_app_switch {
        play_haptic(st, shared, HapticCue::ProfileSwitch);
    }
}

fn enter_passthrough(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    let events = st.mapper.release_all();
    execute_mapper_events(st, shared, events, now);
    st.injector.release_all();
    restore_cursor_boost(st);
    st.binding_mic_hold = false;
    st.binding_mic_toggle = false;
    st.previews = [None, None];
    st.last_mapper_at = None;
    if let Some(manager) = hid {
        manager.set_passthrough(true);
    }
    st.output.reset_for_passthrough();
    st.last_written = None;
    st.force_output = false;
    if st.connected {
        let report = st.output.passthrough_release_report();
        if let Some(manager) = hid {
            match manager.write_output(&report) {
                Ok(()) => st.last_written = Some(OutputSnapshot::of(&st.output)),
                Err(error) => {
                    warn!(%error, "could not send game-passthrough release report");
                }
            }
        }
    }
    st.next_mic = now;
    st.next_light = now;
}

fn exit_passthrough(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
    play_cue: bool,
) {
    if let Some(manager) = hid {
        manager.set_passthrough(false);
    }
    let events = st.mapper.release_all();
    execute_mapper_events(st, shared, events, now);
    st.injector.release_all();
    st.binding_mic_hold = false;
    st.binding_mic_toggle = false;
    st.previews = [None, None];
    st.last_mapper_at = None;
    apply_profile_triggers(st);
    st.last_written = None;
    st.force_output = true;
    st.next_mic = now;
    st.next_light = now;
    if play_cue {
        play_haptic(st, shared, HapticCue::ProfileSwitch);
    }
}

fn apply_profile_triggers(st: &mut EngineState) {
    st.output
        .set_trigger(TriggerSide::Left, &st.active_profile.left_trigger);
    st.output
        .set_trigger(TriggerSide::Right, &st.active_profile.right_trigger);
}

fn trigger_side_index(side: TriggerSide) -> usize {
    match side {
        TriggerSide::Left => 0,
        TriggerSide::Right => 1,
    }
}

// MARK: - Haptics

fn play_haptic(st: &mut EngineState, shared: &EngineShared, cue: HapticCue) {
    let _ = shared;
    if !st.prefs.haptic_enabled {
        return;
    }
    let (left, right) = synthesize_cue(cue, st.prefs.haptic_gain, 48_000);
    if left.is_empty() || right.is_empty() {
        return;
    }
    if st.bt_link_active {
        let pcm = coil_pcm_from_48k(&left, &right);
        if !pcm.is_empty() {
            st.composer.play_coil(&pcm);
            st.next_slot = Instant::now();
        }
    } else if st.connected && st.transport == Some(Transport::Usb) {
        maybe_reconnect_usb_coils(st, Instant::now());
        st.usb_coils.play_stereo(&left, &right);
    }
}

/// Keep the USB voice-coil helper healthy on pure USB: check at most every 2 seconds, and
/// only call `ensure_started()` when its AUHAL output is not running (late CoreAudio
/// enumeration or a `coreaudiod` restart). Failures back off for another 2 seconds.
fn maybe_reconnect_usb_coils(st: &mut EngineState, now: Instant) {
    if !st.connected
        || st.transport != Some(Transport::Usb)
        || st.bt_link_active
        || !st.prefs.haptic_enabled
    {
        st.usb_coils_retry_at = None;
        return;
    }
    if let Some(due) = st.usb_coils_retry_at {
        if now < due {
            return;
        }
    }
    st.usb_coils_retry_at = Some(now + USB_COILS_RETRY_DELAY);
    if st.usb_coils.is_running() {
        st.last_usb_coils_error_at = None;
        return;
    }
    match st.usb_coils.ensure_started() {
        Ok(()) => {
            st.last_usb_coils_error_at = None;
            debug!("USB voice-coil helper reconnected");
        }
        Err(error) => {
            if st
                .last_usb_coils_error_at
                .map_or(true, |last| now.duration_since(last) >= USB_COILS_ERROR_LOG_INTERVAL)
            {
                warn!(%error, "USB voice-coil helper reconnect failed; will retry");
                st.last_usb_coils_error_at = Some(now);
            } else {
                debug!(%error, "USB voice-coil helper reconnect failed");
            }
        }
    }
}

// MARK: - Bluetooth audio slot loop & speaker

fn maybe_bt(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    if !st.connected || !st.bt_link_active {
        st.speaker_active = false;
        return;
    }
    let want_speaker = st.prefs.bt_speaker_enabled && shared.speaker_lease.load(Ordering::Relaxed);
    if want_speaker != st.speaker_active {
        st.speaker_active = want_speaker;
        if want_speaker {
            // Initialise Bluetooth audio volume / pre-gain / routing before the first 0xD3
            // speaker Opus frame is pushed. PadOutputState.speaker_route stays untouched (None).
            if let Some(manager) = hid {
                let audio_config = build_bt_audio_config();
                if let Err(error) = manager.write_bt_raw(0x31, &audio_config) {
                    if st
                        .last_bt_write_log
                        .map_or(true, |last| now.duration_since(last) >= Duration::from_secs(2))
                    {
                        debug!(%error, "could not send Bluetooth speaker audio config");
                        st.last_bt_write_log = Some(now);
                    }
                }
            }
            shared.xpc_audio.speaker_begin();
            st.next_slot = now;
        } else {
            shared.xpc_audio.speaker_skip();
        }
    }
    if now < st.next_slot {
        return;
    }
    let coiling = st.composer.coiling();
    if !coiling && !want_speaker {
        return;
    }

    // Coils always win. Only pull a speaker report on a speaker turn so its ring/priming
    // state is not consumed by ticks that will carry coil audio.
    let speaker_frames = if want_speaker && st.composer.speaker_turn() {
        shared.xpc_audio.next_speaker_report()
    } else {
        None
    };
    let speaker_slice: Option<&[u8]> = speaker_frames.as_ref().map(|frames| frames.as_slice());
    if let Some(packet) = st.composer.next(speaker_slice) {
        if let Some(manager) = hid {
            if let Err(error) = manager.write_bt_raw(0x31, &packet) {
                if st
                    .last_bt_write_log
                    .map_or(true, |last| now.duration_since(last) >= Duration::from_secs(2))
                {
                    debug!(%error, "Bluetooth audio packet write failed");
                    st.last_bt_write_log = Some(now);
                }
            }
        }
    }
    let mut next = st.next_slot + BT_SLOT;
    if next <= now {
        next = now + BT_SLOT;
    }
    st.next_slot = next;
}

// MARK: - Microphone policy

fn tick_mic(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    // While a power-off is under way the microphone it just closed must stay closed.
    if !st.connected || st.pending_power_off.is_some() {
        return;
    }
    let manual_open = shared.manual_mic.load(Ordering::Relaxed);
    let hal_lease = shared.hal_lease_active.load(Ordering::Relaxed);
    // Read the background poller's cache only; never call CoreAudio from this loop.
    let active_input_clients = if st.bt_link_active {
        if hal_lease {
            shared.clients.bt_clients()
        } else {
            Vec::new()
        }
    } else {
        shared.clients.usb_clients()
    };
    let input = MicPolicyInput {
        now_ms: now.duration_since(shared.started).as_millis() as u64,
        binding_hold_active: st.binding_mic_hold,
        binding_toggle_active: st.binding_mic_toggle,
        manual_open,
        hal_lease_active: hal_lease,
        active_input_clients,
    };
    let decision = st.mic_policy.evaluate(&st.prefs.mic_policy, &input);
    let want_open = decision.open_bt_mic;
    st.mic_reason = decision.active_reason;

    // Lightweight re-send when the microphone is open over Bluetooth but no decoded packet
    // arrives (helper connected late, first control packet lost, ...).
    if st.mic_open && st.bt_link_active {
        let packets = shared.mic_packets.load(Ordering::Relaxed);
        if packets != st.bt_mic_packet_snapshot {
            st.bt_mic_packet_snapshot = packets;
            st.bt_mic_resend_at = None;
        } else if st.bt_mic_resend_count < MIC_RESEND_LIMIT {
            if let Some(due) = st.bt_mic_resend_at {
                if now >= due {
                    st.bt_mic_resend_count = st.bt_mic_resend_count.saturating_add(1);
                    st.bt_mic_resend_at = Some(now + MIC_RESEND_DELAY);
                    debug!(attempt = st.bt_mic_resend_count, "re-sending Bluetooth microphone enable");
                    send_bt_mic_enable(st, shared, hid);
                    shared.xpc_audio.capture("capturing");
                }
            }
        }
    }

    if want_open && !st.mic_open {
        open_mic_input(st, shared, hid, now);
        st.mic_open = true;
        st.next_light = now;
    } else if !want_open && st.mic_open {
        close_mic_input(st, shared, hid);
        st.mic_open = false;
        st.mic_reason = decision.active_reason;
        st.next_light = now;
    }

    // Level-synced default-input pin: works on open, stays in sync when the UI toggles
    // `auto_switch_default_input` while the microphone is open, and restores on close.
    // Failures retry at most once per second so a missing device cannot flood CoreAudio.
    if decision.pin_default_input && !st.pin.is_pinned() {
        let retry_due = st.pin_retry_after.map_or(true, |at| now >= at);
        if retry_due {
            let result = if st.bt_link_active {
                st.pin.pin_to_bluetooth_mic()
            } else {
                st.pin.pin_to_usb_mic()
            };
            match result {
                Ok(_) => {
                    st.pin_retry_after = None;
                    st.last_pin_error_at = None;
                }
                Err(error) => {
                    st.pin_retry_after = Some(now + PIN_RETRY_DELAY);
                    if st
                        .last_pin_error_at
                        .map_or(true, |last| now.duration_since(last) >= PIN_ERROR_LOG_INTERVAL)
                    {
                        warn!(%error, "could not temporarily pin the default input to the controller microphone");
                        st.last_pin_error_at = Some(now);
                    }
                }
            }
        }
    }
    if !decision.pin_default_input && st.pin.is_pinned() {
        let retry_due = st.pin_retry_after.map_or(true, |at| now >= at);
        if retry_due {
            match st.pin.restore() {
                Ok(()) => {
                    st.pin_retry_after = None;
                    st.last_pin_error_at = None;
                }
                Err(error) => {
                    st.pin_retry_after = Some(now + PIN_RETRY_DELAY);
                    if st
                        .last_pin_error_at
                        .map_or(true, |last| now.duration_since(last) >= PIN_ERROR_LOG_INTERVAL)
                    {
                        warn!(%error, "could not restore the default input device");
                        st.last_pin_error_at = Some(now);
                    }
                }
            }
        }
    }
    if decision.pin_default_input == st.pin.is_pinned() {
        st.pin_retry_after = None;
    }
}

fn send_bt_mic_enable(st: &mut EngineState, shared: &EngineShared, hid: Option<&HidManager>) {
    // Before the writes: they block, and the controller may answer with audio meanwhile.
    let _ = shared.xpc_audio.mic_begin();
    let audio_config = build_bt_audio_config();
    if let Some(manager) = hid {
        if let Err(error) = manager.write_bt_raw(0x31, &audio_config) {
            debug!(%error, "could not send Bluetooth audio config");
        }
    }
    let mic_control = build_bt_mic_control(true, st.composer.take_counter());
    if let Some(manager) = hid {
        if let Err(error) = manager.write_bt_raw(0x32, &mic_control) {
            debug!(%error, "could not send Bluetooth microphone open");
        }
    }
    st.composer.microphone = true;
    shared.xpc_audio.capture("capturing");
}

fn open_mic_input(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    if st.bt_link_active {
        send_bt_mic_enable(st, shared, hid);
        st.bt_mic_packet_snapshot = shared.mic_packets.load(Ordering::Relaxed);
        st.bt_mic_resend_at = Some(now + MIC_RESEND_DELAY);
        st.bt_mic_resend_count = 0;
    } else if let Err(error) = st.usb_monitor.start() {
        warn!(%error, "could not start the USB DualSense microphone monitor");
    }
}

fn close_mic_input(st: &mut EngineState, shared: &EngineShared, hid: Option<&HidManager>) {
    if st.bt_link_active {
        let packet = build_bt_mic_control(false, st.composer.take_counter());
        if let Some(manager) = hid {
            if let Err(error) = manager.write_bt_raw(0x32, &packet) {
                debug!(%error, "could not send Bluetooth microphone close");
            }
        }
        st.composer.microphone = false;
        shared.xpc_audio.mic_end();
        shared.xpc_audio.capture("idle");
    } else {
        st.usb_monitor.stop();
    }
    shared.voice_loudness.lock().reset();
    st.bt_mic_resend_at = None;
    st.bt_mic_resend_count = 0;
}

// MARK: - Lights, output reports & status

fn compute_light_for(st: &EngineState, shared: &EngineShared, now: Instant) -> LightFrame {
    let level = shared.voice_loudness.lock().level();
    let voice_level = if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let input = LightInput {
        desktop_enabled: shared.desktop_enabled.load(Ordering::Relaxed),
        mic_open: st.mic_open,
        voice_level,
        battery_percent: st.last_input.as_ref().map_or(100, |state| state.battery),
        charging: st.last_input.as_ref().is_some_and(|state| state.charging),
        passthrough: st.passthrough_active,
        now_sec: now.duration_since(shared.started).as_secs_f64(),
    };
    compute_light(&st.prefs.light, &input)
}

fn apply_light_frame(output: &mut PadOutputState, frame: LightFrame) -> LightFrame {
    output.set_lightbar(frame.rgb[0], frame.rgb[1], frame.rgb[2]);
    if let Some(player_leds) = frame.player_leds {
        output.set_player_leds(player_leds);
    }
    if let Some(mic_led) = frame.mic_led {
        output.set_mic_led(mic_led);
    }
    frame
}

fn tick_light_output(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    // Expire temporary trigger previews first, restoring the active profile's effect.
    for index in 0..2 {
        if let Some(until) = st.previews[index] {
            if now >= until {
                st.previews[index] = None;
                if !st.passthrough_active {
                    if index == 0 {
                        st.output
                            .set_trigger(TriggerSide::Left, &st.active_profile.left_trigger);
                    } else {
                        st.output
                            .set_trigger(TriggerSide::Right, &st.active_profile.right_trigger);
                    }
                    st.force_output = true;
                }
            }
        }
    }

    let frame = compute_light_for(st, shared, now);
    st.last_light_rgb = frame.rgb;
    if !st.passthrough_active {
        apply_light_frame(&mut st.output, frame);
        flush_output_if_needed(st, hid, now);
    }
}

fn flush_output_if_needed(st: &mut EngineState, hid: Option<&HidManager>, now: Instant) {
    if !st.connected {
        st.force_output = false;
        return;
    }
    if st.passthrough_active {
        return;
    }
    let snapshot = OutputSnapshot::of(&st.output);
    if !st.force_output && st.last_written == Some(snapshot) {
        return;
    }
    let Some(manager) = hid else {
        st.force_output = false;
        return;
    };
    let report = st.output.build_usb_report();
    match manager.write_output(&report) {
        Ok(()) => {
            st.last_written = Some(snapshot);
            st.force_output = false;
            st.last_output_error_at = None;
        }
        Err(error) => {
            if st
                .last_output_error_at
                .map_or(true, |last| now.duration_since(last) >= Duration::from_secs(2))
            {
                warn!(%error, "could not write DualSense output report");
                st.last_output_error_at = Some(now);
            }
        }
    }
}

fn pressed_button_names(state: &InputState) -> Vec<String> {
    const BUTTONS: [(Buttons, &str); 23] = [
        (Buttons::CROSS, "cross"),
        (Buttons::CIRCLE, "circle"),
        (Buttons::SQUARE, "square"),
        (Buttons::TRIANGLE, "triangle"),
        (Buttons::L1, "l1"),
        (Buttons::R1, "r1"),
        (Buttons::L2, "l2"),
        (Buttons::R2, "r2"),
        (Buttons::L3, "l3"),
        (Buttons::R3, "r3"),
        (Buttons::CREATE, "create"),
        (Buttons::OPTIONS, "options"),
        (Buttons::PS, "ps"),
        (Buttons::TOUCHPAD, "touchpad"),
        (Buttons::MUTE, "mute"),
        (Buttons::DPAD_UP, "dpad_up"),
        (Buttons::DPAD_DOWN, "dpad_down"),
        (Buttons::DPAD_LEFT, "dpad_left"),
        (Buttons::DPAD_RIGHT, "dpad_right"),
        (Buttons::FN_LEFT, "fn_left"),
        (Buttons::FN_RIGHT, "fn_right"),
        (Buttons::PADDLE_LEFT, "paddle_left"),
        (Buttons::PADDLE_RIGHT, "paddle_right"),
    ];
    let mut names: Vec<String> = BUTTONS
        .iter()
        .filter(|(button, _)| state.buttons.contains(*button))
        .map(|(_, name)| (*name).to_string())
        .collect();
    // Mirror the browser preview: triggers also light up once they are pressed past half
    // travel, even on a report whose digital L2/R2 bits are not set yet.
    if state.l2 >= 0.5 && !names.iter().any(|name| name == "l2") {
        names.push("l2".to_string());
    }
    if state.r2 >= 0.5 && !names.iter().any(|name| name == "r2") {
        names.push("r2".to_string());
    }
    names
}

fn mic_reason_name(reason: MicReason) -> &'static str {
    match reason {
        MicReason::None => "none",
        MicReason::BindingHold => "binding_hold",
        MicReason::BindingToggle => "binding_toggle",
        MicReason::Manual => "manual",
        MicReason::HalLease => "hal_lease",
        MicReason::ExternalApp => "external_app",
        MicReason::Tail => "tail",
    }
}

fn build_live_status(st: &EngineState, shared: &EngineShared) -> LiveStatus {
    let input = st.last_input.as_ref();
    let level = shared.voice_loudness.lock().level();
    let voice_level = if level.is_finite() {
        level.clamp(0.0, 1.0)
    } else {
        0.0
    };
    LiveStatus {
        connected: st.connected,
        transport: if st.connected { st.transport } else { None },
        dual_link_bt_coils: st.connected && st.dual_link_bt,
        battery: input.map_or(0, |state| state.battery),
        charging: input.is_some_and(|state| state.charging),
        fast_link_7_5ms: st.connected
            && st.bt_link_active
            && st.fast_link.is_fast()
            && shared.xpc_audio.is_connected(),
        desktop_enabled: shared.desktop_enabled.load(Ordering::Relaxed),
        active_profile_name: st.active_profile_name.clone(),
        front_app_bundle_id: st.front_bundle.clone(),
        passthrough_active: st.passthrough_active,
        mic_open: st.connected && st.mic_open,
        mic_reason: mic_reason_name(st.mic_reason).to_string(),
        hal_lease_active: shared.hal_lease_active.load(Ordering::Relaxed),
        voice_level,
        lightbar_rgb: if st.connected {
            st.last_light_rgb
        } else {
            [0, 0, 0]
        },
        left_x: input.map_or(0.0, |state| state.left_x),
        left_y: input.map_or(0.0, |state| state.left_y),
        right_x: input.map_or(0.0, |state| state.right_x),
        right_y: input.map_or(0.0, |state| state.right_y),
        l2: input.map_or(0.0, |state| state.l2.clamp(0.0, 1.0)),
        r2: input.map_or(0.0, |state| state.r2.clamp(0.0, 1.0)),
        pressed_buttons: input.map_or_else(Vec::new, pressed_button_names),
    }
}

/// Advance the L1 HUD. Runs once per loop turn, and every HID report is one turn, so pausing,
/// passthrough, disconnects and profile switches are all noticed here without extra hooks.
fn tick_overlay(st: &mut EngineState, shared: &EngineShared, now: Instant) {
    let l1_down = st
        .last_input
        .as_ref()
        .is_some_and(|input| input.buttons.contains(Buttons::L1));
    let bindings = &st.active_profile.bindings;
    let content_ok = if st.overlay.is_engaged() {
        *bindings == st.overlay_source
    } else {
        bindings.iter().any(is_overlay_shortcut)
    };
    let allowed = st.connected && st.last_desktop && !st.passthrough_active && content_ok;
    let active = if l1_down {
        st.mapper.active_chord_partners(InputId::L1)
    } else {
        Vec::new()
    };
    let Some(command) = st.overlay.tick(
        now,
        OverlayInput {
            l1_down,
            allowed,
            switching: st.mapper.is_app_switching(),
            active: &active,
        },
    ) else {
        return;
    };
    if command == OverlayCommand::Arm {
        st.overlay_source = st.active_profile.bindings.clone();
        st.overlay_content = overlay_bindings(&st.overlay_source);
    }
    let rows = extra_rows(&st.overlay_content);
    if command != OverlayCommand::OrderOut {
        let snapshot = OverlaySnapshot {
            visible: st.overlay.is_visible(),
            language: st.prefs.language,
            active_partners: st.overlay.active().to_vec(),
            extra_rows: rows,
            bindings: st.overlay_content.clone(),
        };
        *shared.latest_overlay.write() = Some(snapshot.clone());
        if let Err(error) = shared.app.emit_to(overlay::OVERLAY_LABEL, L1_OVERLAY_EVENT, &snapshot) {
            debug!(%error, "could not emit the L1 HUD snapshot");
        }
    }
    match command {
        OverlayCommand::Arm => overlay::arm(&shared.app, rows),
        OverlayCommand::Reveal => overlay::reveal(&shared.app),
        OverlayCommand::Conceal => overlay::conceal(&shared.app),
        OverlayCommand::OrderOut => {
            *shared.latest_overlay.write() = None;
            overlay::order_out(&shared.app);
        }
        OverlayCommand::Update => {}
    }
}

fn emit_status(st: &mut EngineState, shared: &EngineShared) {
    let status = build_live_status(st, shared);
    *shared.live.write() = status.clone();
    if !shared.ui_visible.load(Ordering::Relaxed) {
        return;
    }
    if let Err(error) = shared.app.emit_to(MAIN_WINDOW_LABEL, STATUS_EVENT, &status) {
        debug!(%error, "could not emit live status");
    }
}

fn cleanup(st: &mut EngineState, shared: &EngineShared, hid: Option<&HidManager>) {
    let now = Instant::now();
    if st.bt_link_active && st.composer.microphone {
        if let Some(manager) = hid {
            let packet = build_bt_mic_control(false, st.composer.take_counter());
            let _ = manager.write_bt_raw(0x32, &packet);
        }
        st.composer.microphone = false;
    }
    let events = st.mapper.release_all();
    execute_mapper_events(st, shared, events, now);
    st.injector.release_all();
    restore_cursor_boost(st);
    if st.overlay.is_engaged() || st.overlay.deadline().is_some() {
        *shared.latest_overlay.write() = None;
        overlay::order_out(&shared.app);
    }
    if let Some(mut monitor) = st.mouse_monitor.take() {
        monitor.stop();
    }
    if let Some(pending) = st.pending_power_off.take() {
        let _ = pending.reply.send(Err("应用正在退出".to_string()));
    }
    st.usb_monitor.stop();
    let _ = st.pin.restore();
    shared.xpc_audio.mic_end();
    shared.xpc_audio.capture("idle");
    shared.xpc_audio.set_presence(false);
    release_fast_link(st, shared);
    shared.voice_loudness.lock().reset();
    st.usb_coils.shutdown();
    if let Some(manager) = hid {
        manager.set_passthrough(false);
    }
}

/// Begin powering off the active Bluetooth DualSense: cleanly release inputs/mic/HUD,
/// pump a brief farewell haptic cue (`MicClose`), and arm the `0x08` power-off feature report.
fn begin_power_off(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
    reply: Sender<Result<(), String>>,
) {
    if st.pending_power_off.is_some() {
        let _ = reply.send(Ok(()));
        return;
    }
    if !st.connected {
        let _ = reply.send(Err("手柄未连接".to_string()));
        return;
    }
    if st.transport != Some(Transport::Bluetooth) {
        let _ = reply.send(Err(
            "仅蓝牙连接时支持关闭手柄电源，有线连接请直接拔下 USB 线".to_string(),
        ));
        return;
    }
    let Some(manager) = hid else {
        let _ = reply.send(Err("HID 未就绪".to_string()));
        return;
    };

    // Release all held desktop inputs, HUD overlay, cursor boost and microphone immediately.
    let events = st.mapper.release_all();
    execute_mapper_events(st, shared, events, now);
    st.injector.release_all();
    restore_cursor_boost(st);
    if st.overlay.is_engaged() || st.overlay.deadline().is_some() {
        st.overlay = OverlayGate::new();
        *shared.latest_overlay.write() = None;
        overlay::order_out(&shared.app);
    }
    st.binding_mic_hold = false;
    st.binding_mic_toggle = false;
    shared.manual_mic.store(false, Ordering::Relaxed);
    st.mic_policy.reset();
    st.mic_open = false;
    st.mic_reason = MicReason::None;
    if st.bt_link_active && st.composer.microphone {
        let packet = build_bt_mic_control(false, st.composer.take_counter());
        let _ = manager.write_bt_raw(0x32, &packet);
        st.composer.microphone = false;
    }
    shared.xpc_audio.mic_end();
    shared.xpc_audio.capture("idle");
    if st.pin.is_pinned() {
        let _ = st.pin.restore();
    }
    // Game passthrough stays as it is: writes do not need the seize, and if the power-off
    // fails the game must still have the controller.

    // Release adaptive triggers right away and queue a brief descending tactile farewell cue.
    st.previews = [None, None];
    st.output
        .set_trigger(TriggerSide::Left, &TriggerEffectConfig::Off);
    st.output
        .set_trigger(TriggerSide::Right, &TriggerEffectConfig::Off);
    st.force_output = true;
    st.next_light = now;

    let delay = if st.prefs.haptic_enabled && st.bt_link_active {
        play_haptic(st, shared, HapticCue::MicClose);
        st.next_slot = now;
        Duration::from_millis(165)
    } else {
        Duration::from_millis(35)
    };

    info!("scheduled Bluetooth DualSense power-off after {} ms farewell cue", delay.as_millis());
    st.pending_power_off = Some(PendingPowerOff {
        fire_at: now + delay,
        reply,
    });
}

/// Keep the Bluetooth link at 7.5 ms: ask for it, check that it took effect, ask again if not.
fn tick_fast_link(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    let input = LinkInput {
        wanted: st.connected && st.bt_link_active && shared.xpc_audio.is_connected(),
        reports: hid.map_or(0, HidManager::bt_report_count),
    };
    let before = st.fast_link.status();
    match st.fast_link.tick(now, input) {
        Some(LinkCommand::Hold) => shared.xpc_audio.set_link(true),
        Some(LinkCommand::Release) => shared.xpc_audio.set_link(false),
        None => {}
    }
    let after = st.fast_link.status();
    if after != before {
        let rate = st.fast_link.last_rate().map_or(-1.0, f64::round);
        info!(from = ?before, to = ?after, reports_per_second = rate, "Bluetooth link");
    }
}

fn release_fast_link(st: &mut EngineState, shared: &EngineShared) {
    st.fast_link.release();
    shared.xpc_audio.set_link(false);
}

/// Power a Bluetooth controller off once it has been left unused for the configured time.
/// A USB connection, an open microphone and a playing speaker all hold the countdown at zero.
fn tick_idle_power_off(
    st: &mut EngineState,
    shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    let input = IdleInput {
        eligible: st.connected
            && st.transport == Some(Transport::Bluetooth)
            && st.pending_power_off.is_none(),
        busy: st.mic_open || st.speaker_active,
        timeout: idle_power_off_timeout(st.prefs.idle_power_off_enabled, st.prefs.idle_power_off_minutes),
    };
    if !st.idle.tick(now, input) {
        return;
    }
    info!(minutes = st.prefs.idle_power_off_minutes, "controller idle; powering it off");
    // Nobody waits for the result; `tick_pending_power_off` logs it.
    let (reply, _) = crossbeam_channel::bounded(1);
    begin_power_off(st, shared, hid, now, reply);
}

fn tick_pending_power_off(
    st: &mut EngineState,
    _shared: &EngineShared,
    hid: Option<&HidManager>,
    now: Instant,
) {
    let due = st
        .pending_power_off
        .as_ref()
        .is_some_and(|pending| now >= pending.fire_at);
    if !due {
        return;
    }
    let Some(pending) = st.pending_power_off.take() else {
        return;
    };
    if !st.connected || st.transport != Some(Transport::Bluetooth) {
        let _ = pending.reply.send(Ok(()));
        return;
    }
    let Some(manager) = hid else {
        let _ = pending.reply.send(Err("HID 未就绪".to_string()));
        return;
    };

    // Best-effort dark/neutral report before issuing Bluetooth control power-off (0x08).
    st.output.reset_for_passthrough();
    let release = st.output.passthrough_release_report();
    let _ = manager.write_output(&release);

    let report = build_bt_power_off_feature_report();
    let result = manager.write_bt_feature(BT_POWER_OFF_FEATURE_REPORT_ID, &report);
    match &result {
        Ok(()) => info!("sent Bluetooth DualSense power-off feature report (0x08)"),
        Err(error) => {
            warn!(%error, "Bluetooth DualSense power-off failed");
            // The controller is still on: give it back its triggers and light.
            if !st.passthrough_active {
                apply_profile_triggers(st);
            }
            st.last_written = None;
            st.force_output = true;
            st.next_light = now;
        }
    }
    let _ = pending.reply.send(result);
}
