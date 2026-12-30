//! Bluetooth microphone gating policy.
//!
//! Replaces the old rigid MIC-GATE (which only opened the Bluetooth microphone while DS
//! Control itself recorded) with a configurable, process-aware policy:
//!
//! - [`MicPolicyMode::BindingAndSmart`] (default): open for pad bindings (hold/toggle),
//!   explicit manual override, or an allowed external recording app. External apps are
//!   detected from `active_input_clients`; processes in `excluded_processes` (System
//!   Settings' Sound pane, System Preferences, Control Center — anything that merely watches
//!   the input device) are ignored so they cannot hold the microphone open. A bare HAL lease
//!   never opens the microphone in this mode: with no identified recording client the
//!   microphone stays closed, which is what makes System Settings unable to hold it open.
//! - [`MicPolicyMode::FollowHal`]: legacy behaviour — any HAL lease opens the microphone,
//!   regardless of the exclusion list or `allow_external_apps`. Bindings and the manual
//!   override still work.
//! - [`MicPolicyMode::Manual`]: only `manual_open` opens the microphone; bindings, HAL
//!   leases and external apps are all ignored.
//!
//! Every reason also has a release tail: when the last demand ends, the microphone stays
//! open for `tail_ms` (default 400 ms) so the final audio frames are not cut off, then
//! closes. `active_reason` is [`MicReason::Tail`] during that window. A mode change cancels
//! any running tail.

use serde::{Deserialize, Serialize};

fn default_tail_ms() -> u32 {
    400
}
fn default_allow_external_apps() -> bool {
    true
}
fn default_excluded_processes() -> Vec<String> {
    vec![
        "System Settings".to_string(),
        "SystemPreferences".to_string(),
        "com.apple.systempreferences".to_string(),
        "ControlCenter".to_string(),
    ]
}

/// How the Bluetooth microphone decides to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicPolicyMode {
    /// Pad bindings + manual override + allowed external recording apps (default).
    #[default]
    #[serde(alias = "bindingAndSmart", alias = "smart")]
    BindingAndSmart,
    /// Legacy: follow the HAL lease, ignoring exclusions and `allow_external_apps`.
    #[serde(alias = "followHal", alias = "follow_hal_lease")]
    FollowHal,
    /// Only the explicit `manual_open` input.
    Manual,
}

/// Why the microphone is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicReason {
    /// Closed, no active reason.
    #[default]
    None,
    /// A held binding with `open_mic` (for example L2 held as Fn).
    BindingHold,
    /// A toggled binding / latched toggle (for example the Mute key's ToggleMic).
    BindingToggle,
    /// The explicit manual override.
    Manual,
    /// The HAL plugin's virtual microphone device has a lease (FollowHal mode, or no
    /// client names could be resolved in BindingAndSmart mode).
    HalLease,
    /// An allowed external recording application is using the input.
    ExternalApp,
    /// The last demand ended and the release tail is keeping the microphone open.
    Tail,
}

/// Microphone policy configuration (persisted in `preferences.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicPolicyConfig {
    pub mode: MicPolicyMode,
    /// Keep the microphone open this many milliseconds after the last demand ends.
    #[serde(default = "default_tail_ms")]
    pub tail_ms: u32,
    /// In `BindingAndSmart` mode, let non-excluded external recording apps open the mic.
    #[serde(default = "default_allow_external_apps")]
    pub allow_external_apps: bool,
    /// Ask the runtime to pin the system default input to the controller microphone while
    /// the microphone is open.
    pub auto_switch_default_input: bool,
    /// Process names (or bundle ids / executable paths) whose input use never opens the mic
    /// on its own in `BindingAndSmart` mode. Matching ignores case, spaces and punctuation.
    #[serde(default = "default_excluded_processes")]
    pub excluded_processes: Vec<String>,
}

