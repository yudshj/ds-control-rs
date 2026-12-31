//! Input mapper: turns a stream of [`InputState`] samples plus a [`Profile`] into desktop
//! events.
//!
//! The mapper is a deterministic state machine with a clean separation between:
//!
//! - **left stick pointer**: radial dead zone, power-curve acceleration, `dt_sec` integration
//!   and sub-pixel remainder accumulation (`MouseMove` events are integer pixels);
//! - **right stick scroll**: radial dead zone, sub-pixel remainder accumulation;
//! - **touchpad**: single-finger pointer movement with a small tap jitter threshold, and
//!   left/right-half (or whole-pad) tap clicks through the `TouchpadLeft` / `TouchpadRight`
//!   bindings;
//! - **triggers (L2/R2)**: independent analog thresholds with hysteresis — press at
//!   `t`, release at `(t - 0.08).max(0.05)` — feeding the same gesture engine as buttons;
//! - **gestures**: `Tap`, `Hold`, `DoubleTap`, `Chord` — any input can use any gesture and
//!   any action;
//! - **actions**: keyboard taps/holds, mouse clicks/holds, media keys, desktop toggle,
//!   microphone toggle, the transient application switcher and haptic cues.
//!
//! The application switcher ([`Action::AppSwitcher`]) is a dedicated zero-delay transient
//! state machine ([`AppSwitcherState`]): holding `binding.input` keeps `Cmd` down and a press
//! edge of `binding.chord_with` (or a single-key binding's own input) opens macOS's
//! ⌘+Tab switcher with `Cmd↓ Tab↓ Tab↑`. While it is held, R1 / D-pad right step forward
//! (`Tab`), D-pad left / Square step backward (`Shift+Tab`), Circle cancels (`Escape` +
//! `Cmd↑`), and releasing the hold key confirms (`Cmd↑`). All ordinary mappings, pointer
//! movement and scrolling are masked while switching (a `ToggleDesktop` binding still works).
//! Every exit path — release, cancel, desktop disable, `ToggleDesktop`, `release_all`, or a
//! profile change — emits a matching `KeyUp("Cmd")` so `⌘` can never stick.
//!
//! Hold bindings are zero-delay: when an input has only `Hold` bindings (for example the
//! default L2 → Fn + `open_mic`), the action and `binding_mic_hold` start on the press edge
//! and end on the release edge with no timeout. Only when the same input also has `Tap` or
//! `DoubleTap` bindings is the hold distinguished by `hold_threshold_sec`; a quick release
//! then becomes a tap. Similarly, `DoubleTap` waits `double_tap_window_sec` for a second
//! press before a competing `Tap` fires.
//!
//! `desktop_enabled` gates pointer/scroll/touchpad and every action except a dedicated
//! `ToggleDesktop` binding, which always works so the user can restore control. Disabling
//! desktop control or calling [`InputMapper::release_all`] releases every held key/mouse
//! button and clears the microphone latches, preventing stuck inputs.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::config::{
    normalize_key_name, normalize_modifiers, Action, Binding, GestureKind, InputId, MediaKey, MouseButton, Profile,
    StickMouseConfig, TouchpadConfig,
};
use crate::haptic::HapticCue;
use crate::protocol::{InputState, TouchPoint};

/// Default analog press threshold for L2/R2 bindings without `trigger_threshold`.
pub const DEFAULT_TRIGGER_THRESHOLD: f32 = 0.35;
/// Release hysteresis subtracted from the press threshold.
pub const TRIGGER_RELEASE_HYSTERESIS: f32 = 0.08;
/// Release threshold never goes below this.
pub const MIN_TRIGGER_RELEASE: f32 = 0.05;
/// Default time an input must be held before a competing `Tap`/`DoubleTap` gives way to `Hold`.
pub const DEFAULT_HOLD_THRESHOLD_SEC: f64 = 0.4;
/// Default window in which two taps count as a `DoubleTap`.
pub const DEFAULT_DOUBLE_TAP_WINDOW_SEC: f64 = 0.35;
/// Touchpad movement (in touch units) below which a touch is still considered a tap.
const TAP_MOVE_LIMIT: f32 = 10.0;
/// Maximum touch duration for a tap.
const TAP_MAX_DURATION_SEC: f64 = 0.35;
/// Midpoint of the touchpad's 0..=1919 x range.
const TOUCHPAD_MIDPOINT_X: i32 = 960;

/// Events produced by the mapper for the platform output layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MapperEvent {
    KeyDown {
        key: String,
        modifiers: Vec<String>,
    },
    KeyUp {
        key: String,
        modifiers: Vec<String>,
    },
    MouseMove {
        dx: i32,
        dy: i32,
    },
    MouseDown {
        button: MouseButton,
    },
    MouseUp {
        button: MouseButton,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    MediaKey {
        key: MediaKey,
    },
    ToggleDesktop,
    ToggleMic,
    Haptic(HapticCue),
}

/// Result of one [`InputMapper::update`] tick.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MapperOutput {
    pub events: Vec<MapperEvent>,
    /// True while a held binding with `open_mic` (for example L2 as Fn) is active.
    pub binding_mic_hold: bool,
    /// Latched microphone toggle state (Mute's ToggleMic or a tap/double-tap `open_mic`
    /// binding). `ToggleMic` events mirror changes of this state.
    pub binding_mic_toggle: bool,
    /// Whether desktop control is currently enabled.
    pub desktop_enabled: bool,
}

/// Active application-switcher gesture (public, read-only view via
/// [`InputMapper::app_switcher`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSwitcherState {
    /// Input held down to keep `Cmd` pressed (for example L1).
    pub hold_input: InputId,
    /// Input whose press edge steps to the next app (for example R1).
    pub step_input: InputId,
    /// Haptic cue played when the switcher was entered.
    pub haptic: HapticCue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GroupKey {
    input: InputId,
    threshold_bits: Option<u32>,
}

#[derive(Debug, Clone)]
struct GroupPlan {
    key: GroupKey,
    input: InputId,
    threshold: Option<f32>,
    taps: Vec<usize>,
    holds: Vec<usize>,
    doubles: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
struct ChordPlan {
    binding_index: usize,
    primary: InputId,
    primary_threshold: f32,
    partner: InputId,
    partner_threshold: f32,
}

struct GroupContext<'a> {
    bindings: &'a [Binding],
    state: &'a InputState,
    chord_active_inputs: &'a HashSet<InputId>,
    /// True on any tick where the application switcher was active or is active: all ordinary
    /// (non-`ToggleDesktop`) mappings are masked for the whole tick.
    switcher_active: bool,
    now: f64,
}

#[derive(Debug, Clone, Default)]
struct GroupState {
    /// Analog hysteresis / digital state from the previous tick.
    raw_pressed: bool,
    /// Gesture-visible pressed state (after chord suppression).
    pressed: bool,
    /// Set while a chord owns this input; cleared once the physical input is released.
    suppressed: bool,
    pressed_at: f64,
    hold_fired: bool,
    double_active: bool,
    /// Bindings currently activated (pressed=true) that must be released together.
    active_single: Vec<usize>,
    waiting_double: bool,
    last_release_at: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct ChordState {
    primary_pressed: bool,
    partner_pressed: bool,
    /// Previous tick's physical state of `partner`, before any D-pad axis lock masking.
    /// Ordered chords fire on the partner's rising edge while the primary is held; a partner
    /// that was already down before the primary never triggers the chord.
    prev_partner: bool,
    active: bool,
}

/// Single-axis lock state for D-pad partners inside a chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ChordDpadLock {
    /// No D-pad direction is down.
    #[default]
    Idle,
    /// One axis owns the chord until the whole D-pad is released.
    Locked(InputId),
    /// A diagonal start or leaving the locked axis; only a full D-pad release re-arms it.
    Blocked,
}

#[derive(Debug, Clone, Default)]
struct TouchState {
    active: bool,
    contact_id: u8,
    last_x: i32,
    last_y: i32,
    start_x: i32,
    started_at: f64,
    moved: f32,
    buffered_x: f32,
    buffered_y: f32,
    emitting_move: bool,
}

type KeyCombo = (String, Vec<String>);

/// The input mapper state machine.
#[derive(Debug, Clone)]
pub struct InputMapper {
    desktop_enabled: bool,
    /// Time an input must be held before a competing Tap/DoubleTap yields to Hold.
    pub hold_threshold_sec: f64,
    /// Window in which a second press becomes a DoubleTap.
    pub double_tap_window_sec: f64,
    now_sec: f64,
    groups: HashMap<GroupKey, GroupState>,
    chords: HashMap<usize, ChordState>,
    /// Single-axis lock for D-pad partners inside a chord: a diagonal start or leaving the
    /// locked axis blocks D-pad chords until the whole D-pad is released.
    chord_dpad_lock: ChordDpadLock,
    last_bindings: Option<Vec<Binding>>,
    app_switcher: Option<AppSwitcherState>,
    /// Previous physical state of every input tracked by the application switcher.
    switcher_raw: HashMap<InputId, bool>,
    held_keys: HashMap<KeyCombo, usize>,
    held_mouse: HashMap<MouseButton, usize>,
    mic_hold_count: usize,
    mic_toggle: bool,
    touch: TouchState,
    pointer_accum_x: f32,
    pointer_accum_y: f32,
    scroll_accum_x: f32,
    scroll_accum_y: f32,
}

impl Default for InputMapper {
    fn default() -> Self {
        Self::new()
    }
}

impl InputMapper {
    /// New mapper with desktop control enabled and default gesture timings.
    pub fn new() -> Self {
        Self {
            desktop_enabled: true,
            hold_threshold_sec: DEFAULT_HOLD_THRESHOLD_SEC,
            double_tap_window_sec: DEFAULT_DOUBLE_TAP_WINDOW_SEC,
            now_sec: 0.0,
            groups: HashMap::new(),
            chords: HashMap::new(),
            chord_dpad_lock: ChordDpadLock::Idle,
            last_bindings: None,
            app_switcher: None,
            switcher_raw: HashMap::new(),
            held_keys: HashMap::new(),
            held_mouse: HashMap::new(),
            mic_hold_count: 0,
            mic_toggle: false,
            touch: TouchState::default(),
            pointer_accum_x: 0.0,
            pointer_accum_y: 0.0,
            scroll_accum_x: 0.0,
            scroll_accum_y: 0.0,
        }
    }

    /// New mapper with an initial desktop-control state (false = paused).
    pub fn with_desktop_enabled(desktop_enabled: bool) -> Self {
        Self {
            desktop_enabled,
            ..Self::new()
        }
    }

    /// Override the hold threshold and double-tap window (seconds).
    pub fn with_timings(mut self, hold_threshold_sec: f64, double_tap_window_sec: f64) -> Self {
        self.hold_threshold_sec = if hold_threshold_sec.is_finite() {
            hold_threshold_sec.max(0.0)
        } else {
            DEFAULT_HOLD_THRESHOLD_SEC
        };
        self.double_tap_window_sec = if double_tap_window_sec.is_finite() {
            double_tap_window_sec.max(0.0)
        } else {
            DEFAULT_DOUBLE_TAP_WINDOW_SEC
        };
        self
    }

    pub fn desktop_enabled(&self) -> bool {
        self.desktop_enabled
    }

    /// Accumulated mapper time in seconds (advanced by `dt_sec` on every update).
    pub fn now_sec(&self) -> f64 {
        self.now_sec
    }

    /// The active application-switcher gesture, if any.
    pub fn app_switcher(&self) -> Option<&AppSwitcherState> {
        self.app_switcher.as_ref()
    }

    /// Whether the transient application switcher is currently open.
    pub fn is_app_switching(&self) -> bool {
        self.app_switcher.is_some()
    }

    /// Partners of every chord on `primary` that is firing right now, in binding order.
    pub fn active_chord_partners(&self, primary: InputId) -> Vec<InputId> {
        let Some(bindings) = self.last_bindings.as_deref() else {
            return Vec::new();
        };
        let mut partners = Vec::new();
        for (index, binding) in bindings.iter().enumerate() {
            if binding.gesture != GestureKind::Chord || matches!(binding.action, Action::None) {
                continue;
            }
            let Some(partner) = binding.chord_with.filter(|_| binding.input == primary) else {
                continue;
            };
            if partner == primary {
                continue;
            }
            if self.chords.get(&index).is_some_and(|chord| chord.active)
                && !partners.contains(&partner)
            {
                partners.push(partner);
            }
        }
        partners
    }

    /// Enable or disable desktop control. Disabling releases every held key, mouse button
    /// and microphone hold/toggle, returning the release events. Enabling returns no events.
    pub fn set_desktop_enabled(&mut self, enabled: bool) -> Vec<MapperEvent> {
        if self.desktop_enabled == enabled {
            return Vec::new();
        }
        self.desktop_enabled = enabled;
        if enabled {
            Vec::new()
        } else {
            let events = self.release_held_outputs();
            self.reset_runtime_state();
            events
        }
    }

    /// Release every held key and mouse button, clear microphone latches and reset gesture
    /// state. Use when the controller disconnects, when switching profiles, or when the app
    /// loses ownership. The returned events must be applied by the platform layer.
    ///
    /// `desktop_enabled` is not changed.
    pub fn release_all(&mut self) -> Vec<MapperEvent> {
        let events = self.release_held_outputs();
        self.reset_runtime_state();
        events
    }

    /// Clear the latched binding microphone toggle (`binding_mic_toggle`) without touching
    /// held keys, the hold flag (`binding_mic_hold`), desktop control or any running gesture.
    ///
    /// Use this when the microphone is closed outside the pad (UI button, tray menu or a
    /// manual close) so the internal latch stays in sync and the next `ToggleMic` binding
    /// starts from off again. It emits no events and is idempotent.
    pub fn clear_mic_toggle(&mut self) {
        self.mic_toggle = false;
    }

    fn reset_runtime_state(&mut self) {
        self.groups.clear();
        self.chords.clear();
        self.chord_dpad_lock = ChordDpadLock::Idle;
        self.app_switcher = None;
        self.switcher_raw.clear();
        self.touch = TouchState::default();
        self.pointer_accum_x = 0.0;
        self.pointer_accum_y = 0.0;
        self.scroll_accum_x = 0.0;
        self.scroll_accum_y = 0.0;
        self.mic_hold_count = 0;
        self.mic_toggle = false;
    }

    fn release_held_outputs(&mut self) -> Vec<MapperEvent> {
        let mut events = Vec::new();
        // Safety net: if the application switcher is active it must always emit KeyUp(Cmd),
        // even if its Cmd entry was somehow missing from the held-key table.
        let switcher_cmd = ("Cmd".to_string(), Vec::new());
        if self.app_switcher.is_some() && !self.held_keys.contains_key(&switcher_cmd) {
            events.push(MapperEvent::KeyUp {
                key: "Cmd".into(),
                modifiers: Vec::new(),
            });
        }
        let mut keys: Vec<(KeyCombo, usize)> = self.held_keys.drain().collect();
        keys.sort_by(|a, b| a.0.cmp(&b.0));
        for ((key, modifiers), _) in keys {
            events.push(MapperEvent::KeyUp { key, modifiers });
        }
        let mut buttons: Vec<(MouseButton, usize)> = self.held_mouse.drain().collect();
        buttons.sort_by_key(|(button, _)| match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
            MouseButton::Back => 3,
            MouseButton::Forward => 4,
        });
        for (button, _) in buttons {
            events.push(MapperEvent::MouseUp { button });
        }
        self.mic_hold_count = 0;
        self.mic_toggle = false;
        self.app_switcher = None;
        events
    }

    fn switcher_input_active(&self, input: InputId, state: &InputState, threshold: f32) -> bool {
        if input.is_touchpad_zone() {
            return false;
        }
        if input.is_trigger() {
            let previous = self.switcher_raw.get(&input).copied().unwrap_or(false);
            hysteresis(previous, analog_value(input, state), threshold)
        } else {
            digital_active(input, state)
        }
    }

    /// Emit `KeyDown("Cmd")` for the switcher (tracked in `held_keys` so every release path
    /// emits a matching `KeyUp("Cmd")`).
    fn press_switcher_cmd(&mut self, events: &mut Vec<MapperEvent>) {
        let combo = ("Cmd".to_string(), Vec::new());
        let count = self.held_keys.entry(combo).or_insert(0);
        *count += 1;
        events.push(MapperEvent::KeyDown {
            key: "Cmd".into(),
            modifiers: Vec::new(),
        });
    }

    /// Release the switcher's `Cmd` contribution and clear the active switcher state. Emits
    /// `KeyUp("Cmd")` when this was the last holder of `Cmd`.
    fn release_switcher_cmd(&mut self, events: &mut Vec<MapperEvent>) {
        let combo = ("Cmd".to_string(), Vec::new());
        if let Some(count) = self.held_keys.get_mut(&combo) {
            if *count > 0 {
                *count -= 1;
                if *count == 0 {
                    self.held_keys.remove(&combo);
                    events.push(MapperEvent::KeyUp {
                        key: "Cmd".into(),
                        modifiers: Vec::new(),
                    });
                }
            }
        }
        self.app_switcher = None;
    }

    /// Advance the transient application-switcher state machine for one tick. Returns
    /// whether the switcher was active when the tick started.
    fn step_app_switcher(
        &mut self,
        state: &InputState,
        bindings: &[Binding],
        profile_changed: bool,
        events: &mut Vec<MapperEvent>,
    ) -> bool {
        fn track(tracked: &mut Vec<(InputId, f32)>, input: InputId, threshold: f32) {
            if !tracked.iter().any(|(existing, _)| *existing == input) {
                tracked.push((input, threshold));
            }
        }

        let was_active = self.app_switcher.is_some();

        // Inputs we need edges/levels for this tick: every AppSwitcher binding's hold and step
        // keys, plus the fixed step/cancel keys while a switcher binding exists or is active.
        let mut tracked: Vec<(InputId, f32)> = Vec::new();
        let mut has_switcher_binding = false;
        for binding in bindings {
            if binding.action.is_app_switcher() {
                has_switcher_binding = true;
                let (hold, step) = app_switcher_inputs(binding);
                let hold_threshold = effective_binding_threshold(binding);
                track(&mut tracked, hold, hold_threshold);
                let step_threshold = if step == binding.input {
                    hold_threshold
                } else {
                    input_threshold(step, bindings)
                };
                track(&mut tracked, step, step_threshold);
            }
        }
        if let Some(active) = &self.app_switcher {
            track(&mut tracked, active.hold_input, DEFAULT_TRIGGER_THRESHOLD);
            track(&mut tracked, active.step_input, DEFAULT_TRIGGER_THRESHOLD);
        }
        if has_switcher_binding || was_active {
            for input in [InputId::DpadRight, InputId::DpadLeft, InputId::Square, InputId::Circle] {
                track(&mut tracked, input, DEFAULT_TRIGGER_THRESHOLD);
            }
        }
        if tracked.is_empty() {
            return was_active;
        }

        // Physical state this tick (analog triggers use the previous raw state for hysteresis).
        let mut active_map: HashMap<InputId, bool> = HashMap::new();
        for (input, threshold) in &tracked {
            active_map.insert(*input, self.switcher_input_active(*input, state, *threshold));
        }
        let raw_prev = self.switcher_raw.clone();
        let is_down = |input: InputId| active_map.get(&input).copied().unwrap_or(false);
        let is_edge = |input: InputId| {
            active_map.get(&input).copied().unwrap_or(false)
                && !raw_prev.get(&input).copied().unwrap_or(false)
        };

        // Safety: never stay active after desktop control went off or the profile changed.
        if self.app_switcher.is_some() && (!self.desktop_enabled || profile_changed) {
            self.release_switcher_cmd(events);
        }

        if self.desktop_enabled && !profile_changed {
            if let Some(active) = self.app_switcher.clone() {
                if !is_down(active.hold_input) {
                    // Hold key released: confirm the highlighted app.
                    self.release_switcher_cmd(events);
                } else if is_edge(InputId::Circle) {
                    // Cancel: close the switcher with Escape and let go of Cmd.
                    events.push(MapperEvent::KeyDown {
                        key: "Escape".into(),
                        modifiers: Vec::new(),
                    });
                    events.push(MapperEvent::KeyUp {
                        key: "Escape".into(),
                        modifiers: Vec::new(),
                    });
                    self.release_switcher_cmd(events);
                } else {
                    // Forward steps: the configured step key and D-pad right.
                    let mut forward_inputs = vec![active.step_input];
                    if !forward_inputs.contains(&InputId::DpadRight) {
                        forward_inputs.push(InputId::DpadRight);
                    }
                    for &input in &forward_inputs {
                        if is_edge(input) {
                            events.push(MapperEvent::KeyDown {
                                key: "Tab".into(),
                                modifiers: Vec::new(),
                            });
                            events.push(MapperEvent::KeyUp {
                                key: "Tab".into(),
                                modifiers: Vec::new(),
                            });
                            events.push(MapperEvent::Haptic(HapticCue::ScrollTick));
                        }
                    }
                    // Backward steps: D-pad left and Square. If a custom step key is one of
                    // these, it was already treated as a forward step above.
                    for input in [InputId::DpadLeft, InputId::Square] {
                        if forward_inputs.contains(&input) {
                            continue;
                        }
                        if is_edge(input) {
                            events.push(MapperEvent::KeyDown {
                                key: "Tab".into(),
                                modifiers: vec!["shift".into()],
                            });
                            events.push(MapperEvent::KeyUp {
                                key: "Tab".into(),
                                modifiers: vec!["shift".into()],
                            });
                            events.push(MapperEvent::Haptic(HapticCue::ScrollTick));
                        }
                    }
                }
            } else {
                // Not active: enter on a press edge of the step key while the hold key is down.
                for binding in bindings {
                    if !binding.action.is_app_switcher() {
                        continue;
                    }
                    let (hold, step) = app_switcher_inputs(binding);
                    let step_prev = raw_prev.get(&step).copied().unwrap_or(false);
                    if is_down(hold) && is_down(step) && !step_prev {
                        // Release everything else first (including step_input's own single
                        // binding output, if any) so nothing leaks into the switcher session.
                        let released = self.release_held_outputs();
                        events.extend(released);
                        self.touch = TouchState::default();
                        self.pointer_accum_x = 0.0;
                        self.pointer_accum_y = 0.0;
                        self.scroll_accum_x = 0.0;
                        self.scroll_accum_y = 0.0;
                        let haptic = binding.haptic.unwrap_or(HapticCue::ScrollTick);
                        self.press_switcher_cmd(events);
                        events.push(MapperEvent::KeyDown {
                            key: "Tab".into(),
                            modifiers: Vec::new(),
                        });
                        events.push(MapperEvent::KeyUp {
                            key: "Tab".into(),
                            modifiers: Vec::new(),
                        });
                        events.push(MapperEvent::Haptic(haptic));
                        self.app_switcher = Some(AppSwitcherState {
                            hold_input: hold,
                            step_input: step,
                            haptic,
                        });
                        break;
                    }
                }
            }
        }

        for (input, active) in &active_map {
            self.switcher_raw.insert(*input, *active);
        }
        was_active
    }

    /// Maintain the single-axis D-pad lock used by D-pad chord partners.
    ///
    /// The lock is acquired only when the D-pad starts from a single direction, and stays on
    /// that direction while it remains held. A diagonal start locks the D-pad out entirely;
    /// so does leaving the locked axis while another direction is still down. Only releasing
    /// every D-pad direction returns the lock to [`ChordDpadLock::Idle`].
    fn update_chord_dpad_lock(&mut self, state: &InputState) {
        let active_dpads: Vec<InputId> = [
            InputId::DpadUp,
            InputId::DpadDown,
            InputId::DpadLeft,
            InputId::DpadRight,
        ]
        .into_iter()
        .filter(|input| digital_active(*input, state))
        .collect();
        if active_dpads.is_empty() {
            self.chord_dpad_lock = ChordDpadLock::Idle;
            return;
        }
        self.chord_dpad_lock = match self.chord_dpad_lock {
            ChordDpadLock::Idle if active_dpads.len() == 1 => {
                ChordDpadLock::Locked(active_dpads[0])
            }
            ChordDpadLock::Idle => ChordDpadLock::Blocked,
            ChordDpadLock::Locked(direction) if active_dpads.contains(&direction) => {
                ChordDpadLock::Locked(direction)
            }
            ChordDpadLock::Locked(_) => ChordDpadLock::Blocked,
            ChordDpadLock::Blocked => ChordDpadLock::Blocked,
        };
    }

    /// Run one tick of the state machine.
    ///
    /// `dt_sec` advances gesture timers and integrates pointer/scroll movement; negative or
    /// non-finite values are treated as zero. Changing the profile's bindings automatically
    /// releases everything held under the previous bindings first.
    pub fn update(&mut self, state: &InputState, profile: &Profile, dt_sec: f32) -> MapperOutput {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            f64::from(dt_sec)
        } else {
            0.0
        };
        self.now_sec += dt;
        let now = self.now_sec;
        let mut events: Vec<MapperEvent> = Vec::new();

        // A different binding list means a profile switch: let go of everything first.
        let had_bindings = self.last_bindings.is_some();
        let bindings_changed = self.last_bindings.as_deref() != Some(profile.bindings.as_slice());
        if bindings_changed {
            let released = self.release_all();
            events.extend(released);
            self.last_bindings = Some(profile.bindings.clone());
        }
        // Only an actual switch of an already-installed profile suppresses a fresh switcher
        // trigger; the very first tick of a new mapper may enter immediately.
        let profile_switched = had_bindings && bindings_changed;
        let bindings = &profile.bindings;
        let desktop_at_start = self.desktop_enabled;

        // The D-pad lock is physical and must be current before chords are evaluated (and
        // before the switcher can own D-pad step keys).
        self.update_chord_dpad_lock(state);

        // The application switcher is a transient modal layer: advance it first so its
        // chord inputs and step keys can be masked from the normal gesture engine this tick.
        let switcher_was_active = self.step_app_switcher(state, bindings, profile_switched, &mut events);
        let mut switcher_blocking = switcher_was_active || self.app_switcher.is_some();
        // Safety net: if desktop control is off, an active switcher must be cancelled.
        if !self.desktop_enabled && self.app_switcher.is_some() {
            self.release_switcher_cmd(&mut events);
        }
        switcher_blocking |= self.app_switcher.is_some();

        // Touchpad and stick are only active while desktop control is on. If a ToggleDesktop
        // binding turns it on/off during this tick, the change takes effect next tick. While
        // the application switcher is open (or on the tick it closes) they stay still.
        let (touch_dx, touch_dy, synthetic_taps) = if desktop_at_start && !switcher_blocking {
            self.process_touchpad(state, &profile.touchpad, now)
        } else {
            (0.0, 0.0, Vec::new())
        };
        let (stick_dx, stick_dy, scroll_dx, scroll_dy) = if desktop_at_start && !switcher_blocking {
            stick_motion(state, &profile.stick_mouse, dt as f32)
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

        // Build this tick's binding plans and restore persisted gesture states.
        let (plans, chord_plans) = build_plans(bindings);
        let mut old_groups = std::mem::take(&mut self.groups);
        let mut states: Vec<GroupState> = plans
            .iter()
            .map(|plan| old_groups.remove(&plan.key).unwrap_or_default())
            .collect();
        drop(old_groups);
        let old_chords = std::mem::take(&mut self.chords);
        let mut chord_states: Vec<ChordState> = chord_plans
            .iter()
            .map(|plan| old_chords.get(&plan.binding_index).copied().unwrap_or_default())
            .collect();

        // Update chord hysteresis and find active/transitioning chords.
        let mut chord_changes: Vec<(usize, bool)> = Vec::new();
        let mut chord_active_inputs: HashSet<InputId> = HashSet::new();
        for (index, plan) in chord_plans.iter().enumerate() {
            let cs = &mut chord_states[index];
            let was_active = cs.active;
            let partner_preheld = cs.prev_partner;
            let primary = if plan.primary.is_trigger() {
                let value = analog_value(plan.primary, state);
                let next = hysteresis(cs.primary_pressed, value, plan.primary_threshold);
                cs.primary_pressed = next;
                next
            } else {
                digital_active(plan.primary, state)
            };
            let partner = if plan.partner.is_trigger() {
                let value = analog_value(plan.partner, state);
                let next = hysteresis(cs.partner_pressed, value, plan.partner_threshold);
                cs.partner_pressed = next;
                next
            } else {
                digital_active(plan.partner, state)
            };
            let is_dpad_partner = plan.partner.is_dpad();
            let partner_eff = partner
                && (!is_dpad_partner
                    || self.chord_dpad_lock == ChordDpadLock::Locked(plan.partner));
            let both = primary && partner_eff;
            let allow_during_switcher = bindings
                .get(plan.binding_index)
                .is_some_and(|binding| binding.action.is_toggle_desktop());
            let masked =
                !allow_during_switcher && (switcher_blocking || !self.desktop_enabled);
            // Always remember the raw physical partner state, even while masked, so no stale
            // rising edge survives a modal session or a desktop-control pause.
            cs.prev_partner = partner;
            if masked {
                // Ordinary chords only track physical inputs while the switcher is open or
                // desktop control is paused. They never become active, so a later release
                // cannot emit an unmatched deactivation (for example releasing another
                // binding's held Fn or mic hold).
                cs.active = false;
                if is_dpad_partner && primary && partner && !partner_preheld {
                    chord_active_inputs.insert(plan.partner);
                }
                continue;
            }
            // Ordered activation: a chord starts on the partner's rising edge while the
            // primary is down (or when both arrive on the same tick), and sustains only while
            // both remain down. A pre-held partner never starts the chord.
            let active = if was_active {
                both
            } else {
                both && !partner_preheld
            };
            cs.active = active;
            if active {
                chord_active_inputs.insert(plan.primary);
                chord_active_inputs.insert(plan.partner);
            } else if is_dpad_partner && primary && partner && !partner_preheld {
                // A D-pad direction held together with the chord's primary is owned by the
                // chord layer even when the axis lock (or a diagonal start) masks its trigger.
                // Suppressing it here stops ArrowUp/Down/Left/Right leaking to the base layer.
                chord_active_inputs.insert(plan.partner);
            }
            if active && !was_active {
                chord_changes.push((index, true));
            } else if !active && was_active {
                chord_changes.push((index, false));
            }
        }
        // Release old chords before pressing new ones in the same tick.
        chord_changes.sort_by_key(|(_, pressed)| *pressed);

        // Single-input gesture groups (chord-owned inputs are suppressed).
        let context = GroupContext {
            bindings,
            state,
            chord_active_inputs: &chord_active_inputs,
            switcher_active: switcher_blocking,
            now,
        };
        for (plan, group) in plans.iter().zip(states.iter_mut()) {
            self.process_group(plan, group, &context, &mut events);
        }

        // Synthetic tap clicks from the touchpad go through the same gesture groups.
        for tap_input in synthetic_taps {
            for (plan, group) in plans.iter().zip(states.iter_mut()) {
                if plan.input != tap_input {
                    continue;
                }
                if group.suppressed || chord_active_inputs.contains(&plan.input) {
                    continue;
                }
                self.on_group_press(plan, group, bindings, now, &mut events);
                self.on_group_release(plan, group, bindings, now, &mut events);
            }
        }

        // Chord bindings fire after their participant single gestures have been released.
        for (index, pressed) in chord_changes {
            let plan = &chord_plans[index];
            if let Some(binding) = bindings.get(plan.binding_index) {
                self.activate_binding(binding, pressed, &mut events);
            }
        }

        // Safety net after any ToggleDesktop (button or chord) ran: an active switcher must
        // never survive with Cmd still held.
        if !self.desktop_enabled && self.app_switcher.is_some() {
            self.release_switcher_cmd(&mut events);
        }

        // If a ToggleDesktop binding switched desktop control off during this tick, drop
        // every non-ToggleDesktop group's stale gesture state and every non-ToggleDesktop
        // chord's active flag before persisting them. Keeping raw_pressed (and blocking the
        // group until its physical input is released) stops a key that is still held from
        // firing an action when desktop control is restored; clearing chord `active` prevents
        // a later release from firing an unmatched deactivation.
        if desktop_at_start && !self.desktop_enabled {
            for (plan, group) in plans.iter().zip(states.iter_mut()) {
                if group_has_toggle_desktop(plan, bindings) {
                    continue;
                }
                group.active_single.clear();
                group.hold_fired = false;
                group.double_active = false;
                group.waiting_double = false;
                group.suppressed = group.raw_pressed;
            }
            for (plan, chord_state) in chord_plans.iter().zip(chord_states.iter_mut()) {
                let allow_during_switcher = bindings
                    .get(plan.binding_index)
                    .is_some_and(|binding| binding.action.is_toggle_desktop());
                if !allow_during_switcher {
                    chord_state.active = false;
                }
            }
        }

        // Persist states for the next tick.
        for (plan, group) in plans.iter().zip(states) {
            self.groups.insert(plan.key, group);
        }
        for (plan, chord_state) in chord_plans.iter().zip(chord_states) {
            self.chords.insert(plan.binding_index, chord_state);
        }

        // Integrate pointer and scroll with sub-pixel remainders (frozen while switching).
        if self.desktop_enabled && !switcher_blocking {
            self.pointer_accum_x += stick_dx + touch_dx;
            self.pointer_accum_y += stick_dy + touch_dy;
            let emit_x = self.pointer_accum_x.trunc();
            let emit_y = self.pointer_accum_y.trunc();
            if emit_x != 0.0 || emit_y != 0.0 {
                self.pointer_accum_x -= emit_x;
                self.pointer_accum_y -= emit_y;
                events.push(MapperEvent::MouseMove {
                    dx: emit_x as i32,
                    dy: emit_y as i32,
                });
            }
            self.scroll_accum_x += scroll_dx;
            self.scroll_accum_y += scroll_dy;
            let scroll_x = self.scroll_accum_x.trunc();
            let scroll_y = self.scroll_accum_y.trunc();
            if scroll_x != 0.0 || scroll_y != 0.0 {
                self.scroll_accum_x -= scroll_x;
                self.scroll_accum_y -= scroll_y;
                events.push(MapperEvent::Scroll {
                    dx: scroll_x as i32,
                    dy: scroll_y as i32,
                });
            }
        }

        MapperOutput {
            events,
            binding_mic_hold: self.mic_hold_count > 0,
            binding_mic_toggle: self.mic_toggle,
            desktop_enabled: self.desktop_enabled,
        }
    }

    /// Alias for [`InputMapper::update`].
    pub fn process(&mut self, state: &InputState, profile: &Profile, dt_sec: f32) -> MapperOutput {
        self.update(state, profile, dt_sec)
    }

    fn process_touchpad(&mut self, state: &InputState, cfg: &TouchpadConfig, now: f64) -> (f32, f32, Vec<InputId>) {
        if !cfg.enabled {
            self.touch = TouchState::default();
            return (0.0, 0.0, Vec::new());
        }
        let first: TouchPoint = state.touch[0];
        let second: TouchPoint = state.touch[1];
        let single = first.active && !second.active;
        let mut dx = 0.0f32;
        let mut dy = 0.0f32;
        let mut taps = Vec::new();

        if single {
            let x = i32::from(first.x);
            let y = i32::from(first.y);
            if !self.touch.active || self.touch.contact_id != first.id {
                self.touch = TouchState {
                    active: true,
                    contact_id: first.id,
                    last_x: x,
                    last_y: y,
                    start_x: x,
                    started_at: now,
                    ..TouchState::default()
                };
            } else {
                let delta_x = (x - self.touch.last_x) as f32;
                let delta_y = (y - self.touch.last_y) as f32;
                if delta_x != 0.0 || delta_y != 0.0 {
                    self.touch.last_x = x;
                    self.touch.last_y = y;
                    self.touch.moved += delta_x.abs() + delta_y.abs();
                    if self.touch.emitting_move || self.touch.moved > TAP_MOVE_LIMIT {
                        self.touch.emitting_move = true;
                        let total_x = self.touch.buffered_x + delta_x;
                        let total_y = self.touch.buffered_y + delta_y;
                        self.touch.buffered_x = 0.0;
                        self.touch.buffered_y = 0.0;
                        let sensitivity = if cfg.sensitivity.is_finite() {
                            cfg.sensitivity.max(0.0)
                        } else {
                            1.0
                        };
                        dx = total_x * sensitivity;
                        dy = total_y * sensitivity;
                    } else {
                        self.touch.buffered_x += delta_x;
                        self.touch.buffered_y += delta_y;
                    }
                }
            }
        } else if self.touch.active {
            // Lifting or adding a second finger ends the tracked single-finger touch.
            let clean_lift = !first.active && !second.active;
            let touch = std::mem::take(&mut self.touch);
            if clean_lift && touch.moved <= TAP_MOVE_LIMIT && now - touch.started_at <= TAP_MAX_DURATION_SEC {
                let zone = if !cfg.split_click || touch.start_x < TOUCHPAD_MIDPOINT_X {
                    InputId::TouchpadLeft
                } else {
                    InputId::TouchpadRight
                };
                taps.push(zone);
            }
        }
        (dx, dy, taps)
    }

    fn raw_pressed(&self, plan: &GroupPlan, group: &GroupState, state: &InputState) -> bool {
        if plan.input.is_touchpad_zone() {
            return false;
        }
        if plan.input.is_trigger() {
            let value = analog_value(plan.input, state);
            let threshold = plan.threshold.unwrap_or(DEFAULT_TRIGGER_THRESHOLD);
            return hysteresis(group.raw_pressed, value, threshold);
        }
        digital_active(plan.input, state)
    }

    fn process_group(
        &mut self,
        plan: &GroupPlan,
        group: &mut GroupState,
        context: &GroupContext<'_>,
        events: &mut Vec<MapperEvent>,
    ) {
        let bindings = context.bindings;
        let now = context.now;
        let raw = self.raw_pressed(plan, group, context.state);
        group.raw_pressed = raw;

        let chord_blocks = context.chord_active_inputs.contains(&plan.input);
        if chord_blocks || group.suppressed {
            if group.pressed || !group.active_single.is_empty() {
                self.release_group_active(group, bindings, events);
            }
            group.pressed = false;
            group.hold_fired = false;
            group.double_active = false;
            group.waiting_double = false;
            group.suppressed = chord_blocks || raw;
            return;
        }

        // While desktop control is off or the application switcher is open, groups that
        // cannot toggle desktop control are dormant: track the physical state only and
        // release anything held, requiring a fresh press afterwards (no stale holds, taps,
        // double taps or step-key single bindings fire across the pause/switcher session).
        if (context.switcher_active || !self.desktop_enabled) && !group_has_toggle_desktop(plan, bindings) {
            if group.pressed || !group.active_single.is_empty() {
                self.release_group_active(group, bindings, events);
            }
            group.pressed = false;
            group.hold_fired = false;
            group.double_active = false;
            group.waiting_double = false;
            group.suppressed = raw;
            return;
        }

        if !group.pressed && raw {
            self.on_group_press(plan, group, bindings, now, events);
        } else if group.pressed && !raw {
            self.on_group_release(plan, group, bindings, now, events);
        }

        // Hold detection when competing with Tap/DoubleTap on the same input.
        if group.pressed
            && !group.hold_fired
            && !group.double_active
            && !plan.holds.is_empty()
            && (!plan.taps.is_empty() || !plan.doubles.is_empty())
            && now - group.pressed_at >= self.hold_threshold_sec
        {
            group.hold_fired = true;
            group.waiting_double = false;
            group.active_single = plan.holds.clone();
            for &index in &plan.holds {
                if let Some(binding) = bindings.get(index) {
                    self.activate_binding(binding, true, events);
                }
            }
        }

        // A first tap that never got a second press becomes a Tap when the window closes.
        if group.waiting_double && !group.pressed && now - group.last_release_at >= self.double_tap_window_sec {
            group.waiting_double = false;
            if !group.double_active && !plan.taps.is_empty() {
                for &index in &plan.taps {
                    if let Some(binding) = bindings.get(index) {
                        self.activate_binding(binding, true, events);
                    }
                }
                for &index in &plan.taps {
                    if let Some(binding) = bindings.get(index) {
                        self.activate_binding(binding, false, events);
                    }
                }
            }
        }
    }

    fn on_group_press(
        &mut self,
        plan: &GroupPlan,
        group: &mut GroupState,
        bindings: &[Binding],
        now: f64,
        events: &mut Vec<MapperEvent>,
    ) {
        let waited = group.waiting_double;
        let within_window = waited && now - group.last_release_at <= self.double_tap_window_sec;
        // If the previous first tap's window already expired before this press arrived,
        // deliver that Tap now (the timeout tick was skipped by a coarse update step).
        if waited && !within_window && !plan.taps.is_empty() {
            for &index in &plan.taps {
                if let Some(binding) = bindings.get(index) {
                    self.activate_binding(binding, true, events);
                }
            }
            for &index in &plan.taps {
                if let Some(binding) = bindings.get(index) {
                    self.activate_binding(binding, false, events);
                }
            }
        }
        let is_double = waited && within_window && !plan.doubles.is_empty();

        group.pressed = true;
        group.pressed_at = now;
        group.hold_fired = false;
        group.double_active = false;
        group.waiting_double = false;
        if !group.active_single.is_empty() {
            self.release_group_active(group, bindings, events);
        }

        if is_double {
            group.double_active = true;
            group.active_single = plan.doubles.clone();
            for &index in &plan.doubles {
                if let Some(binding) = bindings.get(index) {
                    self.activate_binding(binding, true, events);
                }
            }
            return;
        }

        if !plan.holds.is_empty() {
            // With a competing Tap/DoubleTap the hold waits for the threshold; with only
            // Hold bindings it starts immediately on the press edge (zero delay).
            if plan.taps.is_empty() && plan.doubles.is_empty() {
                group.hold_fired = true;
                group.active_single = plan.holds.clone();
                for &index in &plan.holds {
                    if let Some(binding) = bindings.get(index) {
                        self.activate_binding(binding, true, events);
                    }
                }
            }
        } else if !plan.taps.is_empty() && plan.doubles.is_empty() {
            group.active_single = plan.taps.clone();
            for &index in &plan.taps {
                if let Some(binding) = bindings.get(index) {
                    self.activate_binding(binding, true, events);
                }
            }
        }
        // Taps + DoubleTap (or DoubleTap alone): wait for a second press or the window.
    }

    fn on_group_release(
        &mut self,
        plan: &GroupPlan,
        group: &mut GroupState,
        bindings: &[Binding],
        now: f64,
        events: &mut Vec<MapperEvent>,
    ) {
        group.pressed = false;
        if group.hold_fired {
            group.hold_fired = false;
            self.release_group_active(group, bindings, events);
        } else if group.double_active {
            group.double_active = false;
            self.release_group_active(group, bindings, events);
        } else if !group.active_single.is_empty() {
            self.release_group_active(group, bindings, events);
        } else if !plan.doubles.is_empty() {
            // First quick press: wait for the double-tap window before deciding.
            group.waiting_double = true;
            group.last_release_at = now;
        } else if !plan.taps.is_empty() {
            // Hold + Tap with no DoubleTap: a quick release is a tap.
            for &index in &plan.taps {
                if let Some(binding) = bindings.get(index) {
                    self.activate_binding(binding, true, events);
                }
            }
            for &index in &plan.taps {
                if let Some(binding) = bindings.get(index) {
                    self.activate_binding(binding, false, events);
                }
            }
        }
    }

    fn release_group_active(
        &mut self,
        group: &mut GroupState,
        bindings: &[Binding],
        events: &mut Vec<MapperEvent>,
    ) {
        let active = std::mem::take(&mut group.active_single);
        for index in active {
            if let Some(binding) = bindings.get(index) {
                self.activate_binding(binding, false, events);
            }
        }
    }

    fn activate_binding(&mut self, binding: &Binding, pressed: bool, events: &mut Vec<MapperEvent>) {
        let action = &binding.action;
        let allowed = self.desktop_enabled || action.is_toggle_desktop();
        if pressed && !allowed {
            return;
        }

        if pressed {
            if let Some(cue) = binding.haptic {
                events.push(MapperEvent::Haptic(cue));
            }
            let action_toggles_mic = matches!(action, Action::ToggleMic);
            if binding.open_mic && !action_toggles_mic {
                if matches!(binding.gesture, GestureKind::Hold | GestureKind::Chord) {
                    self.mic_hold_count += 1;
                } else {
                    self.mic_toggle = !self.mic_toggle;
                    events.push(MapperEvent::ToggleMic);
                }
            }
            match action {
                Action::KeyTap { key, modifiers } => {
                    let key = normalize_key_name(key);
                    if key.is_empty() {
                        return;
                    }
                    let modifiers = normalize_modifiers(modifiers);
                    events.push(MapperEvent::KeyDown {
                        key: key.clone(),
                        modifiers: modifiers.clone(),
                    });
                    events.push(MapperEvent::KeyUp { key, modifiers });
                }
                Action::KeyHold { key, modifiers } => {
                    let key = normalize_key_name(key);
                    if key.is_empty() {
                        return;
                    }
                    let modifiers = normalize_modifiers(modifiers);
                    let combo = (key.clone(), modifiers.clone());
                    let count = self.held_keys.entry(combo).or_insert(0);
                    if *count == 0 {
                        events.push(MapperEvent::KeyDown { key, modifiers });
                    }
                    *count += 1;
                }
                Action::MouseClick { button } => {
                    events.push(MapperEvent::MouseDown { button: *button });
                    events.push(MapperEvent::MouseUp { button: *button });
                }
                Action::MouseHold { button } => {
                    let count = self.held_mouse.entry(*button).or_insert(0);
                    if *count == 0 {
                        events.push(MapperEvent::MouseDown { button: *button });
                    }
                    *count += 1;
                }
                Action::Media { key } => events.push(MapperEvent::MediaKey { key: *key }),
                Action::AppSwitcher => {}
                Action::ToggleMic => {
                    self.mic_toggle = !self.mic_toggle;
                    events.push(MapperEvent::ToggleMic);
                }
                Action::ToggleDesktop => {
                    if self.desktop_enabled {
                        self.desktop_enabled = false;
                        events.push(MapperEvent::ToggleDesktop);
                        let released = self.release_held_outputs();
                        events.extend(released);
                        self.touch = TouchState::default();
                        self.pointer_accum_x = 0.0;
                        self.pointer_accum_y = 0.0;
                        self.scroll_accum_x = 0.0;
                        self.scroll_accum_y = 0.0;
                    } else {
                        self.desktop_enabled = true;
                        events.push(MapperEvent::ToggleDesktop);
                    }
                }
                Action::None => {}
            }
        } else {
            if binding.open_mic
                && !matches!(action, Action::ToggleMic)
                && matches!(binding.gesture, GestureKind::Hold | GestureKind::Chord)
            {
                self.mic_hold_count = self.mic_hold_count.saturating_sub(1);
            }
            match action {
                Action::KeyHold { key, modifiers } => {
                    let key = normalize_key_name(key);
                    if key.is_empty() {
                        return;
                    }
                    let modifiers = normalize_modifiers(modifiers);
                    let combo = (key.clone(), modifiers.clone());
                    if let Some(count) = self.held_keys.get_mut(&combo) {
                        if *count > 0 {
                            *count -= 1;
                            if *count == 0 {
                                self.held_keys.remove(&combo);
                                events.push(MapperEvent::KeyUp { key, modifiers });
                            }
                        }
                    }
                }
                Action::MouseHold { button } => {
                    if let Some(count) = self.held_mouse.get_mut(button) {
                        if *count > 0 {
                            *count -= 1;
                            if *count == 0 {
                                self.held_mouse.remove(button);
                                events.push(MapperEvent::MouseUp { button: *button });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn clamp_threshold(threshold: f32) -> f32 {
    if threshold.is_finite() {
        threshold.clamp(MIN_TRIGGER_RELEASE, 1.0)
    } else {
        DEFAULT_TRIGGER_THRESHOLD
    }
}

fn effective_binding_threshold(binding: &Binding) -> f32 {
    binding
        .trigger_threshold
        .map(clamp_threshold)
        .unwrap_or(DEFAULT_TRIGGER_THRESHOLD)
}

fn input_threshold(input: InputId, bindings: &[Binding]) -> f32 {
    if !input.is_trigger() {
        return DEFAULT_TRIGGER_THRESHOLD;
    }
    bindings
        .iter()
        .filter(|binding| binding.input == input)
        .find_map(|binding| binding.trigger_threshold)
        .map(clamp_threshold)
        .unwrap_or(DEFAULT_TRIGGER_THRESHOLD)
}

fn build_plans(bindings: &[Binding]) -> (Vec<GroupPlan>, Vec<ChordPlan>) {
    let mut plans: Vec<GroupPlan> = Vec::new();
    let mut indices: HashMap<GroupKey, usize> = HashMap::new();
    let mut chords: Vec<ChordPlan> = Vec::new();

    for (index, binding) in bindings.iter().enumerate() {
        // AppSwitcher bindings are handled by the dedicated modal state machine in
        // `step_app_switcher`, never by the ordinary single/chord gesture engine.
        if binding.action.is_app_switcher() {
            continue;
        }
        if binding.gesture == GestureKind::Chord {
            if let Some(partner) = binding.chord_with {
                if partner != binding.input {
                    chords.push(ChordPlan {
                        binding_index: index,
                        primary: binding.input,
                        primary_threshold: effective_binding_threshold(binding),
                        partner,
                        partner_threshold: input_threshold(partner, bindings),
                    });
                }
            }
            continue;
        }
        let threshold_bits = if binding.input.is_trigger() {
            Some(effective_binding_threshold(binding).to_bits())
        } else {
            None
        };
        let key = GroupKey {
            input: binding.input,
            threshold_bits,
        };
        let plan_index = match indices.get(&key) {
            Some(&existing) => existing,
            None => {
                let next = plans.len();
                plans.push(GroupPlan {
                    key,
                    input: binding.input,
                    threshold: threshold_bits.map(f32::from_bits),
                    taps: Vec::new(),
                    holds: Vec::new(),
                    doubles: Vec::new(),
                });
                indices.insert(key, next);
                next
            }
        };
        match binding.gesture {
            GestureKind::Tap => plans[plan_index].taps.push(index),
            GestureKind::Hold => plans[plan_index].holds.push(index),
            GestureKind::DoubleTap => plans[plan_index].doubles.push(index),
            GestureKind::Chord => {}
        }
    }
    (plans, chords)
}

/// The hold and step inputs of an [`Action::AppSwitcher`] binding.
///
/// A `Chord` binding uses `input` as the held modifier (for example L1) and `chord_with` as
/// the step key (for example R1). Single-key bindings (and chords missing `chord_with`) use
/// the input for both roles.
fn app_switcher_inputs(binding: &Binding) -> (InputId, InputId) {
    let hold = binding.input;
    let step = if binding.gesture == GestureKind::Chord {
        binding.chord_with.unwrap_or(hold)
    } else {
        hold
    };
    (hold, step)
}

/// Whether any single-input binding in this group is a desktop-control toggle (and must
/// therefore keep working while desktop control is paused so the user can restore it).
fn group_has_toggle_desktop(plan: &GroupPlan, bindings: &[Binding]) -> bool {
    plan.taps
        .iter()
        .chain(plan.holds.iter())
        .chain(plan.doubles.iter())
        .filter_map(|&index| bindings.get(index))
        .any(|binding| binding.action.is_toggle_desktop())
}

fn digital_active(input: InputId, state: &InputState) -> bool {
    if input.is_trigger() || input.is_touchpad_zone() {
        return false;
    }
    state.buttons.contains(input.button())
}

fn analog_value(input: InputId, state: &InputState) -> f32 {
    match input {
        InputId::L2 => state.l2 as f32,
        InputId::R2 => state.r2 as f32,
        _ => 0.0,
    }
}

fn hysteresis(previous: bool, value: f32, press_threshold: f32) -> bool {
    let value = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
    let press = clamp_threshold(press_threshold);
    let release = (press - TRIGGER_RELEASE_HYSTERESIS).max(MIN_TRIGGER_RELEASE).min(press);
    if previous {
        value > release
    } else {
        value >= press
    }
}

/// Apply a radial dead zone: returns `(unit_x, unit_y, magnitude)` where magnitude is 0 at
/// or inside the dead zone and 1 at full deflection.
fn stick_direction(x: f32, y: f32, deadzone: f32) -> (f32, f32, f32) {
    if !x.is_finite() || !y.is_finite() {
        return (0.0, 0.0, 0.0);
    }
    let x = x.clamp(-1.0, 1.0);
    let y = y.clamp(-1.0, 1.0);
    let radius = (x * x + y * y).sqrt();
    if radius <= deadzone || radius <= 1e-9 {
        return (0.0, 0.0, 0.0);
    }
    let numerator = radius.min(1.0) - deadzone;
    let denominator = (1.0 - deadzone).max(1e-6);
    let magnitude = (numerator / denominator).clamp(0.0, 1.0);
    (x / radius, y / radius, magnitude)
}

/// Compute pointer and scroll deltas for one tick from the sticks.
///
/// Returns `(pointer_dx, pointer_dy, scroll_dx, scroll_dy)` in pixels / wheel units. Pointer
/// y is positive downward; scroll x positive scrolls right and scroll y positive scrolls up
/// (wheel convention). `natural_scroll` inverts both scroll axes.
fn stick_motion(state: &InputState, cfg: &StickMouseConfig, dt: f32) -> (f32, f32, f32, f32) {
    if !cfg.enabled || !dt.is_finite() || dt <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let deadzone = if cfg.deadzone.is_finite() {
        cfg.deadzone.clamp(0.0, 0.95)
    } else {
        0.12
    };
    let acceleration = if cfg.acceleration.is_finite() {
        cfg.acceleration.max(0.1)
    } else {
        1.0
    };
    let sensitivity = if cfg.sensitivity.is_finite() {
        cfg.sensitivity.max(0.0)
    } else {
        0.0
    };
    let scroll_speed = if cfg.scroll_speed.is_finite() {
        cfg.scroll_speed.max(0.0)
    } else {
        0.0
    };

    let (left_x, left_y, left_mag) = stick_direction(
        state.left_x as f32,
        state.left_y as f32,
        deadzone,
    );
    let powered = left_mag.powf(acceleration);
    let pointer_dx = left_x * powered * sensitivity * dt;
    let pointer_dy = left_y * powered * sensitivity * dt;

    let (right_x, right_y, right_mag) = stick_direction(
        state.right_x as f32,
        state.right_y as f32,
        deadzone,
    );
    let natural = if cfg.natural_scroll { -1.0 } else { 1.0 };
    let scroll_dx = right_x * right_mag * scroll_speed * dt * natural;
    let scroll_dy = -right_y * right_mag * scroll_speed * dt * natural;

    (pointer_dx, pointer_dy, scroll_dx, scroll_dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppProfile, ProfilesConfig};
    use crate::triggers::TriggerEffectConfig;

    fn rest() -> InputState {
        InputState::default()
    }

    fn press(mapper: &mut InputMapper, profile: &Profile, button: crate::protocol::Buttons, dt: f32) -> MapperOutput {
        let mut state = rest();
        state.buttons = button;
        mapper.update(&state, profile, dt)
    }

    fn custom_profile(bindings: Vec<Binding>) -> Profile {
        Profile {
            bindings,
            ..Profile::default()
        }
    }

    fn key_down(key: &str, modifiers: &[&str]) -> MapperEvent {
        MapperEvent::KeyDown {
            key: key.to_string(),
            modifiers: modifiers.iter().map(|m| (*m).to_string()).collect(),
        }
    }

    fn key_up(key: &str, modifiers: &[&str]) -> MapperEvent {
        MapperEvent::KeyUp {
            key: key.to_string(),
            modifiers: modifiers.iter().map(|m| (*m).to_string()).collect(),
        }
    }

    fn count_key_events(events: &[MapperEvent], key: &str, down: bool) -> usize {
        events
            .iter()
            .filter(|event| match (event, down) {
                (MapperEvent::KeyDown { key: event_key, .. }, true)
                | (MapperEvent::KeyUp { key: event_key, .. }, false) => event_key == key,
                _ => false,
            })
            .count()
    }

    #[test]
    fn l2_default_is_zero_delay_fn_hold_with_mic_and_haptic_then_hysteresis_tail() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        assert!(mapper.desktop_enabled());

        // Just below 0.35: nothing.
        let mut state = rest();
        state.l2 = 0.34;
        let out = mapper.update(&state, &profile, 0.01);
        assert!(out.events.is_empty(), "{:?}", out.events);
        assert!(!out.binding_mic_hold);
        assert!(!out.binding_mic_toggle);
        assert!(out.desktop_enabled);

        // Crossing the threshold immediately fires KeyDown(Fn), MicOpen and mic hold.
        state.l2 = 0.35;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.binding_mic_hold, "mic hold starts with the press edge");
        assert!(!out.binding_mic_toggle);
        assert_eq!(
            out.events.len(),
            2,
            "expected haptic + key down, got {:?}",
            out.events
        );
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(out.events.contains(&MapperEvent::Haptic(HapticCue::MicOpen)));

        // No hold timeout is involved: the next tick emits nothing and stays held.
        let out = mapper.update(&state, &profile, 0.005);
        assert!(out.events.is_empty());
        assert!(out.binding_mic_hold);

        // Hysteresis: at 0.28 (> release 0.27) it is still held, even below press threshold.
        state.l2 = 0.28;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.events.is_empty(), "hysteresis holds: {:?}", out.events);
        assert!(out.binding_mic_hold);

        // Dropping to 0.26 releases: KeyUp(Fn), mic hold clears.
        state.l2 = 0.26;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(!out.binding_mic_hold);
        assert_eq!(
            out.events,
            vec![MapperEvent::KeyUp {
                key: "Fn".into(),
                modifiers: vec![]
            }]
        );

        // Re-pressing between release and press thresholds does nothing.
        state.l2 = 0.30;
        assert!(mapper.update(&state, &profile, 0.004).events.is_empty());
        state.l2 = 0.35;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.binding_mic_hold);
        assert_eq!(out.events.len(), 2);
    }

    fn default_profile_for_test() -> Profile {
        crate::config::default_profile()
    }

    /// Default profile with `L1 + ○` turned into a held `Fn` chord that also opens the mic.
    fn profile_with_l1_circle_fn_hold() -> Profile {
        let mut profile = default_profile_for_test();
        let chord = profile
            .bindings
            .iter_mut()
            .find(|binding| binding.id == "default-l1-circle-paste")
            .expect("default L1 + Circle chord");
        chord.action = Action::key_hold("Fn");
        chord.open_mic = true;
        profile
    }

    #[test]
    fn r2_default_fires_return_and_wall_click_at_090_with_hysteresis() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.r2 = 0.89;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.events.is_empty(), "{:?}", out.events);

        state.r2 = 0.90;
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::WallClick),
                MapperEvent::KeyDown {
                    key: "Return".into(),
                    modifiers: vec![]
                },
                MapperEvent::KeyUp {
                    key: "Return".into(),
                    modifiers: vec![]
                },
            ]
        );

        // Release threshold is 0.82: bouncing at 0.84 must not retrigger.
        state.r2 = 0.84;
        assert!(mapper.update(&state, &profile, 0.004).events.is_empty());
        state.r2 = 0.93;
        assert!(mapper.update(&state, &profile, 0.004).events.is_empty(), "still pressed");

        // Drop below 0.82, then cross 0.90 again -> fires again.
        state.r2 = 0.80;
        assert!(mapper.update(&state, &profile, 0.004).events.is_empty());
        state.r2 = 0.90;
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(out.events.len(), 3);
        assert!(out.events.contains(&MapperEvent::Haptic(HapticCue::WallClick)));
    }

    #[test]
    fn default_button_bindings_emit_expected_actions() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();

        // Cross is a Hold -> left mouse button: Haptic + MouseDown on press, no delay.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::CROSS, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Left
                },
            ]
        );
        // Holding keeps the button down (drag); release emits MouseUp.
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::CROSS, 0.5)
            .events
            .is_empty());
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(
            out.events,
            vec![MapperEvent::MouseUp {
                button: MouseButton::Left
            }]
        );

        // Circle -> right click.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::CIRCLE, 0.004);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Right
        }));
        assert!(out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Right
        }));
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);

        // Triangle -> Space, R1 -> Escape.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::TRIANGLE, 0.004);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Space".into(),
            modifiers: vec![]
        }));
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::R1, 0.004);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Escape".into(),
            modifiers: vec![]
        }));
        assert!(out.events.contains(&MapperEvent::KeyUp {
            key: "Escape".into(),
            modifiers: vec![]
        }));
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);

        // L1 has no single-key binding: it is reserved as the conflict-free left-hand
        // modifier for the L1+R1 application switcher chord.
        let alone = press(&mut mapper, &profile, crate::protocol::Buttons::L1, 0.004);
        assert!(alone.events.is_empty(), "L1 alone must not emit: {:?}", alone.events);
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());

        // D-pad arrows.
        for (button, key) in [
            (crate::protocol::Buttons::DPAD_UP, "ArrowUp"),
            (crate::protocol::Buttons::DPAD_DOWN, "ArrowDown"),
            (crate::protocol::Buttons::DPAD_LEFT, "ArrowLeft"),
            (crate::protocol::Buttons::DPAD_RIGHT, "ArrowRight"),
        ] {
            let out = press(&mut mapper, &profile, button, 0.004);
            assert!(out.events.contains(&MapperEvent::KeyDown {
                key: key.into(),
                modifiers: vec![]
            }));
            press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        }

        // Mute toggles the latched microphone state.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::MUTE, 0.004);
        assert!(out.binding_mic_toggle);
        assert!(out.events.contains(&MapperEvent::ToggleMic));
        assert!(out.events.contains(&MapperEvent::Haptic(HapticCue::MicOpen)));
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::MUTE, 0.004);
        assert!(!out.binding_mic_toggle);
        assert!(out.events.contains(&MapperEvent::ToggleMic));
    }

    #[test]
    fn ps_hold_toggles_desktop_and_a_dedicated_toggle_still_restores_it() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();

        let out = press(&mut mapper, &profile, crate::protocol::Buttons::PS, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(out.events.contains(&MapperEvent::Haptic(HapticCue::ProfileSwitch)));
        assert!(!out.desktop_enabled);
        assert!(!mapper.desktop_enabled());
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);

        // While paused: Cross, Mute and stick movement do nothing.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::CROSS, 0.004);
        assert!(out.events.is_empty(), "{:?}", out.events);
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::MUTE, 0.004);
        assert!(out.events.is_empty());
        assert!(!out.binding_mic_toggle);
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        let mut state = rest();
        state.left_x = 1.0;
        let out = mapper.update(&state, &profile, 0.1);
        assert!(out.events.is_empty(), "pointer is paused: {:?}", out.events);

        // PS Hold is dedicated to ToggleDesktop, so it restores desktop control.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::PS, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(out.desktop_enabled);
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);

        // Cross works again.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::CROSS, 0.004);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
    }

    #[test]
    fn toggling_desktop_off_releases_held_keys_mouse_and_mic() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        // Hold L2 (Fn + mic hold) and Cross (left mouse hold).
        let mut state = rest();
        state.l2 = 0.5;
        state.buttons = crate::protocol::Buttons::CROSS;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.binding_mic_hold);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));

        // PS toggles desktop off; held outputs are released in the same tick.
        state.buttons = crate::protocol::Buttons::CROSS.union(crate::protocol::Buttons::PS);
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(out.events.contains(&MapperEvent::KeyUp {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
        assert!(!out.binding_mic_hold);
        assert!(!out.desktop_enabled);

        // Releasing the physical inputs while paused does not emit duplicate releases.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.is_empty(), "{:?}", out.events);

        // Re-press L2/Cross and PS together while paused: only the desktop toggle fires.
        let mut state = rest();
        state.l2 = 0.5;
        state.buttons = crate::protocol::Buttons::CROSS.union(crate::protocol::Buttons::PS);
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(!out.events.contains(&MapperEvent::KeyDown {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(!out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
        assert!(!out.binding_mic_hold);

        // With L2/Cross still held and desktop back on, releasing them emits no stale KeyUp.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.is_empty(), "{:?}", out.events);
        // A fresh press now works normally.
        let mut state = rest();
        state.l2 = 0.5;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.binding_mic_hold);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Fn".into(),
            modifiers: vec![]
        }));
    }

    #[test]
    fn tap_and_hold_on_the_same_input_are_distinguished() {
        // Cross has both Tap (A) and Hold (B); only L2-style zero-delay Hold is immediate.
        let profile = custom_profile(vec![
            Binding::new(InputId::Cross, GestureKind::Tap, Action::key_tap("A")),
            Binding::new(InputId::Cross, GestureKind::Hold, Action::key_tap("B")),
        ]);
        let mut mapper = InputMapper::new().with_timings(0.3, 0.35);
        let cross = crate::protocol::Buttons::CROSS;

        // Quick press: no event on press, Tap A on release.
        let out = press(&mut mapper, &profile, cross, 0.01);
        assert!(out.events.is_empty(), "tap waits for release when Hold competes: {:?}", out.events);
        let out = mapper.update(&rest(), &profile, 0.1);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::KeyDown { key: "A".into(), modifiers: vec![] },
                MapperEvent::KeyUp { key: "A".into(), modifiers: vec![] },
            ]
        );

        // Held press: no event until the threshold, then Hold B, never Tap A.
        let out = press(&mut mapper, &profile, cross, 0.01);
        assert!(out.events.is_empty());
        let out = press(&mut mapper, &profile, cross, 0.2);
        assert!(out.events.is_empty(), "0.21 s held is still below 0.3 s");
        let out = press(&mut mapper, &profile, cross, 0.15);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::KeyDown { key: "B".into(), modifiers: vec![] },
                MapperEvent::KeyUp { key: "B".into(), modifiers: vec![] },
            ]
        );
        let out = mapper.update(&rest(), &profile, 0.01);
        assert!(out.events.is_empty(), "Hold does not fire Tap on release");
    }

    #[test]
    fn hold_alone_is_immediate_even_with_zero_dt() {
        let profile = custom_profile(vec![Binding::new(
            InputId::L2,
            GestureKind::Hold,
            Action::key_hold("Fn"),
        )
        .with_threshold(0.35)
        .with_open_mic(true)]);
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.l2 = 0.5;
        let out = mapper.update(&state, &profile, 0.0);
        assert!(out.binding_mic_hold);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        let out = mapper.update(&state, &profile, 0.0);
        assert!(out.binding_mic_hold, "still held");
        assert!(out.events.is_empty());
        state.l2 = 0.0;
        let out = mapper.update(&state, &profile, 0.0);
        assert!(!out.binding_mic_hold);
        assert!(out.events.contains(&MapperEvent::KeyUp {
            key: "Fn".into(),
            modifiers: vec![]
        }));
    }

    #[test]
    fn double_tap_fires_on_second_press_and_tap_waits_for_the_window() {
        // DoubleTap alone.
        let only_double = custom_profile(vec![Binding::new(
            InputId::Cross,
            GestureKind::DoubleTap,
            Action::mouse_click(MouseButton::Left),
        )]);
        let cross = crate::protocol::Buttons::CROSS;
        let mut mapper = InputMapper::new().with_timings(0.4, 0.35);
        let out = press(&mut mapper, &only_double, cross, 0.01);
        assert!(out.events.is_empty());
        let out = mapper.update(&rest(), &only_double, 0.05);
        assert!(out.events.is_empty(), "first tap waits for a second");
        // Second press within the window -> MouseClick immediately.
        let out = press(&mut mapper, &only_double, cross, 0.1);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
        assert!(out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
        mapper.update(&rest(), &only_double, 0.05);

        // A slow second press is not a double tap.
        let mut mapper = InputMapper::new().with_timings(0.4, 0.35);
        press(&mut mapper, &only_double, cross, 0.01);
        mapper.update(&rest(), &only_double, 0.05);
        let out = mapper.update(&rest(), &only_double, 0.5); // window expired
        assert!(out.events.is_empty());
        let out = press(&mut mapper, &only_double, cross, 0.01);
        assert!(out.events.is_empty(), "late press starts a new first tap");

        // Tap + DoubleTap: single tap fires only after the double window closes.
        let both = custom_profile(vec![
            Binding::new(InputId::Cross, GestureKind::Tap, Action::key_tap("A")),
            Binding::new(InputId::Cross, GestureKind::DoubleTap, Action::key_tap("B")),
        ]);
        let mut mapper = InputMapper::new().with_timings(0.4, 0.35);
        let out = press(&mut mapper, &both, cross, 0.01);
        assert!(out.events.is_empty());
        let out = mapper.update(&rest(), &both, 0.01);
        assert!(out.events.is_empty(), "tap decision waits for the double window");
        let out = mapper.update(&rest(), &both, 0.2);
        assert!(out.events.is_empty());
        let out = mapper.update(&rest(), &both, 0.2); // now 0.41 after release
        assert_eq!(
            out.events,
            vec![
                MapperEvent::KeyDown { key: "A".into(), modifiers: vec![] },
                MapperEvent::KeyUp { key: "A".into(), modifiers: vec![] },
            ]
        );

        // Double tap in the Tap+DoubleTap group fires B instead of A.
        let mut mapper = InputMapper::new().with_timings(0.4, 0.35);
        press(&mut mapper, &both, cross, 0.01);
        mapper.update(&rest(), &both, 0.06);
        let out = press(&mut mapper, &both, cross, 0.1);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::KeyDown { key: "B".into(), modifiers: vec![] },
                MapperEvent::KeyUp { key: "B".into(), modifiers: vec![] },
            ]
        );
        mapper.update(&rest(), &both, 0.01);
        // A slow second press after the window: the first tap is delivered on timeout, the
        // late press starts a fresh first tap instead of being lost.
        let mut mapper = InputMapper::new().with_timings(0.4, 0.35);
        press(&mut mapper, &both, cross, 0.01);
        assert!(mapper.update(&rest(), &both, 0.01).events.is_empty());
        let expired = mapper.update(&rest(), &both, 0.5);
        assert_eq!(
            expired.events,
            vec![
                MapperEvent::KeyDown { key: "A".into(), modifiers: vec![] },
                MapperEvent::KeyUp { key: "A".into(), modifiers: vec![] },
            ]
        );
        let out = press(&mut mapper, &both, cross, 0.01);
        assert!(out.events.is_empty(), "new press waits again");
    }

    #[test]
    fn chords_activate_when_both_inputs_are_held_and_take_over_single_bindings() {
        let profile = custom_profile(vec![
            Binding::new(InputId::Cross, GestureKind::Hold, Action::key_hold("A")),
            Binding::new(InputId::Cross, GestureKind::Chord, Action::ToggleMic).with_chord(InputId::Triangle),
        ]);
        let mut mapper = InputMapper::new();
        let cross = crate::protocol::Buttons::CROSS;
        let triangle = crate::protocol::Buttons::TRIANGLE;

        // Cross alone holds KeyHold A.
        let out = press(&mut mapper, &profile, cross, 0.01);
        assert_eq!(
            out.events,
            vec![MapperEvent::KeyDown { key: "A".into(), modifiers: vec![] }]
        );
        assert!(!out.binding_mic_toggle);

        // Adding Triangle activates the chord: single A is released, ToggleMic toggles.
        let out = press(&mut mapper, &profile, cross.union(triangle), 0.01);
        assert!(out.events.contains(&MapperEvent::KeyUp { key: "A".into(), modifiers: vec![] }));
        assert!(out.events.contains(&MapperEvent::ToggleMic));
        assert!(out.binding_mic_toggle);

        // Releasing Triangle ends the chord; Cross still held does not re-fire A.
        let out = press(&mut mapper, &profile, cross, 0.01);
        assert!(out.events.is_empty(), "{:?}", out.events);
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.01);
        assert!(out.events.is_empty());

        // Chord can toggle again.
        let out = press(&mut mapper, &profile, cross.union(triangle), 0.01);
        assert!(out.events.contains(&MapperEvent::ToggleMic));
        assert!(!out.binding_mic_toggle);
    }

    #[test]
    fn chord_alone_and_chord_haptic_and_l2_chord_partner() {
        let profile = custom_profile(vec![Binding::new(
            InputId::Cross,
            GestureKind::Chord,
            Action::key_tap("Return"),
        )
        .with_chord(InputId::Ps)
        .with_haptic(HapticCue::TapConfirm)]);
        let mut mapper = InputMapper::new();
        let cross = crate::protocol::Buttons::CROSS;
        let ps = crate::protocol::Buttons::PS;
        assert!(press(&mut mapper, &profile, cross, 0.01).events.is_empty());
        let out = press(&mut mapper, &profile, cross.union(ps), 0.01);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::KeyDown { key: "Return".into(), modifiers: vec![] },
                MapperEvent::KeyUp { key: "Return".into(), modifiers: vec![] },
            ]
        );
        assert!(press(&mut mapper, &profile, cross, 0.01).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.01)
            .events
            .is_empty());

        // Chord between an analog trigger (threshold 0.5) and a button.
        let profile = custom_profile(vec![Binding::new(
            InputId::L2,
            GestureKind::Chord,
            Action::ToggleMic,
        )
        .with_chord(InputId::Cross)
        .with_threshold(0.5)]);
        let mut mapper = InputMapper::new();
        let mut state = rest();
        // Below the primary threshold the chord cannot fire, even with the partner held.
        state.l2 = 0.49;
        state.buttons = cross;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());
        state.buttons = crate::protocol::Buttons::NONE;
        // Raise the analog primary first: it waits for the partner's rising edge.
        state.l2 = 0.5;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());
        state.buttons = cross;
        let out = mapper.update(&state, &profile, 0.01);
        assert!(out.events.contains(&MapperEvent::ToggleMic));
        assert!(out.binding_mic_toggle);
        // Release hysteresis 0.42: 0.45 keeps the chord active.
        state.l2 = 0.45;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());
        assert!(mapper.update(&state, &profile, 0.01).binding_mic_toggle);
        state.l2 = 0.40;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());
        assert!(mapper.update(&state, &profile, 0.01).binding_mic_toggle);
    }

    #[test]
    fn ordered_l1_chords_fire_on_partner_edge_without_base_leaks() {
        let profile = default_profile_for_test();
        let l1 = crate::protocol::Buttons::L1;
        let square = crate::protocol::Buttons::SQUARE;

        // L1 then Square: cut fires on Square's rising edge, and Backspace never leaks.
        let mut mapper = InputMapper::new();
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(square), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("X", &["cmd"]),
                key_up("X", &["cmd"]),
            ]
        );
        assert_eq!(count_key_events(&out.events, "Backspace", true), 0);

        // Release L1 first, then Square: the chord ends and Square stays suppressed until its
        // physical release (no delayed Backspace).
        assert!(press(&mut mapper, &profile, square, 0.004).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());

        // Same-tick L1 + Square also fires cut and suppresses Backspace.
        let mut mapper = InputMapper::new();
        let out = press(&mut mapper, &profile, l1.union(square), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("X", &["cmd"]),
                key_up("X", &["cmd"]),
            ]
        );
        assert_eq!(count_key_events(&out.events, "Backspace", true), 0);

        // Square first, then L1: the partner was pre-held, so copy must not fire. Square's own
        // base-layer Backspace still works normally.
        let mut mapper = InputMapper::new();
        let out = press(&mut mapper, &profile, square, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("Backspace", &[]),
                key_up("Backspace", &[]),
            ]
        );
        let out = press(&mut mapper, &profile, l1.union(square), 0.004);
        assert!(
            out.events.is_empty(),
            "pre-held Square must not trigger copy: {:?}",
            out.events
        );
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
    }

    #[test]
    fn l1_chord_never_interrupts_preheld_drag_and_rolling_fires_both_commands() {
        let profile = default_profile_for_test();
        let l1 = crate::protocol::Buttons::L1;
        let square = crate::protocol::Buttons::SQUARE;
        let cross = crate::protocol::Buttons::CROSS;

        // Cross drag is already active: touching L1 must neither release MouseDown(Left) nor
        // fire paste.
        let mut mapper = InputMapper::new();
        let out = press(&mut mapper, &profile, cross, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Left
                },
            ]
        );
        let mut held = rest();
        held.buttons = cross.union(l1);
        held.left_x = 1.0;
        let out = mapper.update(&held, &profile, 0.1);
        assert!(
            out.events
                .iter()
                .any(|event| matches!(event, MapperEvent::MouseMove { .. })),
            "drag must continue while L1 is touched: {:?}",
            out.events
        );
        assert!(!out.events.iter().any(|event| matches!(event, MapperEvent::MouseUp { .. })));
        assert!(!out.events.iter().any(|event| matches!(
            event,
            MapperEvent::KeyDown { .. } | MapperEvent::KeyUp { .. }
        )));
        // Steady L1+Cross still emits nothing: no paste and no MouseUp.
        assert!(press(&mut mapper, &profile, cross.union(l1), 0.004)
            .events
            .is_empty());
        // Release L1 first, then Cross: only the original left-button release appears.
        assert!(press(&mut mapper, &profile, cross, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(
            out.events,
            vec![MapperEvent::MouseUp {
                button: MouseButton::Left
            }]
        );

        // Keep L1 held and roll Square -> Cross: cut then copy, with no Backspace and no
        // leaked MouseDown(Left) from Cross's own hold binding.
        let mut mapper = InputMapper::new();
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(square), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("X", &["cmd"]),
                key_up("X", &["cmd"]),
            ]
        );
        let out = press(&mut mapper, &profile, l1.union(cross), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("C", &["cmd"]),
                key_up("C", &["cmd"]),
            ],
            "newly pressed Cross must trigger copy without releasing L1"
        );
        assert_eq!(count_key_events(&out.events, "Backspace", true), 0);
        assert!(!out.events.iter().any(|event| matches!(
            event,
            MapperEvent::MouseDown { .. } | MapperEvent::MouseUp { .. }
        )));
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
    }

    #[test]
    fn chord_dpad_lock_keeps_single_axis_and_blocks_diagonal_actions() {
        let profile = default_profile_for_test();
        let l1 = crate::protocol::Buttons::L1;
        let left = crate::protocol::Buttons::DPAD_LEFT;
        let down = crate::protocol::Buttons::DPAD_DOWN;
        let chord_leak = |events: &[MapperEvent]| {
            events.iter().any(|event| match event {
                MapperEvent::KeyDown { key, .. } | MapperEvent::KeyUp { key, .. } => {
                    key.starts_with("Arrow") || key == "Z"
                }
                MapperEvent::MouseDown { button } | MapperEvent::MouseUp { button } => {
                    matches!(button, MouseButton::Back | MouseButton::Forward)
                }
                _ => false,
            })
        };

        // L1 + Left fires mouse Back; rolling to Left+Down then Down must not fire undo or
        // leak any base-layer arrow key.
        let mut mapper = InputMapper::new();
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(left), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Back
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Back
                },
            ],
            "L1 + Left must click mouse Back and never emit ArrowLeft"
        );
        let out = press(&mut mapper, &profile, l1.union(left).union(down), 0.004);
        assert!(out.events.is_empty(), "Left+Down must not trigger or leak: {:?}", out.events);
        assert!(!chord_leak(&out.events));
        let out = press(&mut mapper, &profile, l1.union(down), 0.004);
        assert!(out.events.is_empty(), "Down while locked to Left must not trigger: {:?}", out.events);
        assert!(!chord_leak(&out.events));

        // Releasing the whole D-pad re-arms the lock. A fresh Down with L1 still held triggers
        // undo (⌘Z) and suppresses ArrowDown.
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(down), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("Z", &["cmd"]),
                key_up("Z", &["cmd"]),
            ],
            "fresh Down after full D-pad release must trigger undo"
        );
        assert_eq!(count_key_events(&out.events, "ArrowDown", true), 0);
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());

        // Starting directly with a diagonal (Left+Down) enters Blocked: nothing fires and
        // neither ArrowLeft nor ArrowDown leaks to the base layer.
        let mut mapper = InputMapper::new();
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(left).union(down), 0.004);
        assert!(
            out.events.is_empty(),
            "diagonal start must not trigger chords or leak arrows: {:?}",
            out.events
        );
        assert!(!chord_leak(&out.events));
        let out = press(&mut mapper, &profile, l1.union(left).union(down), 0.004);
        assert!(out.events.is_empty(), "held diagonal must stay silent: {:?}", out.events);

        // Returning from the diagonal to a single direction does not suddenly fire; the lock
        // only becomes usable after the whole D-pad is released and pressed fresh.
        let out = press(&mut mapper, &profile, l1.union(down), 0.004);
        assert!(out.events.is_empty(), "diagonal start must not fire on return to one axis: {:?}", out.events);
        assert!(!chord_leak(&out.events));
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(down), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("Z", &["cmd"]),
                key_up("Z", &["cmd"]),
            ]
        );
        assert_eq!(count_key_events(&out.events, "ArrowDown", true), 0);
    }

    #[test]
    fn chord_dpad_lock_blocks_axis_rub_and_diagonal_reentry_until_full_release() {
        let profile = default_profile_for_test();
        let l1 = crate::protocol::Buttons::L1;
        let left = crate::protocol::Buttons::DPAD_LEFT;
        let down = crate::protocol::Buttons::DPAD_DOWN;
        let back_click = vec![
            MapperEvent::Haptic(HapticCue::TapConfirm),
            MapperEvent::MouseDown {
                button: MouseButton::Back,
            },
            MapperEvent::MouseUp {
                button: MouseButton::Back,
            },
        ];
        let undo = vec![
            MapperEvent::Haptic(HapticCue::TapConfirm),
            key_down("Z", &["cmd"]),
            key_up("Z", &["cmd"]),
        ];

        // Path 1: ← → ←+↓ → ↓ → ←+↓. Leaving the locked Left axis leaves the lock Blocked;
        // rubbing back across the diagonal must not re-trigger mouse Back.
        let mut mapper = InputMapper::new();
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(left), 0.004);
        assert_eq!(out.events, back_click);
        for (buttons, label) in [
            (l1.union(left).union(down), "←+↓"),
            (l1.union(down), "↓"),
            (l1.union(left).union(down), "←+↓ re-entry"),
        ] {
            let out = press(&mut mapper, &profile, buttons, 0.004);
            assert!(
                out.events.is_empty(),
                "{label} must stay silent after leaving the locked axis: {:?}",
                out.events
            );
        }
        // Releasing every D-pad direction returns to Idle and re-arms a fresh Left press.
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(left), 0.004);
        assert_eq!(out.events, back_click);

        // Path 2: ←+↓ → ← → ←+↓ → ↓ → ←+↓. A diagonal start remains Blocked for the whole
        // sequence, including after returning to a single axis, until all directions release.
        let mut mapper = InputMapper::new();
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        for (buttons, label) in [
            (l1.union(left).union(down), "diagonal start"),
            (l1.union(left), "← after diagonal"),
            (l1.union(left).union(down), "←+↓"),
            (l1.union(down), "↓"),
            (l1.union(left).union(down), "←+↓ re-entry"),
        ] {
            let out = press(&mut mapper, &profile, buttons, 0.004);
            assert!(out.events.is_empty(), "{label} must stay blocked: {:?}", out.events);
        }
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(left), 0.004);
        assert_eq!(out.events, back_click);
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(down), 0.004);
        assert_eq!(out.events, undo);
    }

    #[test]
    fn app_switcher_modal_priority_masks_all_l1_chord_actions() {
        let profile = default_profile_for_test();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;
        let square = crate::protocol::Buttons::SQUARE;
        let circle = crate::protocol::Buttons::CIRCLE;
        let left = crate::protocol::Buttons::DPAD_LEFT;
        let right = crate::protocol::Buttons::DPAD_RIGHT;
        let mut mapper = InputMapper::new();

        press(&mut mapper, &profile, l1, 0.004);
        let out = press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert!(mapper.is_app_switching());
        assert!(out.events.contains(&key_down("Cmd", &[])));

        // L1 + Square belongs to the switcher (previous app), not copy.
        let out = press(&mut mapper, &profile, l1.union(square), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &["shift"]),
                key_up("Tab", &["shift"]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert_eq!(count_key_events(&out.events, "C", true), 0);
        assert_eq!(count_key_events(&out.events, "Backspace", true), 0);
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // L1 + D-pad Left steps backward, not mouse Back (and not ArrowLeft).
        let out = press(&mut mapper, &profile, l1.union(left), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &["shift"]),
                key_up("Tab", &["shift"]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(!out.events.iter().any(|event| matches!(
            event,
            MapperEvent::MouseDown { .. } | MapperEvent::MouseUp { .. }
        )));
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // L1 + D-pad Right steps forward, not mouse Forward (and not ArrowRight).
        let out = press(&mut mapper, &profile, l1.union(right), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(!out.events.iter().any(|event| matches!(
            event,
            MapperEvent::MouseDown { .. } | MapperEvent::MouseUp { .. }
        )));
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // L1 + Circle cancels the switcher (Escape + Cmd↑), not cut (⌘X).
        let out = press(&mut mapper, &profile, l1.union(circle), 0.004);
        assert_eq!(
            out.events,
            vec![key_down("Escape", &[]), key_up("Escape", &[]), key_up("Cmd", &[])],
            "Circle must cancel the switcher without firing its L1 cut chord"
        );
        assert_eq!(count_key_events(&out.events, "X", true), 0);
        assert!(!mapper.is_app_switching());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
    }

    #[test]
    fn app_switcher_masked_l1_circle_chord_never_releases_later_l2_hold() {
        let profile = profile_with_l1_circle_fn_hold();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;
        let circle = crate::protocol::Buttons::CIRCLE;
        let mut mapper = InputMapper::new();

        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert!(mapper.is_app_switching());
        assert!(out.events.contains(&key_down("Cmd", &[])));
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // Cancel inside the switcher: L1+Circle is masked and must never become active.
        let out = press(&mut mapper, &profile, l1.union(circle), 0.004);
        assert_eq!(
            out.events,
            vec![key_down("Escape", &[]), key_up("Escape", &[]), key_up("Cmd", &[])]
        );
        assert!(!mapper.is_app_switching());
        assert_eq!(count_key_events(&out.events, "Fn", true), 0);
        assert_eq!(count_key_events(&out.events, "Fn", false), 0);
        assert!(!out.binding_mic_hold);

        // Keep L1+Circle held and press L2: L2's Fn hold and mic hold start normally.
        let mut state = rest();
        state.l2 = 0.5;
        state.buttons = l1.union(circle);
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(
            out.events,
            vec![MapperEvent::Haptic(HapticCue::MicOpen), key_down("Fn", &[])]
        );
        assert!(out.binding_mic_hold);

        // Releasing Circle while L1 and L2 stay held must not release L2's Fn / mic hold.
        state.buttons = l1;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(
            out.events.is_empty(),
            "releasing the masked L1+Circle chord must not release L2: {:?}",
            out.events
        );
        assert!(out.binding_mic_hold);

        // L1 release also leaves L2's Fn hold untouched.
        state.buttons = crate::protocol::Buttons::NONE;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.events.is_empty());
        assert!(out.binding_mic_hold);

        // Releasing L2 now emits exactly its own KeyUp(Fn) and clears the mic hold.
        state.l2 = 0.0;
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(out.events, vec![key_up("Fn", &[])]);
        assert!(!out.binding_mic_hold);
    }

    #[test]
    fn toggle_desktop_off_clears_chord_active_and_pause_masks_l1_circle() {
        let profile = profile_with_l1_circle_fn_hold();
        let l1 = crate::protocol::Buttons::L1;
        let circle = crate::protocol::Buttons::CIRCLE;
        let ps = crate::protocol::Buttons::PS;
        let mut mapper = InputMapper::new();

        // Activate L1 + Circle: Fn KeyHold and mic hold start.
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(circle), 0.004);
        assert_eq!(
            out.events,
            vec![MapperEvent::Haptic(HapticCue::TapConfirm), key_down("Fn", &[])]
        );
        assert!(out.binding_mic_hold);

        // Toggle desktop off while the chord is still held: its outputs release immediately.
        let out = press(&mut mapper, &profile, l1.union(circle).union(ps), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::ProfileSwitch),
                MapperEvent::ToggleDesktop,
                key_up("Fn", &[]),
            ]
        );
        assert!(!out.desktop_enabled);
        assert!(!out.binding_mic_hold);

        // Keep the chord held across the pause; releasing and re-pressing PS restores desktop.
        assert!(press(&mut mapper, &profile, l1.union(circle), 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(circle).union(ps), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::ProfileSwitch),
                MapperEvent::ToggleDesktop,
            ]
        );
        assert!(out.desktop_enabled);
        assert!(press(&mut mapper, &profile, l1.union(circle), 0.004).events.is_empty());

        // Hold L2 while the stale chord keys are still down, then release Circle: the paused
        // chord must not activate/release and must not steal L2's Fn / mic hold.
        let mut state = rest();
        state.l2 = 0.5;
        state.buttons = l1.union(circle);
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(
            out.events,
            vec![MapperEvent::Haptic(HapticCue::MicOpen), key_down("Fn", &[])]
        );
        assert!(out.binding_mic_hold);
        state.buttons = l1;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(
            out.events.is_empty(),
            "stale paused chord must stay silent: {:?}",
            out.events
        );
        assert!(out.binding_mic_hold);

        // Releasing L2 releases only its own Fn and clears the mic hold.
        state.buttons = crate::protocol::Buttons::NONE;
        state.l2 = 0.0;
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(out.events, vec![key_up("Fn", &[])]);
        assert!(!out.binding_mic_hold);
    }

    #[test]
    fn mouse_back_forward_release_order_and_base_dpad_ignore_chord_lock() {
        let profile = default_profile_for_test();
        let l1 = crate::protocol::Buttons::L1;
        let left = crate::protocol::Buttons::DPAD_LEFT;
        let right = crate::protocol::Buttons::DPAD_RIGHT;
        let down = crate::protocol::Buttons::DPAD_DOWN;

        // L1 + D-pad Left/Right click and release mouse Back/Forward without leaking arrows.
        let mut mapper = InputMapper::new();
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(left), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Back
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Back
                },
            ]
        );
        assert_eq!(count_key_events(&out.events, "ArrowLeft", true), 0);
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(right), 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Forward
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Forward
                },
            ]
        );
        assert_eq!(count_key_events(&out.events, "ArrowRight", true), 0);
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());

        // Held Back/Forward buttons are released through release_all in canonical order.
        let held_profile = custom_profile(vec![
            Binding::new(
                InputId::Cross,
                GestureKind::Hold,
                Action::mouse_hold(MouseButton::Left),
            ),
            Binding::new(
                InputId::Circle,
                GestureKind::Hold,
                Action::mouse_hold(MouseButton::Right),
            ),
            Binding::new(
                InputId::Triangle,
                GestureKind::Hold,
                Action::mouse_hold(MouseButton::Middle),
            ),
            Binding::new(
                InputId::Square,
                GestureKind::Hold,
                Action::mouse_hold(MouseButton::Back),
            ),
            Binding::new(
                InputId::L3,
                GestureKind::Hold,
                Action::mouse_hold(MouseButton::Forward),
            ),
        ]);
        let mut mapper = InputMapper::new();
        let all_buttons = crate::protocol::Buttons::CROSS
            .union(crate::protocol::Buttons::CIRCLE)
            .union(crate::protocol::Buttons::TRIANGLE)
            .union(crate::protocol::Buttons::SQUARE)
            .union(crate::protocol::Buttons::L3);
        let out = press(&mut mapper, &held_profile, all_buttons, 0.004);
        for button in [
            MouseButton::Left,
            MouseButton::Right,
            MouseButton::Middle,
            MouseButton::Back,
            MouseButton::Forward,
        ] {
            assert!(
                out.events.contains(&MapperEvent::MouseDown { button }),
                "missing MouseDown {button:?}: {:?}",
                out.events
            );
        }
        let released = mapper.release_all();
        assert_eq!(
            released,
            vec![
                MapperEvent::MouseUp {
                    button: MouseButton::Left
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Right
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Middle
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Back
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Forward
                },
            ]
        );
        assert!(mapper.release_all().is_empty());

        // Without L1, base-layer D-pad bindings ignore the chord axis lock entirely: rolling
        // Left -> Left+Down -> Down emits Left then Down normally.
        let mut mapper = InputMapper::new();
        let out = press(&mut mapper, &profile, left, 0.004);
        assert_eq!(
            out.events,
            vec![key_down("ArrowLeft", &[]), key_up("ArrowLeft", &[])]
        );
        let out = press(&mut mapper, &profile, left.union(down), 0.004);
        assert_eq!(
            out.events,
            vec![key_down("ArrowDown", &[]), key_up("ArrowDown", &[])],
            "base D-pad Down must fire even while the lock points at Left"
        );
        assert!(press(&mut mapper, &profile, down, 0.004).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
        let out = press(&mut mapper, &profile, down, 0.004);
        assert_eq!(
            out.events,
            vec![key_down("ArrowDown", &[]), key_up("ArrowDown", &[])],
            "a fresh base Down press works after the lock is cleared"
        );
    }

    #[test]
    fn left_stick_pointer_uses_deadzone_power_curve_and_subpixel_remainder() {
        let profile = custom_profile(vec![]);
        let mut profile = profile;
        profile.stick_mouse = StickMouseConfig {
            enabled: true,
            sensitivity: 1000.0,
            deadzone: 0.2,
            acceleration: 2.0,
            scroll_speed: 10.0,
            natural_scroll: false,
        };
        let mut mapper = InputMapper::new();
        let mut state = rest();

        // Inside the dead zone: nothing.
        state.left_x = 0.19;
        assert!(mapper.update(&state, &profile, 0.1).events.is_empty());
        state.left_x = 0.2;
        assert!(mapper.update(&state, &profile, 0.1).events.is_empty());

        // x=0.6: mag = (0.6-0.2)/0.8 = 0.5, power 2 -> 0.25, speed 250 px/s.
        // dt 0.01 -> 2.5 px: emit 2, keep 0.5; next tick 3.0 px -> emit 3.
        state.left_x = 0.6;
        let out = mapper.update(&state, &profile, 0.01);
        assert_eq!(out.events, vec![MapperEvent::MouseMove { dx: 2, dy: 0 }]);
        let out = mapper.update(&state, &profile, 0.01);
        assert_eq!(out.events, vec![MapperEvent::MouseMove { dx: 3, dy: 0 }]);
        // Total is 5 px over two ticks: exact integration, no lost fraction.

        // Full deflection: 0.4 px ticks accumulate before emitting an integer pixel.
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.left_x = 1.0;
        assert!(mapper.update(&state, &profile, 0.0004).events.is_empty());
        assert!(mapper.update(&state, &profile, 0.0004).events.is_empty());
        let out = mapper.update(&state, &profile, 0.0004);
        assert_eq!(out.events, vec![MapperEvent::MouseMove { dx: 1, dy: 0 }]);

        // Negative x moves left.
        let mut mapper = InputMapper::new();
        state.left_x = -1.0;
        let mut total_dx = 0;
        for _ in 0..10 {
            for event in mapper.update(&state, &profile, 0.001).events {
                if let MapperEvent::MouseMove { dx, .. } = event {
                    total_dx += dx;
                }
            }
        }
        assert_eq!(total_dx, -10);

        // Diagonal moves both axes (down is positive y).
        let mut mapper = InputMapper::new();
        state.left_x = 0.6;
        state.left_y = 0.6;
        let out = mapper.update(&state, &profile, 0.01);
        assert_eq!(out.events.len(), 1);
        match out.events[0] {
            MapperEvent::MouseMove { dx, dy } => {
                assert!(dx > 0 && dx == dy, "diagonal should move equally in both axes: {dx}, {dy}");
            }
            ref other => panic!("expected MouseMove, got {other:?}"),
        }

        // Disabled stick mouse does nothing.
        profile.stick_mouse.enabled = false;
        state.left_x = 1.0;
        state.left_y = 0.0;
        assert!(mapper.update(&state, &profile, 0.5).events.is_empty());
    }

    #[test]
    fn right_stick_scroll_uses_deadzone_subpixel_and_natural_scroll() {
        let mut profile = custom_profile(vec![]);
        profile.stick_mouse = StickMouseConfig {
            enabled: true,
            sensitivity: 1000.0,
            deadzone: 0.1,
            acceleration: 1.8,
            scroll_speed: 10.0,
            natural_scroll: false,
        };
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.right_y = -1.0; // stick up -> scroll up (positive dy)
        let out = mapper.update(&state, &profile, 0.25);
        assert_eq!(out.events, vec![MapperEvent::Scroll { dx: 0, dy: 2 }]);
        let out = mapper.update(&state, &profile, 0.25);
        assert_eq!(out.events, vec![MapperEvent::Scroll { dx: 0, dy: 3 }]);

        state.right_y = 1.0; // stick down -> negative dy
        let out = mapper.update(&state, &profile, 0.25);
        assert_eq!(out.events, vec![MapperEvent::Scroll { dx: 0, dy: -2 }]);

        state.right_y = 0.0;
        state.right_x = 1.0; // stick right -> scroll right
        let out = mapper.update(&state, &profile, 0.25);
        assert_eq!(out.events, vec![MapperEvent::Scroll { dx: 2, dy: 0 }]);

        // Inside dead zone: nothing.
        state.right_x = 0.05;
        assert!(mapper.update(&state, &profile, 1.0).events.is_empty());

        // Natural scroll inverts both axes.
        profile.stick_mouse.natural_scroll = true;
        state.right_x = 0.0;
        state.right_y = -1.0;
        let mut mapper = InputMapper::new();
        let out = mapper.update(&state, &profile, 0.25);
        assert_eq!(out.events, vec![MapperEvent::Scroll { dx: 0, dy: -2 }]);
        let mut mapper = InputMapper::new();
        state.right_x = 1.0;
        state.right_y = 0.0;
        let out = mapper.update(&state, &profile, 0.25);
        assert_eq!(out.events, vec![MapperEvent::Scroll { dx: -2, dy: 0 }]);
    }

    #[test]
    fn touchpad_moves_with_one_finger_and_taps_the_two_halves() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 1,
            x: 100,
            y: 100,
        };

        // First frame starts tracking; movement below the tap jitter limit is buffered.
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());
        state.touch[0].x = 105;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty(), "small jitter stays buffered");
        // Crossing the tap limit emits the buffered movement and starts pointer motion.
        state.touch[0].x = 160;
        state.touch[0].y = 130;
        let out = mapper.update(&state, &profile, 0.01);
        assert_eq!(out.events, vec![MapperEvent::MouseMove { dx: 60, dy: 30 }]);
        // Lift after moving: no tap click.
        state.touch[0].active = false;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());

        // Clean left-half tap -> TouchpadLeft -> default left click + haptic.
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 2,
            x: 200,
            y: 300,
        };
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());
        state.touch[0].active = false;
        let out = mapper.update(&state, &profile, 0.01);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Left
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Left
                },
            ]
        );

        // Right-half tap -> right click.
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 3,
            x: 1200,
            y: 500,
        };
        mapper.update(&state, &profile, 0.01);
        state.touch[0].active = false;
        let out = mapper.update(&state, &profile, 0.01);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Right
        }));
        assert!(out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Right
        }));

        // split_click=false makes the whole pad a left click.
        let mut no_split = profile.clone();
        no_split.touchpad.split_click = false;
        let mut mapper = InputMapper::new();
        state.touch[0] = TouchPoint {
            active: true,
            id: 4,
            x: 1700,
            y: 500,
        };
        mapper.update(&state, &no_split, 0.01);
        state.touch[0].active = false;
        let out = mapper.update(&state, &no_split, 0.01);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
        assert!(!out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Right
        }));

        // Disabled touchpad: no movement and no taps.
        let mut disabled = profile.clone();
        disabled.touchpad.enabled = false;
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 5,
            x: 100,
            y: 100,
        };
        mapper.update(&state, &disabled, 0.01);
        state.touch[0].x = 400;
        assert!(mapper.update(&state, &disabled, 0.01).events.is_empty());
        state.touch[0].active = false;
        assert!(mapper.update(&state, &disabled, 0.01).events.is_empty());
    }

    #[test]
    fn touchpad_sensitivity_and_two_finger_cancel_are_handled() {
        let mut profile = custom_profile(vec![Binding::new(
            InputId::TouchpadLeft,
            GestureKind::Tap,
            Action::key_tap("A"),
        )]);
        profile.touchpad.sensitivity = 2.0;
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 1,
            x: 100,
            y: 100,
        };
        mapper.update(&state, &profile, 0.01);
        state.touch[0].x = 150; // +50 touch units -> +100 pointer px
        let out = mapper.update(&state, &profile, 0.01);
        assert_eq!(out.events, vec![MapperEvent::MouseMove { dx: 100, dy: 0 }]);

        // A second finger cancels the touch: no movement, no tap.
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 1,
            x: 100,
            y: 100,
        };
        mapper.update(&state, &profile, 0.01);
        state.touch[1] = TouchPoint {
            active: true,
            id: 2,
            x: 500,
            y: 100,
        };
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());
        state.touch[0].active = false;
        state.touch[1].active = false;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty());

        // A tap after moving too far or taking too long is not a click.
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 1,
            x: 100,
            y: 100,
        };
        mapper.update(&state, &profile, 0.01);
        state.touch[0].x = 130; // moved 30 > 10
        mapper.update(&state, &profile, 0.01);
        state.touch[0].active = false;
        assert!(mapper.update(&state, &profile, 0.01).events.is_empty(), "drag is not a tap");

        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.touch[0] = TouchPoint {
            active: true,
            id: 1,
            x: 100,
            y: 100,
        };
        mapper.update(&state, &profile, 0.01);
        state.touch[0].active = false;
        // Held too long: no tap.
        assert!(mapper.update(&state, &profile, 0.5).events.is_empty());
    }

    #[test]
    fn release_all_releases_keys_mouse_mic_and_switch_profile_auto_releases() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        // Hold L2 (Fn + mic hold), Cross (left mouse hold), press Mute to latch the mic toggle.
        let mut state = rest();
        state.l2 = 0.5;
        state.buttons = crate::protocol::Buttons::CROSS;
        mapper.update(&state, &profile, 0.004);
        state.buttons = crate::protocol::Buttons::CROSS.union(crate::protocol::Buttons::MUTE);
        mapper.update(&state, &profile, 0.004);
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.binding_mic_hold || out.binding_mic_toggle);

        let events = mapper.release_all();
        assert!(events.contains(&MapperEvent::KeyUp {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
        // The switches on Fn release only once when the physical input is later released.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.is_empty(), "{:?}", out.events);
        assert!(!out.binding_mic_hold);
        assert!(!out.binding_mic_toggle);
        assert!(mapper.release_all().is_empty(), "nothing held any more");

        // Automatic release when the profile's bindings change.
        let mut mapper = InputMapper::new();
        let mut state = rest();
        state.l2 = 0.5;
        mapper.update(&state, &profile, 0.004);
        state.buttons = crate::protocol::Buttons::CROSS;
        mapper.update(&state, &profile, 0.004);
        let other = custom_profile(vec![Binding::new(
            InputId::Cross,
            GestureKind::Tap,
            Action::key_tap("A"),
        )]);
        let out = mapper.update(&state, &other, 0.004);
        assert!(out.events.contains(&MapperEvent::KeyUp {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
        assert!(!out.binding_mic_hold);
        // With the new profile, still holding L2/Cross does nothing.
        let out = mapper.update(&state, &other, 0.004);
        assert!(out.events.is_empty());

        // set_desktop_enabled(false) also releases and pauses.
        let mut mapper = InputMapper::new();
        mapper.update(&state, &profile, 0.004);
        let released = mapper.set_desktop_enabled(false);
        assert!(released.contains(&MapperEvent::KeyUp {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(released.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
        assert!(!mapper.desktop_enabled());
        assert!(mapper.release_all().is_empty());
    }

    #[test]
    fn key_and_media_actions_normalise_names_and_emit_events() {
        let profile = custom_profile(vec![
            Binding::new(
                InputId::Cross,
                GestureKind::Tap,
                Action::KeyTap {
                    key: "return".into(),
                    modifiers: vec!["CMD".into(), "Shift".into()],
                },
            ),
            Binding::new(
                InputId::Circle,
                GestureKind::Tap,
                Action::Media { key: MediaKey::Prev },
            ),
            Binding::new(
                InputId::L3,
                GestureKind::Tap,
                Action::KeyHold {
                    key: "a".into(),
                    modifiers: vec!["option".into()],
                },
            ),
            Binding::new(InputId::Options, GestureKind::Hold, Action::None)
                .with_open_mic(true)
                .with_haptic(HapticCue::TapConfirm),
        ]);
        let mut mapper = InputMapper::new();

        let out = press(&mut mapper, &profile, crate::protocol::Buttons::CROSS, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::KeyDown {
                    key: "Return".into(),
                    modifiers: vec!["cmd".into(), "shift".into()]
                },
                MapperEvent::KeyUp {
                    key: "Return".into(),
                    modifiers: vec!["cmd".into(), "shift".into()]
                },
            ]
        );
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);

        let out = press(&mut mapper, &profile, crate::protocol::Buttons::CIRCLE, 0.004);
        assert_eq!(out.events, vec![MapperEvent::MediaKey { key: MediaKey::Prev }]);
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);

        // KeyHold under a Tap gesture holds while the button is down.
        let down = press(&mut mapper, &profile, crate::protocol::Buttons::L3, 0.004);
        assert_eq!(
            down.events,
            vec![MapperEvent::KeyDown {
                key: "A".into(),
                modifiers: vec!["alt".into()]
            }]
        );
        let up = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(
            up.events,
            vec![MapperEvent::KeyUp {
                key: "A".into(),
                modifiers: vec!["alt".into()]
            }]
        );

        // A Hold binding with Action::None still opens the mic and plays its haptic.
        let down = press(&mut mapper, &profile, crate::protocol::Buttons::OPTIONS, 0.004);
        assert_eq!(
            down.events,
            vec![MapperEvent::Haptic(HapticCue::TapConfirm)]
        );
        assert!(down.binding_mic_hold);
        let up = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(up.events.is_empty());
        assert!(!up.binding_mic_hold);

        // Tap with open_mic toggles the mic latch.
        let toggle_profile = custom_profile(vec![Binding::new(
            InputId::Square,
            GestureKind::Tap,
            Action::None,
        )
        .with_open_mic(true)]);
        let mut mapper = InputMapper::new();
        let out = press(&mut mapper, &toggle_profile, crate::protocol::Buttons::SQUARE, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleMic));
        assert!(out.binding_mic_toggle);
        press(&mut mapper, &toggle_profile, crate::protocol::Buttons::NONE, 0.004);
        let out = press(&mut mapper, &toggle_profile, crate::protocol::Buttons::SQUARE, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleMic));
        assert!(!out.binding_mic_toggle);
    }

    #[test]
    fn any_input_including_edge_inputs_and_paddle_can_be_bound() {
        let profile = custom_profile(vec![
            Binding::new(InputId::FnLeft, GestureKind::Tap, Action::key_tap("F1")),
            Binding::new(InputId::FnRight, GestureKind::Tap, Action::key_tap("F2")),
            Binding::new(InputId::PaddleLeft, GestureKind::Hold, Action::key_hold("F3")),
            Binding::new(InputId::PaddleRight, GestureKind::Tap, Action::key_tap("F4")),
            Binding::new(InputId::Create, GestureKind::Tap, Action::key_tap("Escape")),
            Binding::new(InputId::Touchpad, GestureKind::Tap, Action::mouse_click(MouseButton::Left)),
        ]);
        let mut mapper = InputMapper::new();
        let out = press(
            &mut mapper,
            &profile,
            crate::protocol::Buttons::FN_LEFT.union(crate::protocol::Buttons::PADDLE_RIGHT),
            0.004,
        );
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "F1".into(),
            modifiers: vec![]
        }));
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "F4".into(),
            modifiers: vec![]
        }));
        press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::PADDLE_LEFT, 0.004);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "F3".into(),
            modifiers: vec![]
        }));
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.contains(&MapperEvent::KeyUp {
            key: "F3".into(),
            modifiers: vec![]
        }));
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::TOUCHPAD, 0.004);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
    }

    #[test]
    fn voice_loudness_like_light_not_in_mapper_but_events_serialize() {
        let event = MapperEvent::Haptic(HapticCue::WallClick);
        let json = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<MapperEvent>(&json).unwrap(), event);
        let output = MapperOutput {
            events: vec![
                MapperEvent::MouseMove { dx: 1, dy: -2 },
                MapperEvent::Scroll { dx: 0, dy: 3 },
                MapperEvent::ToggleMic,
            ],
            binding_mic_hold: true,
            binding_mic_toggle: false,
            desktop_enabled: true,
        };
        let json = serde_json::to_string(&output).unwrap();
        assert_eq!(serde_json::from_str::<MapperOutput>(&json).unwrap(), output);
    }

    #[test]
    fn profile_resolution_defaults_do_not_interfere_with_custom_bindings() {
        let profiles = ProfilesConfig::default();
        let profile = profiles.global.clone();
        assert_eq!(profile.bindings.len(), 24);
        // A custom Profile with no bindings responds to no button.
        let mut mapper = InputMapper::new();
        let empty = custom_profile(vec![]);
        let out = press(&mut mapper, &empty, crate::protocol::Buttons::CROSS, 0.004);
        assert!(out.events.is_empty());
        // The default Profile, obtained via an AppProfile, still works.
        let app = AppProfile {
            bundle_id: "x".into(),
            name: "X".into(),
            passthrough: false,
            override_profile: Some(profile.clone()),
        };
        assert_eq!(app.override_profile.unwrap().bindings.len(), 24);
        // Trigger config helpers are reachable from the profile.
        assert_eq!(profile.left_trigger, TriggerEffectConfig::soft_damping());
    }

    #[test]
    fn toggle_desktop_off_drops_stale_double_tap_latch() {
        let profile = custom_profile(vec![
            Binding::new(InputId::Cross, GestureKind::DoubleTap, Action::mouse_click(MouseButton::Left)),
            Binding::new(InputId::Ps, GestureKind::Hold, Action::ToggleDesktop),
        ]);
        let mut mapper = InputMapper::new().with_timings(0.4, 0.35);
        let cross = crate::protocol::Buttons::CROSS;
        let ps = crate::protocol::Buttons::PS;

        // First tap of a potential double tap: waits in the double-tap window.
        assert!(press(&mut mapper, &profile, cross, 0.01).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.01).events.is_empty());
        assert!((mapper.now_sec() - 0.02).abs() < 1e-6);

        // Toggle desktop off within that window: the waiting first tap is discarded.
        let out = press(&mut mapper, &profile, ps, 0.05);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(!out.desktop_enabled);
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.05).events.is_empty());

        // Restore desktop control.
        let out = press(&mut mapper, &profile, ps, 0.05);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(out.desktop_enabled);
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.01).events.is_empty());
        assert!((mapper.now_sec() - 0.18).abs() < 1e-6);

        // This press is still within 0.35 s of the stale release at 0.02 s, but the latch was
        // cleared when desktop control went off, so it must start a new pair instead of firing.
        let out = press(&mut mapper, &profile, cross, 0.05);
        assert!(out.events.is_empty(), "stale double-tap latch fired: {:?}", out.events);
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.01).events.is_empty());
        // A fresh second press completes a new double tap.
        let out = press(&mut mapper, &profile, cross, 0.05);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
        assert!(out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
        assert_eq!(out.events.len(), 2);
    }

    #[test]
    fn toggle_desktop_off_drops_stale_hold_state_and_blocks_until_release() {
        let profile = custom_profile(vec![
            Binding::new(InputId::Cross, GestureKind::Tap, Action::key_tap("A")),
            Binding::new(InputId::Cross, GestureKind::Hold, Action::key_tap("B")),
            Binding::new(InputId::Ps, GestureKind::Hold, Action::ToggleDesktop),
        ]);
        let mut mapper = InputMapper::new().with_timings(0.3, 0.35);
        let cross = crate::protocol::Buttons::CROSS;
        let ps = crate::protocol::Buttons::PS;

        // Start holding Cross (Tap + Hold, so Hold waits for the threshold).
        assert!(press(&mut mapper, &profile, cross, 0.01).events.is_empty());

        // Toggle desktop off while Cross is held. Only the toggle is emitted; the stale hold
        // is cleared and the group is blocked until Cross is physically released.
        let out = press(&mut mapper, &profile, cross.union(ps), 0.05);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(!out.desktop_enabled);
        assert!(!out.events.contains(&MapperEvent::KeyDown { key: "B".into(), modifiers: vec![] }));
        assert!(!out.events.contains(&MapperEvent::KeyDown { key: "A".into(), modifiers: vec![] }));

        // Release PS, keep Cross held; then restore desktop control while Cross is still held.
        assert!(press(&mut mapper, &profile, cross, 0.05).events.is_empty());
        let out = press(&mut mapper, &profile, cross.union(ps), 0.05);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(out.desktop_enabled);
        assert!(!out.events.contains(&MapperEvent::KeyDown { key: "B".into(), modifiers: vec![] }));
        assert!(press(&mut mapper, &profile, cross, 0.01).events.is_empty());

        // Holding Cross for longer than the threshold after restore must not fire the stale hold.
        let out = press(&mut mapper, &profile, cross, 0.5);
        assert!(out.events.is_empty(), "stale hold fired after restore: {:?}", out.events);

        // Releasing Cross clears the blocker; a fresh press + hold works normally.
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.01).events.is_empty());
        assert!(press(&mut mapper, &profile, cross, 0.01).events.is_empty());
        let out = press(&mut mapper, &profile, cross, 0.35);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::KeyDown { key: "B".into(), modifiers: vec![] },
                MapperEvent::KeyUp { key: "B".into(), modifiers: vec![] },
            ]
        );
    }

    #[test]
    fn inputs_pressed_while_paused_need_a_fresh_press_after_restore() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let cross = crate::protocol::Buttons::CROSS;
        let ps = crate::protocol::Buttons::PS;

        // Pause desktop control.
        let out = press(&mut mapper, &profile, ps, 0.004);
        assert!(!out.desktop_enabled);
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004).events.is_empty());

        // Press and keep holding Cross while paused: no click.
        let out = press(&mut mapper, &profile, cross, 0.004);
        assert!(out.events.is_empty());

        // Restore desktop control while Cross is still held: still no click.
        let out = press(&mut mapper, &profile, cross.union(ps), 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(out.desktop_enabled);
        assert!(!out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
        assert!(press(&mut mapper, &profile, cross, 0.004).events.is_empty());

        // Release and press again: now the click fires.
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, cross, 0.004);
        assert!(out.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
        assert!(!out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.contains(&MapperEvent::MouseUp {
            button: MouseButton::Left
        }));
    }

    #[test]
    fn clear_mic_toggle_resyncs_latch_without_touching_hold_or_keys() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let mut held_l2 = rest();
        held_l2.l2 = 0.5;
        let mut l2_and_mute = held_l2.clone();
        l2_and_mute.buttons = crate::protocol::Buttons::MUTE;

        // Hold L2 -> mic hold + KeyDown Fn.
        let out = mapper.update(&held_l2, &profile, 0.004);
        assert!(out.binding_mic_hold);
        assert!(!out.binding_mic_toggle);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Fn".into(),
            modifiers: vec![]
        }));

        // Press Mute while L2 is held -> toggle latch turns on.
        let out = mapper.update(&l2_and_mute, &profile, 0.004);
        assert!(out.binding_mic_hold);
        assert!(out.binding_mic_toggle);
        assert!(out.events.contains(&MapperEvent::ToggleMic));

        // UI / tray closes the mic manually: clearing the latch emits nothing, keeps the hold
        // and keeps any held key untouched.
        mapper.clear_mic_toggle();
        let out = mapper.update(&l2_and_mute, &profile, 0.004);
        assert!(out.events.is_empty(), "clear_mic_toggle must not emit events: {:?}", out.events);
        assert!(out.binding_mic_hold, "hold state is untouched");
        assert!(!out.binding_mic_toggle, "latch was cleared");
        assert!(out.desktop_enabled);

        // Releasing Mute keeps the latch off and the hold active.
        let out = mapper.update(&held_l2, &profile, 0.004);
        assert!(out.events.is_empty());
        assert!(out.binding_mic_hold);
        assert!(!out.binding_mic_toggle);

        // Idempotent while already clear.
        mapper.clear_mic_toggle();

        // The next Mute press toggles on again from the cleared state.
        let out = mapper.update(&l2_and_mute, &profile, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleMic));
        assert!(out.binding_mic_toggle);
        assert!(out.binding_mic_hold);

        // Releasing everything emits KeyUp(Fn), drops the hold and keeps the latch until
        // cleared or toggled again; clear_mic_toggle has no effect on released keys.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.contains(&MapperEvent::KeyUp {
            key: "Fn".into(),
            modifiers: vec![]
        }));
        assert!(!out.binding_mic_hold);
        mapper.clear_mic_toggle();
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert!(!out.binding_mic_toggle);
        assert!(out.events.is_empty());
    }

    #[test]
    fn app_switcher_l1_r1_opens_steps_forward_and_backward_and_confirms() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;

        // L1 alone is a conflict-free modifier: no single-key event.
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        assert!(!mapper.is_app_switching());
        assert!(mapper.app_switcher().is_none());

        // L1 held + R1 press edge opens the switcher instantly.
        let out = press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Cmd", &[]),
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ],
            "entry must be Cmd↓ Tab↓ Tab↑ + ScrollTick (and never R1's right click)"
        );
        assert!(out.desktop_enabled);
        assert!(mapper.is_app_switching());
        let state = mapper.app_switcher().expect("switcher state");
        assert_eq!(state.hold_input, InputId::L1);
        assert_eq!(state.step_input, InputId::R1);
        assert_eq!(state.haptic, HapticCue::ScrollTick);

        // Steady hold emits nothing.
        assert!(press(&mut mapper, &profile, l1.union(r1), 0.004).events.is_empty());
        // Releasing R1 alone keeps Cmd down and does not close the switcher.
        let out = press(&mut mapper, &profile, l1, 0.004);
        assert!(out.events.is_empty());
        assert!(mapper.is_app_switching());

        // R1 press edge again -> next app.
        let out = press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // D-pad right also steps forward.
        let out = press(
            &mut mapper,
            &profile,
            l1.union(crate::protocol::Buttons::DPAD_RIGHT),
            0.004,
        );
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // D-pad left steps backward with Shift+Tab.
        let out = press(
            &mut mapper,
            &profile,
            l1.union(crate::protocol::Buttons::DPAD_LEFT),
            0.004,
        );
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &["shift"]),
                key_up("Tab", &["shift"]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // Square also steps backward.
        let out = press(
            &mut mapper,
            &profile,
            l1.union(crate::protocol::Buttons::SQUARE),
            0.004,
        );
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &["shift"]),
                key_up("Tab", &["shift"]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ],
            "Square's own Backspace binding must be masked"
        );
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());

        // Releasing L1 confirms the highlighted app: only KeyUp(Cmd).
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(out.events, vec![key_up("Cmd", &[])]);
        assert!(!mapper.is_app_switching());
        assert!(mapper.app_switcher().is_none());

        // R1 alone works again as normal Escape.
        let out = press(&mut mapper, &profile, r1, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("Escape", &[]),
                key_up("Escape", &[]),
            ],
            "R1 alone must still be normal Escape"
        );
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
    }

    #[test]
    fn app_switcher_hold_release_confirms_and_suppresses_held_r1() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;

        press(&mut mapper, &profile, l1, 0.004);
        let out = press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert!(mapper.is_app_switching());
        assert_eq!(out.events[0], key_down("Cmd", &[]));

        // Release L1 while R1 is still held: Cmd↑ confirms; R1 must not turn into a right click.
        let out = press(&mut mapper, &profile, r1, 0.004);
        assert_eq!(out.events, vec![key_up("Cmd", &[])]);
        assert!(!mapper.is_app_switching());
        assert!(press(&mut mapper, &profile, r1, 0.004).events.is_empty(), "R1 stays suppressed while held");
        // Releasing R1 clears the suppression without emitting anything.
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
        // A fresh R1 press is a normal Escape again.
        let out = press(&mut mapper, &profile, r1, 0.004);
        assert!(out.events.contains(&MapperEvent::KeyDown {
            key: "Escape".into(),
            modifiers: vec![]
        }));
        assert!(out.events.contains(&MapperEvent::KeyUp {
            key: "Escape".into(),
            modifiers: vec![]
        }));
    }

    #[test]
    fn app_switcher_circle_cancels_with_escape_and_releases_cmd() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;
        let circle = crate::protocol::Buttons::CIRCLE;

        press(&mut mapper, &profile, l1, 0.004);
        press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        assert!(mapper.is_app_switching());

        // Circle cancels: Escape↓ Escape↑ Cmd↑; Circle's own Escape binding is masked.
        let out = press(&mut mapper, &profile, l1.union(circle), 0.004);
        assert_eq!(
            out.events,
            vec![key_down("Escape", &[]), key_up("Escape", &[]), key_up("Cmd", &[])],
            "cancel must emit exactly one Escape pair and Cmd↑ (no extra Circle binding)"
        );
        assert!(!mapper.is_app_switching());
        assert_eq!(count_key_events(&out.events, "Cmd", false), 1);
        assert_eq!(count_key_events(&out.events, "Cmd", true), 0);

        // Circle and L1 remain suppressed until physically released.
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());

        // The normal Circle -> right click mapping works again after release.
        let out = press(&mut mapper, &profile, circle, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Right
                },
                MapperEvent::MouseUp {
                    button: MouseButton::Right
                },
            ]
        );
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
    }

    #[test]
    fn app_switcher_requires_step_press_edge_while_hold_is_down() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;

        // R1 pressed alone: normal Escape, never a switcher.
        let out = press(&mut mapper, &profile, r1, 0.004);
        assert_eq!(
            out.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                key_down("Escape", &[]),
                key_up("Escape", &[]),
            ]
        );
        assert!(!mapper.is_app_switching());

        // L1 pressed while R1 is already held is not a fresh step edge: no entry.
        let out = press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert!(out.events.is_empty(), "{:?}", out.events);
        assert!(!mapper.is_app_switching());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());

        // Hold L1 first, then press R1: now the step edge opens the switcher.
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &profile, l1.union(r1), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Cmd", &[]),
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(mapper.is_app_switching());
    }

    #[test]
    fn app_switcher_entry_releases_other_held_outputs_first() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;

        // Hold L2 (Fn + mic hold) first.
        let mut state = rest();
        state.l2 = 0.5;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.binding_mic_hold);
        assert!(out.events.contains(&key_down("Fn", &[])));

        state.buttons = l1;
        assert!(mapper.update(&state, &profile, 0.004).events.is_empty());
        // Enter: other held output (Fn) is released before Cmd↓.
        state.buttons = l1.union(r1);
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(
            out.events,
            vec![
                key_up("Fn", &[]),
                key_down("Cmd", &[]),
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(!out.binding_mic_hold, "mic hold is released with the other held outputs");
        assert!(mapper.is_app_switching());

        // Release L1 (keep L2 and R1 briefly): Cmd↑; L2 stays suppressed until released.
        state.buttons = r1;
        let out = mapper.update(&state, &profile, 0.004);
        assert_eq!(out.events, vec![key_up("Cmd", &[])]);
        assert!(!mapper.is_app_switching());
        state.l2 = 0.6;
        assert!(mapper.update(&state, &profile, 0.1).events.is_empty());

        // Release everything, then L2 works normally again.
        state.buttons = crate::protocol::Buttons::NONE;
        state.l2 = 0.0;
        assert!(mapper.update(&state, &profile, 0.004).events.is_empty());
        state.l2 = 0.5;
        let out = mapper.update(&state, &profile, 0.004);
        assert!(out.binding_mic_hold);
        assert_eq!(count_key_events(&out.events, "Fn", true), 1);
    }

    #[test]
    fn app_switcher_release_all_desktop_disable_toggle_protocol_and_profile_switch_clean_cmd() {
        let profile = default_profile_for_test();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;

        let enter = |mapper: &mut InputMapper| {
            press(mapper, &profile, l1, 0.004);
            let out = press(mapper, &profile, l1.union(r1), 0.004);
            assert!(out.events.contains(&key_down("Cmd", &[])));
            assert!(mapper.is_app_switching());
        };

        // 1) release_all() (disconnect) mid-switcher releases Cmd exactly once.
        let mut mapper = InputMapper::new();
        enter(&mut mapper);
        let events = mapper.release_all();
        assert_eq!(count_key_events(&events, "Cmd", false), 1, "{events:?}");
        assert_eq!(count_key_events(&events, "Cmd", true), 0, "{events:?}");
        assert!(events.contains(&key_up("Cmd", &[])));
        assert!(!mapper.is_app_switching());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
        assert!(mapper.release_all().is_empty());

        // 2) set_desktop_enabled(false) mid-switcher releases Cmd and clears the state.
        let mut mapper = InputMapper::new();
        enter(&mut mapper);
        let events = mapper.set_desktop_enabled(false);
        assert_eq!(events, vec![key_up("Cmd", &[])]);
        assert!(!mapper.desktop_enabled());
        assert!(!mapper.is_app_switching());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
        assert!(mapper.set_desktop_enabled(true).is_empty());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());

        // 3) ToggleDesktop (PS hold) while switching: ToggleDesktop + Cmd↑, no stuck Cmd.
        let mut mapper = InputMapper::new();
        enter(&mut mapper);
        assert!(press(&mut mapper, &profile, l1, 0.004).events.is_empty());
        let out = press(
            &mut mapper,
            &profile,
            l1.union(crate::protocol::Buttons::PS),
            0.004,
        );
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert_eq!(count_key_events(&out.events, "Cmd", false), 1, "{:?}", out.events);
        assert_eq!(count_key_events(&out.events, "Cmd", true), 0);
        assert!(!out.desktop_enabled);
        assert!(!mapper.is_app_switching());
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
        // Restore desktop control; R1 works normally again.
        let out = press(&mut mapper, &profile, crate::protocol::Buttons::PS, 0.004);
        assert!(out.events.contains(&MapperEvent::ToggleDesktop));
        assert!(press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
        let out = press(&mut mapper, &profile, r1, 0.004);
        assert!(out.events.contains(&key_down("Escape", &[])));

        // 4) Profile change removing the AppSwitcher binding releases Cmd and clears state.
        let mut mapper = InputMapper::new();
        enter(&mut mapper);
        let reduced = custom_profile(vec![Binding::new(
            InputId::Ps,
            GestureKind::Hold,
            Action::ToggleDesktop,
        )]);
        let mut held = rest();
        held.buttons = l1.union(r1);
        let out = mapper.update(&held, &reduced, 0.004);
        assert_eq!(out.events, vec![key_up("Cmd", &[])]);
        assert!(!mapper.is_app_switching());
        assert!(mapper.desktop_enabled());
        // Next ticks never emit a stale Cmd or switcher event.
        let out = press(&mut mapper, &reduced, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.is_empty());
        let out = press(&mut mapper, &reduced, crate::protocol::Buttons::NONE, 0.004);
        assert!(out.events.is_empty());
    }

    #[test]
    fn app_switcher_single_key_binding_custom_haptic_and_desktop_gate() {
        // A single-key AppSwitcher uses its input as both hold and step; no binding haptic
        // falls back to ScrollTick.
        let single = custom_profile(vec![Binding::new(
            InputId::Cross,
            GestureKind::Hold,
            Action::AppSwitcher,
        )]);
        let mut mapper = InputMapper::new();
        let cross = crate::protocol::Buttons::CROSS;
        let out = press(&mut mapper, &single, cross, 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Cmd", &[]),
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        assert!(mapper.is_app_switching());
        let state = mapper.app_switcher().unwrap();
        assert_eq!(state.hold_input, InputId::Cross);
        assert_eq!(state.step_input, InputId::Cross);
        // Held steady: no repeated entry/step.
        assert!(press(&mut mapper, &single, cross, 0.004).events.is_empty());
        let out = press(&mut mapper, &single, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(out.events, vec![key_up("Cmd", &[])]);
        assert!(!mapper.is_app_switching());

        // Chord binding with a custom entry haptic; steps still use ScrollTick.
        let custom = custom_profile(vec![Binding::chord(InputId::L1, InputId::R1, Action::AppSwitcher)
            .with_haptic(HapticCue::TapConfirm)]);
        let mut mapper = InputMapper::new();
        let l1 = crate::protocol::Buttons::L1;
        let r1 = crate::protocol::Buttons::R1;
        press(&mut mapper, &custom, l1, 0.004);
        let out = press(&mut mapper, &custom, l1.union(r1), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Cmd", &[]),
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::TapConfirm),
            ]
        );
        assert!(press(&mut mapper, &custom, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &custom, l1.union(r1), 0.004);
        assert_eq!(
            out.events,
            vec![
                key_down("Tab", &[]),
                key_up("Tab", &[]),
                MapperEvent::Haptic(HapticCue::ScrollTick),
            ]
        );
        let out = press(&mut mapper, &custom, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(out.events, vec![key_up("Cmd", &[])]);

        // Desktop control disabled: the switcher cannot open (no events, no Cmd).
        let mut mapper = InputMapper::with_desktop_enabled(false);
        assert!(press(&mut mapper, &custom, l1, 0.004).events.is_empty());
        let out = press(&mut mapper, &custom, l1.union(r1), 0.004);
        assert!(out.events.is_empty(), "{:?}", out.events);
        assert!(!mapper.is_app_switching());
        assert!(press(&mut mapper, &custom, crate::protocol::Buttons::NONE, 0.004)
            .events
            .is_empty());
    }

    #[test]
    fn default_cross_hold_gives_click_double_click_and_drag() {
        let profile = default_profile_for_test();
        let mut mapper = InputMapper::new();
        let cross = crate::protocol::Buttons::CROSS;

        // Zero-delay click: MouseDown on press, MouseUp on release.
        let down = press(&mut mapper, &profile, cross, 0.004);
        assert_eq!(
            down.events,
            vec![
                MapperEvent::Haptic(HapticCue::TapConfirm),
                MapperEvent::MouseDown {
                    button: MouseButton::Left
                },
            ]
        );
        let up = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(
            up.events,
            vec![MapperEvent::MouseUp {
                button: MouseButton::Left
            }]
        );

        // Double click: two press/release cycles produce two complete clicks.
        for _ in 0..2 {
            let down = press(&mut mapper, &profile, cross, 0.01);
            assert!(down.events.contains(&MapperEvent::MouseDown {
                button: MouseButton::Left
            }));
            let up = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.01);
            assert!(up.events.contains(&MapperEvent::MouseUp {
                button: MouseButton::Left
            }));
        }

        // Drag: hold Cross (button stays down), move the stick, release Cross.
        let down = press(&mut mapper, &profile, cross, 0.004);
        assert!(down.events.contains(&MapperEvent::MouseDown {
            button: MouseButton::Left
        }));
        let mut state = rest();
        state.buttons = cross;
        state.left_x = 1.0;
        let moved = mapper.update(&state, &profile, 0.1);
        assert!(moved.events.iter().any(|event| matches!(event, MapperEvent::MouseMove { .. })), "{:?}", moved.events);
        assert!(!moved.events.iter().any(|event| matches!(event, MapperEvent::MouseUp { .. })));
        // Still held: another tick keeps the button down.
        assert!(mapper.update(&state, &profile, 0.01).events.iter().all(|event| !matches!(event, MapperEvent::MouseUp { .. })));
        let up = press(&mut mapper, &profile, crate::protocol::Buttons::NONE, 0.004);
        assert_eq!(
            up.events,
            vec![MapperEvent::MouseUp {
                button: MouseButton::Left
            }]
        );
    }
}