impl Default for MicPolicyConfig {
    fn default() -> Self {
        Self {
            mode: MicPolicyMode::BindingAndSmart,
            tail_ms: default_tail_ms(),
            allow_external_apps: default_allow_external_apps(),
            auto_switch_default_input: false,
            excluded_processes: default_excluded_processes(),
        }
    }
}

/// Inputs sampled once per evaluation tick.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MicPolicyInput {
    /// Monotonic time in milliseconds.
    pub now_ms: u64,
    /// A binding that opens the mic while held (L2 as hold-to-talk / Fn) is active.
    pub binding_hold_active: bool,
    /// A latched mic toggle from a binding is active.
    pub binding_toggle_active: bool,
    /// Explicit manual override.
    pub manual_open: bool,
    /// The HAL plugin's virtual microphone device has a lease.
    pub hal_lease_active: bool,
    /// Processes currently using the input device (names, bundle ids or paths).
    pub active_input_clients: Vec<String>,
}

/// Decision for this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MicDecision {
    /// Whether the Bluetooth microphone should be open.
    pub open_bt_mic: bool,
    /// Whether the system default input should be pinned to the controller microphone
    /// (`auto_switch_default_input && open_bt_mic`).
    pub pin_default_input: bool,
    /// The strongest active reason (`Tail` while only the release tail keeps it open).
    pub active_reason: MicReason,
}

/// Stateful evaluator that tracks the release tail across ticks.
///
/// The engine is plain data (`Send`), cheap to keep next to the connection runtime.
#[derive(Debug, Clone)]
pub struct MicPolicyEngine {
    released_at_ms: Option<u64>,
    open: bool,
    reason: MicReason,
    last_mode: Option<MicPolicyMode>,
}

impl Default for MicPolicyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MicPolicyEngine {
    pub fn new() -> Self {
        Self {
            released_at_ms: None,
            open: false,
            reason: MicReason::None,
            last_mode: None,
        }
    }

    /// Whether the microphone was open at the last evaluation.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The reason reported at the last evaluation.
    pub fn active_reason(&self) -> MicReason {
        self.reason
    }

    /// Forget all runtime state (for a new connection or after tests).
    pub fn reset(&mut self) {
        self.released_at_ms = None;
        self.open = false;
        self.reason = MicReason::None;
        self.last_mode = None;
    }

    /// Normalize a process name / bundle id / path for exclusion matching: keep only
    /// alphanumeric characters (Unicode-aware, so `"系统设置"` and `"微信"` are preserved) and
    /// lowercase them. `"Control Center"`, `"ControlCenter"` and `"com.apple.ControlCenter"`
    /// all normalize to a string containing `"controlcenter"`.
    pub fn normalize_process(name: &str) -> String {
        name.trim()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect()
    }

    /// Whether `client` matches any entry of `excluded` (case-, space- and punctuation-
    /// insensitive substring match after normalization).
    pub fn is_process_excluded(client: &str, excluded: &[String]) -> bool {
        let normalized = Self::normalize_process(client);
        if normalized.is_empty() {
            return false;
        }
        excluded.iter().any(|entry| {
            let needle = Self::normalize_process(entry);
            !needle.is_empty() && (normalized == needle || normalized.contains(&needle))
        })
    }

    fn external_demand(cfg: &MicPolicyConfig, input: &MicPolicyInput) -> bool {
        if !cfg.allow_external_apps {
            return false;
        }
        // Only an identified, non-excluded recording client counts. A HAL lease alone is
        // not enough in the smart mode (that was the old MIC-GATE problem); FollowHal is
        // the mode that trusts the lease by itself.
        input
            .active_input_clients
            .iter()
            .filter(|client| !client.trim().is_empty())
            .filter(|client| !Self::normalize_process(client).is_empty())
            .any(|client| !Self::is_process_excluded(client, &cfg.excluded_processes))
    }

    fn demand(&self, cfg: &MicPolicyConfig, input: &MicPolicyInput) -> Option<MicReason> {
        match cfg.mode {
            MicPolicyMode::Manual => input.manual_open.then_some(MicReason::Manual),
            MicPolicyMode::FollowHal => {
                if input.binding_hold_active {
                    Some(MicReason::BindingHold)
                } else if input.binding_toggle_active {
                    Some(MicReason::BindingToggle)
                } else if input.manual_open {
                    Some(MicReason::Manual)
                } else if input.hal_lease_active {
                    Some(MicReason::HalLease)
                } else {
                    None
                }
            }
            MicPolicyMode::BindingAndSmart => {
                if input.binding_hold_active {
                    Some(MicReason::BindingHold)
                } else if input.binding_toggle_active {
                    Some(MicReason::BindingToggle)
                } else if input.manual_open {
                    Some(MicReason::Manual)
                } else if Self::external_demand(cfg, input) {
                    Some(MicReason::ExternalApp)
                } else {
                    None
                }
            }
        }
    }

    /// Evaluate one tick of the policy and return the microphone decision.
    ///
    /// When the last demand disappears, the microphone stays open until
    /// `release_time + tail_ms` (`now_ms >= deadline` closes it) and reports
    /// [`MicReason::Tail`] meanwhile. `tail_ms == 0` closes immediately. Switching modes
    /// clears any running tail so `Manual` really is manual from the first tick.
    pub fn evaluate(&mut self, cfg: &MicPolicyConfig, input: &MicPolicyInput) -> MicDecision {
        if self.last_mode != Some(cfg.mode) {
            self.last_mode = Some(cfg.mode);
            self.released_at_ms = None;
            self.open = false;
            self.reason = MicReason::None;
        }

        let now = input.now_ms;
        let demand = self.demand(cfg, input);

        if let Some(reason) = demand {
            self.released_at_ms = None;
            self.open = true;
            self.reason = reason;
        } else if let Some(released_at) = self.released_at_ms {
            let deadline = released_at.saturating_add(u64::from(cfg.tail_ms));
            if now < deadline {
                self.open = true;
                self.reason = MicReason::Tail;
            } else {
                self.released_at_ms = None;
                self.open = false;
                self.reason = MicReason::None;
            }
        } else if self.open {
            // First tick without demand: start the release tail.
            if cfg.tail_ms == 0 {
                self.open = false;
                self.reason = MicReason::None;
            } else {
                self.released_at_ms = Some(now);
                self.open = true;
                self.reason = MicReason::Tail;
            }
        } else {
            self.open = false;
            self.reason = MicReason::None;
        }

        MicDecision {
            open_bt_mic: self.open,
            pin_default_input: cfg.auto_switch_default_input && self.open,
            active_reason: self.reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(now_ms: u64) -> MicPolicyInput {
        MicPolicyInput {
            now_ms,
            ..MicPolicyInput::default()
        }
    }

    #[test]
    fn defaults_match_the_specification() {
        let cfg = MicPolicyConfig::default();
        assert_eq!(cfg.mode, MicPolicyMode::BindingAndSmart);
        assert_eq!(cfg.tail_ms, 400);
        assert!(cfg.allow_external_apps);
        assert!(!cfg.auto_switch_default_input);
        assert_eq!(
            cfg.excluded_processes,
            vec![
                "System Settings".to_string(),
                "SystemPreferences".to_string(),
                "com.apple.systempreferences".to_string(),
                "ControlCenter".to_string()
            ]
        );
        let decision = MicPolicyEngine::new().evaluate(&cfg, &input(0));
        assert!(!decision.open_bt_mic);
        assert!(!decision.pin_default_input);
        assert_eq!(decision.active_reason, MicReason::None);
    }

    #[test]
    fn binding_hold_opens_immediately_and_closes_after_the_tail() {
        let cfg = MicPolicyConfig::default();
        let mut engine = MicPolicyEngine::new();
        let held = MicPolicyInput {
            binding_hold_active: true,
            ..input(0)
        };
        let d = engine.evaluate(&cfg, &held);
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingHold);
        assert!(!d.pin_default_input);
        assert!(engine.is_open());
        assert_eq!(engine.active_reason(), MicReason::BindingHold);

        // Still held at 100 ms.
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(100)
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingHold);

        // Released at 120 ms: stays open for the 400 ms tail.
        let d = engine.evaluate(&cfg, &input(120));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::Tail);
        // 399 ms after release is still within the tail, exactly 400 ms closes it.
        let d = engine.evaluate(&cfg, &input(519));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::Tail);
        let d = engine.evaluate(&cfg, &input(520));
        assert!(!d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::None);
        assert!(!engine.is_open());
        // Further ticks stay closed.
        let d = engine.evaluate(&cfg, &input(600));
        assert!(!d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::None);
    }

    #[test]
    fn pressing_again_during_the_tail_cancels_closing() {
        let cfg = MicPolicyConfig::default();
        let mut engine = MicPolicyEngine::new();
        engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(0)
            },
        );
        engine.evaluate(&cfg, &input(50)); // tail until 450
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(200)
            },
        );
        assert_eq!(d.active_reason, MicReason::BindingHold);
        let d = engine.evaluate(&cfg, &input(300)); // tail until 700
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::Tail);
        assert!(engine.evaluate(&cfg, &input(699)).open_bt_mic);
        assert!(!engine.evaluate(&cfg, &input(700)).open_bt_mic);
    }

    #[test]
    fn zero_tail_closes_immediately_and_custom_tail_is_honoured() {
        let mut cfg = MicPolicyConfig {
            tail_ms: 0,
            ..MicPolicyConfig::default()
        };
        let mut engine = MicPolicyEngine::new();
        engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(0)
            },
        );
        let d = engine.evaluate(&cfg, &input(10));
        assert!(!d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::None);

        cfg.tail_ms = 100;
        let mut engine = MicPolicyEngine::new();
        engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(1000)
            },
        );
        assert!(engine.evaluate(&cfg, &input(1100)).open_bt_mic, "tail started at 1100");
        assert!(engine.evaluate(&cfg, &input(1199)).open_bt_mic);
        assert!(!engine.evaluate(&cfg, &input(1200)).open_bt_mic);
    }

    #[test]
    fn binding_toggle_keeps_the_mic_open_until_toggled_off() {
        let cfg = MicPolicyConfig::default();
        let mut engine = MicPolicyEngine::new();
        let toggled = MicPolicyInput {
            binding_toggle_active: true,
            ..input(0)
        };
        let d = engine.evaluate(&cfg, &toggled);
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingToggle);
        // Toggle stays latched across many ticks, no tail involved.
        let d = engine.evaluate(&cfg, &MicPolicyInput { binding_toggle_active: true, ..input(5_000) });
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingToggle);
        // Untoggle: tail keeps it open, then closes.
        let d = engine.evaluate(&cfg, &input(5_100));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::Tail);
        assert!(!engine.evaluate(&cfg, &input(5_500)).open_bt_mic);
    }

    #[test]
    fn external_recording_apps_open_the_mic_unless_excluded_or_disallowed() {
        let cfg = MicPolicyConfig::default();
        let mut engine = MicPolicyEngine::new();
        let with_clients = |clients: &[&str], hal: bool| MicPolicyInput {
            hal_lease_active: hal,
            active_input_clients: clients.iter().map(|s| (*s).to_string()).collect(),
            ..input(0)
        };

        // An ordinary recorder opens the mic even without a HAL lease.
        let d = engine.evaluate(&cfg, &with_clients(&["Audacity"], false));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::ExternalApp);
        engine.reset();

        // A HAL lease with a named external client also opens it.
        let d = engine.evaluate(&cfg, &with_clients(&["Zoom"], true));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::ExternalApp);
        engine.reset();

        // System Settings / System Preferences / Control Center alone never open it.
        for excluded in [
            "System Settings",
            "System Preferences",
            "SystemPreferences",
            "com.apple.systempreferences",
            "ControlCenter",
            "Control Center",
            "/System/Library/CoreServices/System Settings.app/Contents/MacOS/System Settings",
        ] {
            let mut eng = MicPolicyEngine::new();
            let d = eng.evaluate(&cfg, &with_clients(&[excluded], true));
            assert!(!d.open_bt_mic, "{excluded} must not hold the microphone open");
            assert_eq!(d.active_reason, MicReason::None);
        }

        // An excluded watcher plus a real recorder opens it.
        let d = engine.evaluate(&cfg, &with_clients(&["System Settings", "Audacity"], true));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::ExternalApp);
        engine.reset();

        // A bare HAL lease (no identified recording client) never opens the mic in the
        // smart mode; this is what keeps System Settings from holding it open.
        let d = engine.evaluate(&cfg, &with_clients(&[], true));
        assert!(!d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::None);
        engine.reset();

        // Without a lease and without clients, nothing opens.
        let d = engine.evaluate(&cfg, &with_clients(&[], false));
        assert!(!d.open_bt_mic);
        engine.reset();

        // allow_external_apps=false ignores clients and HAL leases alike.
        let restricted = MicPolicyConfig {
            allow_external_apps: false,
            ..MicPolicyConfig::default()
        };
        let mut eng = MicPolicyEngine::new();
        assert!(!eng
            .evaluate(&restricted, &MicPolicyInput { hal_lease_active: true, active_input_clients: vec!["Audacity".into()], ..input(0) })
            .open_bt_mic);
        // Bindings still work with external apps disallowed.
        let d = eng.evaluate(
            &restricted,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(10)
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingHold);
    }

    #[test]
    fn external_app_tail_and_binding_takeover_work() {
        let cfg = MicPolicyConfig::default();
        let mut engine = MicPolicyEngine::new();
        let zoom = MicPolicyInput {
            hal_lease_active: true,
            active_input_clients: vec!["Zoom".into()],
            ..input(0)
        };
        assert!(engine.evaluate(&cfg, &zoom).open_bt_mic);
        // Zoom stops at 100 ms; tail lasts until 500 ms.
        let d = engine.evaluate(&cfg, &input(100));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::Tail);
        // Binding hold takes over during the tail without closing.
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(300)
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingHold);
        // Release at 350: fresh tail until 750.
        assert_eq!(engine.evaluate(&cfg, &input(350)).active_reason, MicReason::Tail);
        assert!(engine.evaluate(&cfg, &input(749)).open_bt_mic);
        assert!(!engine.evaluate(&cfg, &input(750)).open_bt_mic);
    }

    #[test]
    fn follow_hal_ignores_exclusions_and_allow_external_apps() {
        let cfg = MicPolicyConfig {
            mode: MicPolicyMode::FollowHal,
            allow_external_apps: false,
            ..MicPolicyConfig::default()
        };
        let mut engine = MicPolicyEngine::new();
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                hal_lease_active: true,
                active_input_clients: vec!["System Settings".into()],
                ..input(0)
            },
        );
        assert!(d.open_bt_mic, "FollowHal trusts the HAL lease even for excluded watchers");
        assert_eq!(d.active_reason, MicReason::HalLease);
        // Without a lease, clients alone do not open it in FollowHal mode.
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                hal_lease_active: false,
                active_input_clients: vec!["Audacity".into()],
                ..input(10)
            },
        );
        assert!(d.open_bt_mic, "still in tail");
        assert_eq!(d.active_reason, MicReason::Tail);
        assert!(!engine.evaluate(&cfg, &input(410)).open_bt_mic);
        // Bindings still work in FollowHal mode.
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(500)
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingHold);
    }

    #[test]
    fn manual_mode_is_purely_manual() {
        let cfg = MicPolicyConfig {
            mode: MicPolicyMode::Manual,
            ..MicPolicyConfig::default()
        };
        let mut engine = MicPolicyEngine::new();
        let everything_else = MicPolicyInput {
            now_ms: 0,
            binding_hold_active: true,
            binding_toggle_active: true,
            manual_open: false,
            hal_lease_active: true,
            active_input_clients: vec!["Audacity".into(), "Zoom".into()],
        };
        for t in [0, 100, 1000] {
            let d = engine.evaluate(&cfg, &MicPolicyInput { now_ms: t, ..everything_else.clone() });
            assert!(!d.open_bt_mic, "Manual ignores bindings, HAL and external apps");
            assert_eq!(d.active_reason, MicReason::None);
        }
        // Manual open turns it on; everything else false.
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                now_ms: 2000,
                manual_open: true,
                ..MicPolicyInput::default()
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::Manual);
        // Manual false: release tail then close.
        let d = engine.evaluate(&cfg, &input(2100));
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::Tail);
        assert!(!engine.evaluate(&cfg, &input(2500)).open_bt_mic);
        // Manual mode with tail 0 closes immediately.
        let instant = MicPolicyConfig {
            mode: MicPolicyMode::Manual,
            tail_ms: 0,
            ..MicPolicyConfig::default()
        };
        let mut eng2 = MicPolicyEngine::new();
        assert!(eng2
            .evaluate(&instant, &MicPolicyInput { manual_open: true, ..input(0) })
            .open_bt_mic);
        assert!(!eng2.evaluate(&instant, &input(1)).open_bt_mic);
    }

    #[test]
    fn switching_mode_clears_a_running_tail() {
        let smart = MicPolicyConfig::default();
        let manual = MicPolicyConfig {
            mode: MicPolicyMode::Manual,
            ..MicPolicyConfig::default()
        };
        let mut engine = MicPolicyEngine::new();
        engine.evaluate(
            &smart,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(0)
            },
        );
        assert_eq!(engine.evaluate(&smart, &input(10)).active_reason, MicReason::Tail);
        assert!(engine.evaluate(&smart, &input(20)).open_bt_mic);
        let d = engine.evaluate(&manual, &input(30));
        assert!(!d.open_bt_mic, "manual mode starts clean, no stale tail");
        assert_eq!(d.active_reason, MicReason::None);
        // Switching back while binding is still held opens again immediately.
        let d = engine.evaluate(
            &smart,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(40)
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::BindingHold);
    }

    #[test]
    fn auto_switch_pins_the_default_input_while_open() {
        let cfg = MicPolicyConfig {
            auto_switch_default_input: true,
            ..MicPolicyConfig::default()
        };
        let mut engine = MicPolicyEngine::new();
        let held = |t| MicPolicyInput {
            now_ms: t,
            binding_hold_active: true,
            ..MicPolicyInput::default()
        };
        let d = engine.evaluate(&cfg, &held(0));
        assert!(d.open_bt_mic);
        assert!(d.pin_default_input);
        // Pinned during the tail too, released when closed.
        let d = engine.evaluate(&cfg, &input(50));
        assert!(d.open_bt_mic);
        assert!(d.pin_default_input);
        let d = engine.evaluate(&cfg, &input(10_000));
        assert!(!d.open_bt_mic);
        assert!(!d.pin_default_input);
        // Default config (auto_switch=false) never pins.
        let mut engine = MicPolicyEngine::new();
        let d = engine.evaluate(&MicPolicyConfig::default(), &held(0));
        assert!(d.open_bt_mic);
        assert!(!d.pin_default_input);
    }

    #[test]
    fn reset_and_process_matching_helpers() {
        let cfg = MicPolicyConfig::default();
        let mut engine = MicPolicyEngine::new();
        engine.evaluate(
            &cfg,
            &MicPolicyInput {
                binding_hold_active: true,
                ..input(0)
            },
        );
        assert!(engine.is_open());
        engine.reset();
        assert!(!engine.is_open());
        assert_eq!(engine.active_reason(), MicReason::None);
        assert!(!engine.evaluate(&cfg, &input(10)).open_bt_mic);

        assert_eq!(MicPolicyEngine::normalize_process("  Control Center.app "), "controlcenterapp");
        assert_eq!(MicPolicyEngine::normalize_process("com.apple.systempreferences"), "comapplesystempreferences");
        let excluded = cfg.excluded_processes.clone();
        assert!(MicPolicyEngine::is_process_excluded("System Settings", &excluded));
        assert!(MicPolicyEngine::is_process_excluded("com.apple.systempreferences", &excluded));
        assert!(MicPolicyEngine::is_process_excluded("ControlCenter", &excluded));
        assert!(MicPolicyEngine::is_process_excluded("Control Center", &excluded));
        assert!(MicPolicyEngine::is_process_excluded("System Preferences", &excluded));
        assert!(!MicPolicyEngine::is_process_excluded("Audacity", &excluded));
        assert!(!MicPolicyEngine::is_process_excluded("Zoom", &excluded));
        assert!(!MicPolicyEngine::is_process_excluded("", &excluded));
        // Empty exclusion entries never match everything.
        assert!(!MicPolicyEngine::is_process_excluded("Audacity", &["".into()]));
    }

    #[test]
    fn unicode_process_names_match_and_blank_clients_are_ignored() {
        // Unicode letters/digits survive normalization (previously ASCII-only filtering
        // turned every CJK process name into an empty string).
        assert_eq!(MicPolicyEngine::normalize_process("系统设置"), "系统设置");
        assert_eq!(MicPolicyEngine::normalize_process("  微 信  "), "微信");
        assert_eq!(MicPolicyEngine::normalize_process("微信.app"), "微信app");
        assert_eq!(MicPolicyEngine::normalize_process("  \t\n  "), "");
        assert_eq!(MicPolicyEngine::normalize_process("ControlCenter"), "controlcenter");
        assert_eq!(MicPolicyEngine::normalize_process("  Control Center.app "), "controlcenterapp");

        let cfg = MicPolicyConfig {
            excluded_processes: vec!["系统设置".into(), "微信工作版".into(), "ControlCenter".into()],
            ..MicPolicyConfig::default()
        };
        assert!(MicPolicyEngine::is_process_excluded("系统设置", &cfg.excluded_processes));
        assert!(MicPolicyEngine::is_process_excluded(" 系统设置 ", &cfg.excluded_processes));
        assert!(MicPolicyEngine::is_process_excluded("系统设置.app", &cfg.excluded_processes));
        assert!(MicPolicyEngine::is_process_excluded("微信工作版", &cfg.excluded_processes));
        assert!(MicPolicyEngine::is_process_excluded("Control Center", &cfg.excluded_processes));
        assert!(!MicPolicyEngine::is_process_excluded("微信", &cfg.excluded_processes));
        assert!(!MicPolicyEngine::is_process_excluded("Audacity", &cfg.excluded_processes));

        // A Chinese excluded watcher holding a HAL lease must not open the microphone.
        let mut engine = MicPolicyEngine::new();
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                hal_lease_active: true,
                active_input_clients: vec!["系统设置".into()],
                ..input(0)
            },
        );
        assert!(!d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::None);

        // Blank / whitespace-only client entries never count as a recording app.
        for blank in ["", "   ", "\t\n", " \t \n "] {
            let mut engine = MicPolicyEngine::new();
            let d = engine.evaluate(
                &cfg,
                &MicPolicyInput {
                    hal_lease_active: true,
                    active_input_clients: vec![blank.into()],
                    ..input(0)
                },
            );
            assert!(!d.open_bt_mic, "blank client {blank:?} opened the microphone");
            assert_eq!(d.active_reason, MicReason::None);
        }
        // Blank entries mixed with an excluded process still do not open it.
        let mut engine = MicPolicyEngine::new();
        assert!(!engine
            .evaluate(
                &cfg,
                &MicPolicyInput {
                    hal_lease_active: true,
                    active_input_clients: vec!["".into(), "   ".into(), "\t\n".into(), "系统设置".into()],
                    ..input(0)
                },
            )
            .open_bt_mic);

        // A real (non-excluded) Chinese recording app opens the microphone, even with
        // blank entries alongside it.
        let mut engine = MicPolicyEngine::new();
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                hal_lease_active: true,
                active_input_clients: vec!["   ".into(), "微信".into()],
                ..input(0)
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::ExternalApp);
        let mut engine = MicPolicyEngine::new();
        let d = engine.evaluate(
            &cfg,
            &MicPolicyInput {
                hal_lease_active: false,
                active_input_clients: vec!["\t\n".into(), " 微信 ".into()],
                ..input(0)
            },
        );
        assert!(d.open_bt_mic);
        assert_eq!(d.active_reason, MicReason::ExternalApp);
        // Unicode case folding works too (e.g. Cyrillic uppercase/lowercase).
        assert_eq!(MicPolicyEngine::normalize_process("  ПРОЦЕСС  "), "процесс");
        assert!(MicPolicyEngine::is_process_excluded(
            "ПРОЦЕСС",
            &["процесс".into()]
        ));
    }

    #[test]
    fn config_and_decision_serde_tolerate_missing_fields() {
        let cfg: MicPolicyConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(cfg, MicPolicyConfig::default());
        let cfg: MicPolicyConfig = serde_json::from_str(r#"{"mode":"manual","tail_ms":0,"excluded_processes":[]}"#).unwrap();
        assert_eq!(cfg.mode, MicPolicyMode::Manual);
        assert_eq!(cfg.tail_ms, 0);
        assert!(cfg.excluded_processes.is_empty());
        assert!(cfg.allow_external_apps, "missing bool keeps default true");
        assert!(!cfg.auto_switch_default_input);
        let aliases: MicPolicyConfig = serde_json::from_str(r#"{"mode":"bindingAndSmart"}"#).unwrap();
        assert_eq!(aliases.mode, MicPolicyMode::BindingAndSmart);
        let follow: MicPolicyConfig = serde_json::from_str(r#"{"mode":"follow_hal"}"#).unwrap();
        assert_eq!(follow.mode, MicPolicyMode::FollowHal);

        let input: MicPolicyInput = serde_json::from_str(r#"{"now_ms":123,"binding_hold_active":true}"#).unwrap();
        assert_eq!(input.now_ms, 123);
        assert!(input.binding_hold_active);
        assert!(!input.hal_lease_active);
        assert!(input.active_input_clients.is_empty());

        let decision = MicDecision {
            open_bt_mic: true,
            pin_default_input: true,
            active_reason: MicReason::ExternalApp,
        };
        let json = serde_json::to_string(&decision).unwrap();
        assert_eq!(
            json,
            r#"{"open_bt_mic":true,"pin_default_input":true,"active_reason":"external_app"}"#
        );
        assert_eq!(serde_json::from_str::<MicDecision>(&json).unwrap(), decision);
        let cfg = MicPolicyConfig::default();
        let json = serde_json::to_string(&cfg).unwrap();
        assert_eq!(serde_json::from_str::<MicPolicyConfig>(&json).unwrap(), cfg);
        assert_eq!(serde_json::to_string(&MicPolicyMode::FollowHal).unwrap(), "\"follow_hal\"");
        assert_eq!(serde_json::to_string(&MicReason::BindingHold).unwrap(), "\"binding_hold\"");
    }
}
