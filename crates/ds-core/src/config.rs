//! Configuration documents, strictly split into two files:
//!
//! - `preferences.json` — [`Preferences`]: language, launch/minimize behaviour, microphone
//!   policy, haptics, Bluetooth speaker and light settings.
//! - `profiles.json` — [`ProfilesConfig`]: the global [`Profile`] and per-app
//!   [`AppProfile`] overrides (including game passthrough).
//!
//! Every struct is `#[serde(default)]`, fields use snake_case names and unknown fields are
//! ignored, so a missing field, a partial UI save or a changed language value never rejects
//! the whole document. All enum values are snake_case (except the language tag, which uses
//! the canonical `"system" | "zh-Hans" | "en"` spelling). The JSON shapes match the UI
//! contracts:
//!
//! - [`TriggerEffectConfig`]: `{"mode": "linear", …}`;
//! - [`Action`]: `{"kind": "key_tap", …}`;
//! - [`InputId`]: `cross`, `l2`, `touchpad_left`, `dpad_up`, `fn_left`, `paddle_right`, …;
//! - [`GestureKind`]: `tap`, `hold`, `double_tap`, `chord`;
//! - [`HapticCue`]: `tap_confirm`, `scroll_tick`, `mic_open`, …;
//! - [`Binding`]: `{ input, gesture, chord_with, trigger_threshold, action, open_mic, haptic }`.

use std::fmt;
use std::path::Path;

use serde::de::{self, Deserializer, Visitor};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

use crate::haptic::HapticCue;
use crate::light::LightConfig;
use crate::mic_policy::MicPolicyConfig;
use crate::protocol::Buttons;
use crate::triggers::TriggerEffectConfig;

/// Errors from reading or writing a configuration document.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not access configuration file: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid configuration JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// UI/interface language. Serialized as `"system"`, `"zh-Hans"` or `"en"`.
///
/// Parsing is tolerant: missing or unrecognised values fall back to `system` rather than
/// rejecting the whole preferences file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Language {
    #[default]
    System,
    ZhHans,
    En,
}

impl Language {
    /// Canonical string stored in `preferences.json`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::ZhHans => "zh-Hans",
            Self::En => "en",
        }
    }

    /// Parse a language tag, accepting common aliases; `None` for unknown values.
    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
        match normalized.as_str() {
            "system" | "auto" | "default" => Some(Self::System),
            "zh-hans" | "zh" | "zh-cn" | "zh-sg" | "zh-hans-cn" | "chinese" => Some(Self::ZhHans),
            "en" | "en-us" | "en-gb" | "en-au" | "english" => Some(Self::En),
            _ => None,
        }
    }

    /// Parse with the tolerant fallback to [`Language::System`] used by serde.
    pub fn parse_lossy(value: &str) -> Self {
        Self::parse(value).unwrap_or(Self::System)
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Language {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LanguageVisitor;

        impl<'de> Visitor<'de> for LanguageVisitor {
            type Value = Language;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a language tag string or null")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                // Unknown values fall back to System instead of rejecting the document.
                Ok(Language::parse_lossy(value))
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(Language::parse_lossy(&value))
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(Language::System)
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(Language::System)
            }
        }

        deserializer.deserialize_any(LanguageVisitor)
    }
}

/// Every physical input the mapper can bind. There is deliberately **no blacklist**: any of
/// these may carry any gesture and action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputId {
    #[serde(alias = "Cross")]
    Cross,
    #[serde(alias = "Circle")]
    Circle,
    #[serde(alias = "Square")]
    Square,
    #[serde(alias = "Triangle")]
    Triangle,
    #[serde(alias = "L1")]
    L1,
    #[serde(alias = "R1")]
    R1,
    #[serde(alias = "L2")]
    L2,
    #[serde(alias = "R2")]
    R2,
    #[serde(alias = "L3")]
    L3,
    #[serde(alias = "R3")]
    R3,
    #[serde(alias = "Create")]
    Create,
    #[serde(alias = "Options")]
    Options,
    #[serde(alias = "PS", alias = "playstation")]
    Ps,
    #[serde(alias = "Touchpad")]
    Touchpad,
    #[serde(alias = "touchpadLeft", alias = "TouchpadLeft")]
    TouchpadLeft,
    #[serde(alias = "touchpadRight", alias = "TouchpadRight")]
    TouchpadRight,
    #[serde(alias = "Mute")]
    Mute,
    #[serde(alias = "dpadUp", alias = "DpadUp")]
    DpadUp,
    #[serde(alias = "dpadDown", alias = "DpadDown")]
    DpadDown,
    #[serde(alias = "dpadLeft", alias = "DpadLeft")]
    DpadLeft,
    #[serde(alias = "dpadRight", alias = "DpadRight")]
    DpadRight,
    #[serde(alias = "fnLeft", alias = "FnLeft")]
    FnLeft,
    #[serde(alias = "fnRight", alias = "FnRight")]
    FnRight,
    #[serde(alias = "paddleLeft", alias = "PaddleLeft")]
    PaddleLeft,
    #[serde(alias = "paddleRight", alias = "PaddleRight")]
    PaddleRight,
}

impl InputId {
    /// All 23 standard/Edge inputs plus the two touchpad half zones.
    pub const ALL: [InputId; 25] = [
        Self::Cross,
        Self::Circle,
        Self::Square,
        Self::Triangle,
        Self::L1,
        Self::R1,
        Self::L2,
        Self::R2,
        Self::L3,
        Self::R3,
        Self::Create,
        Self::Options,
        Self::Ps,
        Self::Touchpad,
        Self::TouchpadLeft,
        Self::TouchpadRight,
        Self::Mute,
        Self::DpadUp,
        Self::DpadDown,
        Self::DpadLeft,
        Self::DpadRight,
        Self::FnLeft,
        Self::FnRight,
        Self::PaddleLeft,
        Self::PaddleRight,
    ];

    /// The hardware button bitmask for this input. Touchpad half zones and triggers share
    /// their physical button bits; the mapper treats L2/R2 analog travel specially.
    pub const fn button(self) -> Buttons {
        match self {
            Self::Cross => Buttons::CROSS,
            Self::Circle => Buttons::CIRCLE,
            Self::Square => Buttons::SQUARE,
            Self::Triangle => Buttons::TRIANGLE,
            Self::L1 => Buttons::L1,
            Self::R1 => Buttons::R1,
            Self::L2 => Buttons::L2,
            Self::R2 => Buttons::R2,
            Self::L3 => Buttons::L3,
            Self::R3 => Buttons::R3,
            Self::Create => Buttons::CREATE,
            Self::Options => Buttons::OPTIONS,
            Self::Ps => Buttons::PS,
            Self::Touchpad => Buttons::TOUCHPAD,
            Self::TouchpadLeft | Self::TouchpadRight => Buttons::TOUCHPAD,
            Self::Mute => Buttons::MUTE,
            Self::DpadUp => Buttons::DPAD_UP,
            Self::DpadDown => Buttons::DPAD_DOWN,
            Self::DpadLeft => Buttons::DPAD_LEFT,
            Self::DpadRight => Buttons::DPAD_RIGHT,
            Self::FnLeft => Buttons::FN_LEFT,
            Self::FnRight => Buttons::FN_RIGHT,
            Self::PaddleLeft => Buttons::PADDLE_LEFT,
            Self::PaddleRight => Buttons::PADDLE_RIGHT,
        }
    }

    /// Whether this input is an analog trigger (L2/R2) whose threshold/hysteresis applies.
    pub const fn is_trigger(self) -> bool {
        matches!(self, Self::L2 | Self::R2)
    }

    /// Whether this is a synthetic touchpad-half zone generated from a single-finger tap.
    pub const fn is_touchpad_zone(self) -> bool {
        matches!(self, Self::TouchpadLeft | Self::TouchpadRight)
    }

    /// Whether this input is one of the four D-pad directions.
    pub const fn is_dpad(self) -> bool {
        matches!(self, Self::DpadUp | Self::DpadDown | Self::DpadLeft | Self::DpadRight)
    }

    /// Stable snake_case name (the same spelling used in JSON).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cross => "cross",
            Self::Circle => "circle",
            Self::Square => "square",
            Self::Triangle => "triangle",
            Self::L1 => "l1",
            Self::R1 => "r1",
            Self::L2 => "l2",
            Self::R2 => "r2",
            Self::L3 => "l3",
            Self::R3 => "r3",
            Self::Create => "create",
            Self::Options => "options",
            Self::Ps => "ps",
            Self::Touchpad => "touchpad",
            Self::TouchpadLeft => "touchpad_left",
            Self::TouchpadRight => "touchpad_right",
            Self::Mute => "mute",
            Self::DpadUp => "dpad_up",
            Self::DpadDown => "dpad_down",
            Self::DpadLeft => "dpad_left",
            Self::DpadRight => "dpad_right",
            Self::FnLeft => "fn_left",
            Self::FnRight => "fn_right",
            Self::PaddleLeft => "paddle_left",
            Self::PaddleRight => "paddle_right",
        }
    }
}

impl fmt::Display for InputId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a binding is triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GestureKind {
    /// A normal press (single press).
    #[default]
    #[serde(alias = "Tap")]
    Tap,
    /// Holding the input. With no competing Tap/DoubleTap binding on the same input it
    /// starts on the press edge with zero delay.
    #[serde(alias = "Hold")]
    Hold,
    /// Two presses within the double-tap window.
    #[serde(alias = "DoubleTap", alias = "doubletap", alias = "double-tap")]
    DoubleTap,
    /// Two inputs held together: the binding's own `input` plus `chord_with`.
    #[serde(alias = "Chord")]
    Chord,
}

/// Mouse button names used by mouse actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    #[serde(alias = "Left")]
    Left,
    #[serde(alias = "Right")]
    Right,
    #[serde(alias = "Middle")]
    Middle,
    #[serde(
        alias = "Back",
        alias = "button4",
        alias = "Button4",
        alias = "m4",
        alias = "M4",
        alias = "x1",
        alias = "X1"
    )]
    Back,
    #[serde(
        alias = "Forward",
        alias = "button5",
        alias = "Button5",
        alias = "m5",
        alias = "M5",
        alias = "x2",
        alias = "X2"
    )]
    Forward,
}

/// Media keys emitted by [`Action::Media`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKey {
    #[default]
    #[serde(alias = "playpause", alias = "play", alias = "PlayPause")]
    PlayPause,
    #[serde(alias = "next_track", alias = "Next")]
    Next,
    #[serde(alias = "previous", alias = "previous_track", alias = "Prev")]
    Prev,
    #[serde(alias = "volumeup", alias = "VolumeUp")]
    VolumeUp,
    #[serde(alias = "volumedown", alias = "VolumeDown")]
    VolumeDown,
    #[serde(alias = "Mute")]
    Mute,
}

/// What a binding does. Serialized with the internal tag `"kind"` and snake_case variant
/// names: `key_tap`, `key_hold`, `mouse_click`, `mouse_hold`, `media`, `app_switcher`,
/// `toggle_desktop`, `toggle_mic`, `none`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Press and release a key immediately.
    #[serde(alias = "keyTap")]
    KeyTap {
        #[serde(default)]
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Hold a key while the binding is active (released with the binding).
    #[serde(alias = "keyHold")]
    KeyHold {
        #[serde(default)]
        key: String,
        #[serde(default)]
        modifiers: Vec<String>,
    },
    /// Click a mouse button immediately.
    #[serde(alias = "mouseClick")]
    MouseClick {
        #[serde(default)]
        button: MouseButton,
    },
    /// Hold a mouse button while the binding is active (drag).
    #[serde(alias = "mouseHold")]
    MouseHold {
        #[serde(default)]
        button: MouseButton,
    },
    /// Press a media key.
    #[serde(alias = "Media")]
    Media {
        #[serde(default)]
        key: MediaKey,
    },
    /// Transient macOS application switcher (⌘+Tab). A chord binding holds
    /// `binding.input` (e.g. L1) as the `Cmd` modifier and steps with `binding.chord_with`
    /// (e.g. R1; D-pad right / left and Square also step, Circle cancels). A single-key
    /// binding uses its input as both hold and step.
    #[serde(alias = "appSwitcher", alias = "AppSwitcher")]
    AppSwitcher,
    /// Toggle desktop control (works even while desktop control is paused).
    #[serde(alias = "toggleDesktop", alias = "ToggleDesktop")]
    ToggleDesktop,
    /// Toggle the microphone (latched, with haptic and mouse/light feedback).
    #[serde(alias = "toggleMic", alias = "ToggleMic")]
    ToggleMic,
    /// Do nothing (useful for a binding that only opens the mic or plays a haptic).
    #[default]
    #[serde(alias = "None")]
    None,
}

impl Action {
    pub fn key_tap(key: impl Into<String>) -> Self {
        Self::KeyTap {
            key: key.into(),
            modifiers: Vec::new(),
        }
    }

    pub fn key_hold(key: impl Into<String>) -> Self {
        Self::KeyHold {
            key: key.into(),
            modifiers: Vec::new(),
        }
    }

    pub fn key_tap_with(key: impl Into<String>, modifiers: &[&str]) -> Self {
        Self::KeyTap {
            key: key.into(),
            modifiers: modifiers.iter().map(|m| (*m).to_string()).collect(),
        }
    }

    pub fn key_hold_with(key: impl Into<String>, modifiers: &[&str]) -> Self {
        Self::KeyHold {
            key: key.into(),
            modifiers: modifiers.iter().map(|m| (*m).to_string()).collect(),
        }
    }

    pub fn mouse_click(button: MouseButton) -> Self {
        Self::MouseClick { button }
    }

    pub fn mouse_hold(button: MouseButton) -> Self {
        Self::MouseHold { button }
    }

    pub fn media(key: MediaKey) -> Self {
        Self::Media { key }
    }

    /// Whether this action is the desktop-control toggle.
    pub fn is_toggle_desktop(&self) -> bool {
        matches!(self, Self::ToggleDesktop)
    }

    /// Whether this action drives the transient application switcher.
    pub fn is_app_switcher(&self) -> bool {
        matches!(self, Self::AppSwitcher)
    }
}

/// Normalize a key name to the canonical spelling shared with the UI.
///
/// Case-insensitive and tolerant of common aliases (`enter` -> `Return`, `esc` -> `Escape`,
/// `a` -> `A`, `f5` -> `F5`, `up` -> `ArrowUp`, ...). Unknown names are returned trimmed but
/// otherwise unchanged.
pub fn normalize_key_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "fn" | "function" | "globe" => Some("Fn"),
        "cmd" | "command" | "meta" | "super" | "win" | "windows" => Some("Cmd"),
        "shift" => Some("Shift"),
        "alt" | "option" | "opt" => Some("Alt"),
        "ctrl" | "control" => Some("Ctrl"),
        "return" | "enter" | "ret" => Some("Return"),
        "escape" | "esc" => Some("Escape"),
        "space" | "spacebar" | " " => Some("Space"),
        "tab" => Some("Tab"),
        "backspace" | "back" => Some("Backspace"),
        "delete" | "del" => Some("Delete"),
        "arrowup" | "up" | "uparrow" => Some("ArrowUp"),
        "arrowdown" | "down" | "downarrow" => Some("ArrowDown"),
        "arrowleft" | "left" | "leftarrow" => Some("ArrowLeft"),
        "arrowright" | "right" | "rightarrow" => Some("ArrowRight"),
        "home" => Some("Home"),
        "end" => Some("End"),
        "pageup" | "pgup" => Some("PageUp"),
        "pagedown" | "pgdn" => Some("PageDown"),
        "grave" | "backtick" | "`" => Some("Grave"),
        "minus" | "-" => Some("Minus"),
        "equal" | "=" => Some("Equal"),
        "leftbracket" | "bracketleft" | "[" => Some("LeftBracket"),
        "rightbracket" | "bracketright" | "]" => Some("RightBracket"),
        "backslash" | "\\" => Some("Backslash"),
        "semicolon" | ";" => Some("Semicolon"),
        "quote" | "'" => Some("Quote"),
        "comma" | "," => Some("Comma"),
        "period" | "." => Some("Period"),
        "slash" | "/" => Some("Slash"),
        _ => None,
    };
    if let Some(name) = canonical {
        return name.to_string();
    }
    if let Some(rest) = lower.strip_prefix('f') {
        if let Ok(number) = rest.parse::<u8>() {
            if (1..=12).contains(&number) {
                return format!("F{number}");
            }
        }
    }
    if lower.len() == 1 {
        let ch = lower.chars().next().unwrap_or_default();
        if ch.is_ascii_alphabetic() {
            return ch.to_ascii_uppercase().to_string();
        }
        if ch.is_ascii_digit() {
            return ch.to_string();
        }
    }
    trimmed.to_string()
}

/// Normalize modifier strings to the canonical lowercase set `cmd`, `shift`, `alt`, `ctrl`,
/// `fn` (accepting `command`/`meta`/`super`, `option`, `control`, uppercase, etc.), dropping
/// duplicates and preserving first-seen order. Unknown modifiers are kept lowercased.
pub fn normalize_modifiers(modifiers: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in modifiers {
        let lower = raw.trim().to_ascii_lowercase();
        let canonical = match lower.as_str() {
            "" => continue,
            "cmd" | "command" | "meta" | "super" | "win" | "windows" => "cmd".to_string(),
            "shift" => "shift".to_string(),
            "alt" | "option" | "opt" => "alt".to_string(),
            "ctrl" | "control" => "ctrl".to_string(),
            "fn" | "function" | "globe" => "fn".to_string(),
            _ => lower,
        };
        if !out.iter().any(|existing| existing == &canonical) {
            out.push(canonical);
        }
    }
    out
}

/// One input-to-action mapping. Any [`InputId`] can be used with any [`GestureKind`]; there
/// is no blacklist.
///
/// `id` is an opaque, stable UI key (for example `"default-l2-fn"`); it is preserved through
/// JSON round-trips and defaults to an empty string when absent, so older files without ids
/// still load. Bindings created with [`Binding::new`] start with an empty id; call
/// [`Binding::with_id`] when a stable key is needed.
///
/// `trigger_threshold` applies to L2/R2 only (analog travel 0..=1; default 0.35 when omitted,
/// hysteresis releases 0.08 earlier, floored at 0.05). `chord_with` is used only with
/// [`GestureKind::Chord`] (and is `None` for every other gesture in the shipped defaults).
/// `open_mic` asks the microphone policy to open the mic while the binding is active (hold
/// semantics for `Hold`/`Chord`, toggle semantics for `Tap`/`DoubleTap`). `haptic` plays a
/// cue when the binding fires.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Binding {
    /// Opaque stable UI identifier; preserved across round-trips, defaults to empty.
    pub id: String,
    #[serde(alias = "button")]
    pub input: InputId,
    pub gesture: GestureKind,
    pub chord_with: Option<InputId>,
    pub trigger_threshold: Option<f32>,
    pub action: Action,
    pub open_mic: bool,
    pub haptic: Option<HapticCue>,
}

impl Default for Binding {
    fn default() -> Self {
        Self {
            id: String::new(),
            input: InputId::Cross,
            gesture: GestureKind::Tap,
            chord_with: None,
            trigger_threshold: None,
            action: Action::None,
            open_mic: false,
            haptic: None,
        }
    }
}

impl Binding {
    pub fn new(input: InputId, gesture: GestureKind, action: Action) -> Self {
        Self {
            input,
            gesture,
            action,
            ..Self::default()
        }
    }

    /// A chord binding: `hold_input` is the modifier/hold key (for example L1 in the app
    /// switcher) and `step_input` is the second key of the chord (for example R1).
    pub fn chord(hold_input: InputId, step_input: InputId, action: Action) -> Self {
        Self {
            input: hold_input,
            gesture: GestureKind::Chord,
            chord_with: Some(step_input),
            action,
            ..Self::default()
        }
    }

    /// Set the opaque UI identifier (stable key used by the bindings editor).
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    pub fn with_chord(mut self, other: InputId) -> Self {
        self.gesture = GestureKind::Chord;
        self.chord_with = Some(other);
        self
    }

    pub fn with_threshold(mut self, threshold: f32) -> Self {
        self.trigger_threshold = Some(threshold);
        self
    }

    pub fn with_open_mic(mut self, open_mic: bool) -> Self {
        self.open_mic = open_mic;
        self
    }

    pub fn with_haptic(mut self, cue: HapticCue) -> Self {
        self.haptic = Some(cue);
        self
    }
}

/// Left-stick pointer and right-stick scroll configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StickMouseConfig {
    pub enabled: bool,
    /// Pointer speed in pixels per second at full stick deflection.
    pub sensitivity: f32,
    /// Radial dead zone (0..=0.9; default 0.12).
    pub deadzone: f32,
    /// Power curve applied to the post-deadzone magnitude (default 1.8).
    pub acceleration: f32,
    /// Scroll speed in wheel units per second at full right-stick deflection.
    pub scroll_speed: f32,
    /// Invert both scroll axes so content follows the stick like a touch surface.
    pub natural_scroll: bool,
}

impl Default for StickMouseConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sensitivity: 1200.0,
            deadzone: 0.12,
            acceleration: 1.8,
            scroll_speed: 12.0,
            natural_scroll: true,
        }
    }
}

/// Single-finger touchpad movement and tap-click configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchpadConfig {
    pub enabled: bool,
    /// Pointer movement multiplier applied to touchpad deltas (default 1.0).
    pub sensitivity: f32,
    /// Split taps: left half emits `TouchpadLeft`, right half emits `TouchpadRight`. When
    /// false the whole pad emits `TouchpadLeft`.
    pub split_click: bool,
}

impl Default for TouchpadConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sensitivity: 1.0,
            split_click: true,
        }
    }
}

/// A complete controller mapping profile: triggers, stick mouse, touchpad and bindings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub left_trigger: TriggerEffectConfig,
    pub right_trigger: TriggerEffectConfig,
    pub stick_mouse: StickMouseConfig,
    pub touchpad: TouchpadConfig,
    pub bindings: Vec<Binding>,
}

impl Default for Profile {
    fn default() -> Self {
        default_profile()
    }
}

/// A per-application profile entry. `passthrough: true` means game passthrough: the runtime
/// releases exclusive access and turns custom triggers off so the game drives the pad.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppProfile {
    pub bundle_id: String,
    pub name: String,
    pub passthrough: bool,
    #[serde(alias = "profile")]
    pub override_profile: Option<Profile>,
}

/// `profiles.json`: the global profile plus per-app overrides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilesConfig {
    pub global: Profile,
    pub apps: Vec<AppProfile>,
}

impl Default for ProfilesConfig {
    fn default() -> Self {
        default_profiles()
    }
}

impl ProfilesConfig {
    /// Find an app entry by bundle id.
    pub fn app(&self, bundle_id: &str) -> Option<&AppProfile> {
        self.apps.iter().find(|app| app.bundle_id == bundle_id)
    }

    /// Resolve the profile and passthrough state for an optional frontmost bundle id.
    /// An app's `override_profile` replaces the global profile completely when present.
    pub fn resolve(&self, bundle_id: Option<&str>) -> (&Profile, bool) {
        if let Some(id) = bundle_id {
            if let Some(app) = self.app(id) {
                let profile = app.override_profile.as_ref().unwrap_or(&self.global);
                return (profile, app.passthrough);
            }
        }
        (&self.global, false)
    }
}

/// `preferences.json`: application-wide preferences, separate from controller profiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub language: Language,
    pub launch_at_login: bool,
    pub minimize_to_tray: bool,
    pub mic_policy: MicPolicyConfig,
    pub haptic_enabled: bool,
    pub haptic_gain: f32,
    /// Automatically enlarge the macOS mouse cursor while the controller moves the pointer,
    /// then restore the original size once physical mouse/trackpad control is detected.
    pub cursor_boost_enabled: bool,
    /// Linear cursor scale multiplier applied while controller-boosted (e.g. `2.0` = 2× width & height).
    pub cursor_boost_scale: f32,
    pub bt_speaker_enabled: bool,
    /// Power the controller off over Bluetooth after it has been left unused.
    pub idle_power_off_enabled: bool,
    /// Minutes without use before that happens; see [`crate::idle::idle_power_off_timeout`].
    pub idle_power_off_minutes: u32,
    pub light: LightConfig,
}

impl Default for Preferences {
    fn default() -> Self {
        default_preferences()
    }
}

/// Default preferences (everything the UI needs on first launch).
pub fn default_preferences() -> Preferences {
    Preferences {
        language: Language::System,
        launch_at_login: false,
        minimize_to_tray: true,
        mic_policy: MicPolicyConfig::default(),
        haptic_enabled: true,
        haptic_gain: 1.0,
        cursor_boost_enabled: true,
        cursor_boost_scale: 2.0,
        bt_speaker_enabled: false,
        idle_power_off_enabled: true,
        idle_power_off_minutes: crate::idle::IDLE_POWER_OFF_DEFAULT_MINUTES,
        light: LightConfig::default(),
    }
}

/// The shipped bindings: an office-friendly default layout with no input blacklist.
///
/// - L2: Hold -> Fn (with `open_mic` and the MicOpen cue), threshold 0.35;
/// - R2: Tap -> Return (with the WallClick cue), threshold 0.90;
/// - Cross: Hold -> left mouse button (`MouseDown` on press, `MouseUp` on release: zero-delay
///   click / double-click, and drag while held);
/// - L1 + R1 chord -> transient application switcher (⌘+Tab; L1 holds Cmd, R1 steps, see
///   [`Action::AppSwitcher`]); L1 has no single-key binding so it is a conflict-free left-hand
///   modifier;
/// - L1 transient edit/navigation combos (all with the `TapConfirm` cue): Cross copy (`⌘C`),
///   Circle paste (`⌘V`), Square cut (`⌘X`), Triangle select all (`⌘A`), D-pad left mouse Back,
///   D-pad right mouse Forward, D-pad down undo (`⌘Z`), D-pad up redo (`⇧⌘Z`);
/// - Circle right click, Square Backspace, Triangle Space, R1 Escape;
/// - D-pad arrows; touchpad left/right halves click left/right;
/// - Mute toggles the mic; PS hold toggles desktop control.
pub fn default_bindings() -> Vec<Binding> {
    vec![
        Binding::new(InputId::L2, GestureKind::Hold, Action::key_hold("Fn"))
            .with_id("default-l2-fn")
            .with_threshold(0.35)
            .with_open_mic(true)
            .with_haptic(HapticCue::MicOpen),
        Binding::new(InputId::R2, GestureKind::Tap, Action::key_tap("Return"))
            .with_id("default-r2-return")
            .with_threshold(0.90)
            .with_haptic(HapticCue::WallClick),
        Binding::new(
            InputId::Cross,
            GestureKind::Hold,
            Action::mouse_hold(MouseButton::Left),
        )
        .with_id("default-cross-left-click")
        .with_haptic(HapticCue::TapConfirm),
        Binding::new(
            InputId::Circle,
            GestureKind::Tap,
            Action::mouse_click(MouseButton::Right),
        )
        .with_id("default-circle-right-click")
        .with_haptic(HapticCue::TapConfirm),
        Binding::new(InputId::Square, GestureKind::Tap, Action::key_tap("Backspace"))
            .with_id("default-square-backspace")
            .with_haptic(HapticCue::TapConfirm),
        Binding::new(InputId::Triangle, GestureKind::Tap, Action::key_tap("Space"))
            .with_id("default-triangle-space")
            .with_haptic(HapticCue::TapConfirm),
        Binding::new(InputId::R1, GestureKind::Tap, Action::key_tap("Escape"))
            .with_id("default-r1-escape")
            .with_haptic(HapticCue::TapConfirm),
        Binding::chord(InputId::L1, InputId::R1, Action::AppSwitcher)
            .with_id("default-l1-r1-app-switcher")
            .with_haptic(HapticCue::ScrollTick),
        Binding::chord(
            InputId::L1,
            InputId::Cross,
            Action::KeyTap {
                key: "C".into(),
                modifiers: vec!["cmd".into()],
            },
        )
        .with_id("default-l1-cross-copy")
        .with_haptic(HapticCue::TapConfirm),
        Binding::chord(
            InputId::L1,
            InputId::Circle,
            Action::KeyTap {
                key: "V".into(),
                modifiers: vec!["cmd".into()],
            },
        )
        .with_id("default-l1-circle-paste")
        .with_haptic(HapticCue::TapConfirm),
        Binding::chord(
            InputId::L1,
            InputId::Square,
            Action::KeyTap {
                key: "X".into(),
                modifiers: vec!["cmd".into()],
            },
        )
        .with_id("default-l1-square-cut")
        .with_haptic(HapticCue::TapConfirm),
        Binding::chord(
            InputId::L1,
            InputId::Triangle,
            Action::KeyTap {
                key: "A".into(),
                modifiers: vec!["cmd".into()],
            },
        )
        .with_id("default-l1-triangle-select-all")
        .with_haptic(HapticCue::TapConfirm),
        Binding::chord(
            InputId::L1,
            InputId::DpadLeft,
            Action::mouse_click(MouseButton::Back),
        )
        .with_id("default-l1-dpad-left-back")
        .with_haptic(HapticCue::TapConfirm),
        Binding::chord(
            InputId::L1,
            InputId::DpadRight,
            Action::mouse_click(MouseButton::Forward),
        )
        .with_id("default-l1-dpad-right-forward")
        .with_haptic(HapticCue::TapConfirm),
        Binding::chord(
            InputId::L1,
            InputId::DpadDown,
            Action::KeyTap {
                key: "Z".into(),
                modifiers: vec!["cmd".into()],
            },
        )
        .with_id("default-l1-dpad-down-undo")
        .with_haptic(HapticCue::TapConfirm),
        Binding::chord(
            InputId::L1,
            InputId::DpadUp,
            Action::KeyTap {
                key: "Z".into(),
                modifiers: vec!["shift".into(), "cmd".into()],
            },
        )
        .with_id("default-l1-dpad-up-redo")
        .with_haptic(HapticCue::TapConfirm),
        Binding::new(InputId::DpadUp, GestureKind::Tap, Action::key_tap("ArrowUp"))
            .with_id("default-dpad-up"),
        Binding::new(InputId::DpadDown, GestureKind::Tap, Action::key_tap("ArrowDown"))
            .with_id("default-dpad-down"),
        Binding::new(InputId::DpadLeft, GestureKind::Tap, Action::key_tap("ArrowLeft"))
            .with_id("default-dpad-left"),
        Binding::new(InputId::DpadRight, GestureKind::Tap, Action::key_tap("ArrowRight"))
            .with_id("default-dpad-right"),
        Binding::new(
            InputId::TouchpadLeft,
            GestureKind::Tap,
            Action::mouse_click(MouseButton::Left),
        )
        .with_id("default-touchpad-left-click")
        .with_haptic(HapticCue::TapConfirm),
        Binding::new(
            InputId::TouchpadRight,
            GestureKind::Tap,
            Action::mouse_click(MouseButton::Right),
        )
        .with_id("default-touchpad-right-click")
        .with_haptic(HapticCue::TapConfirm),
        Binding::new(InputId::Mute, GestureKind::Tap, Action::ToggleMic)
            .with_id("default-mute-toggle-mic")
            .with_haptic(HapticCue::MicOpen),
        Binding::new(InputId::Ps, GestureKind::Hold, Action::ToggleDesktop)
            .with_id("default-ps-toggle-desktop")
            .with_haptic(HapticCue::ProfileSwitch),
    ]
}

/// The shipped global profile.
pub fn default_profile() -> Profile {
    Profile {
        left_trigger: TriggerEffectConfig::soft_damping(),
        right_trigger: TriggerEffectConfig::safety_wall(),
        stick_mouse: StickMouseConfig::default(),
        touchpad: TouchpadConfig::default(),
        bindings: default_bindings(),
    }
}

/// The shipped `profiles.json` (global profile, no per-app overrides).
pub fn default_profiles() -> ProfilesConfig {
    ProfilesConfig {
        global: default_profile(),
        apps: Vec::new(),
    }
}

fn write_json<T: Serialize>(value: &T, path: &Path) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    std::fs::write(path, text)?;
    Ok(())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, ConfigError> {
    let text = std::fs::read_to_string(path)?;
    Ok(serde_json::from_str(&text)?)
}

fn read_json_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> Result<T, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(ConfigError::Io(error)),
    }
}

impl Preferences {
    /// Parse `preferences.json` text (missing fields default; unknown language falls back).
    pub fn from_json_str(text: &str) -> Result<Self, ConfigError> {
        Ok(serde_json::from_str(text)?)
    }

    /// Pretty-printed JSON for `preferences.json`.
    pub fn to_json_string(&self) -> Result<String, ConfigError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Load `preferences.json`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        read_json(path.as_ref())
    }

    /// Load `preferences.json`, or the defaults when the file does not exist yet.
    pub fn load_or_default(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        read_json_or_default(path.as_ref())
    }

    /// Save `preferences.json` (creating parent directories, trailing newline).
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        write_json(self, path.as_ref())
    }
}

impl ProfilesConfig {
    /// Parse `profiles.json` text (missing fields default; unknown fields are ignored).
    pub fn from_json_str(text: &str) -> Result<Self, ConfigError> {
        Ok(serde_json::from_str(text)?)
    }

    /// Pretty-printed JSON for `profiles.json`.
    pub fn to_json_string(&self) -> Result<String, ConfigError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Load `profiles.json`.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        read_json(path.as_ref())
    }

    /// Load `profiles.json`, or the defaults when the file does not exist yet.
    pub fn load_or_default(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        read_json_or_default(path.as_ref())
    }

    /// Save `profiles.json` (creating parent directories, trailing newline).
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        write_json(self, path.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(file: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("ds-core-test-{}-{nanos}", std::process::id())).join(file)
    }

    #[test]
    fn default_preferences_have_expected_values() {
        let prefs = default_preferences();
        assert_eq!(prefs, Preferences::default());
        assert_eq!(prefs.language, Language::System);
        assert!(!prefs.launch_at_login);
        assert!(prefs.minimize_to_tray);
        assert_eq!(prefs.mic_policy, MicPolicyConfig::default());
        assert!(prefs.haptic_enabled);
        assert_eq!(prefs.haptic_gain, 1.0);
        assert!(prefs.cursor_boost_enabled);
        assert_eq!(prefs.cursor_boost_scale, 2.0);
        assert!(!prefs.bt_speaker_enabled);
        assert!(prefs.idle_power_off_enabled);
        assert_eq!(prefs.idle_power_off_minutes, 10);
        assert_eq!(prefs.light, LightConfig::default());
        assert_eq!(prefs.language.as_str(), "system");
    }

    #[test]
    fn default_profiles_match_the_office_layout() {
        let profiles = default_profiles();
        assert_eq!(profiles, ProfilesConfig::default());
        assert!(profiles.apps.is_empty());
        let profile = &profiles.global;
        assert_eq!(profile.left_trigger, TriggerEffectConfig::Linear { start: 1, strength: 2 });
        assert_eq!(
            profile.right_trigger,
            TriggerEffectConfig::Weapon {
                start: 3,
                end: 6,
                strength: 8
            }
        );
        assert_eq!(profile.stick_mouse, StickMouseConfig::default());
        assert_eq!(profile.touchpad, TouchpadConfig::default());
        assert_eq!(profile.bindings, default_bindings());
        assert_eq!(Profile::default(), default_profile());
        // Every shipped binding has a stable, unique UI id.
        let ids: Vec<&str> = profile.bindings.iter().map(|b| b.id.as_str()).collect();
        assert!(ids.iter().all(|id| !id.is_empty()));
        let unique: std::collections::HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "duplicate default binding ids: {ids:?}");
        assert_eq!(
            ids,
            vec![
                "default-l2-fn",
                "default-r2-return",
                "default-cross-left-click",
                "default-circle-right-click",
                "default-square-backspace",
                "default-triangle-space",
                "default-r1-escape",
                "default-l1-r1-app-switcher",
                "default-l1-cross-copy",
                "default-l1-circle-paste",
                "default-l1-square-cut",
                "default-l1-triangle-select-all",
                "default-l1-dpad-left-back",
                "default-l1-dpad-right-forward",
                "default-l1-dpad-down-undo",
                "default-l1-dpad-up-redo",
                "default-dpad-up",
                "default-dpad-down",
                "default-dpad-left",
                "default-dpad-right",
                "default-touchpad-left-click",
                "default-touchpad-right-click",
                "default-mute-toggle-mic",
                "default-ps-toggle-desktop",
            ]
        );

        let find = |input: InputId, gesture: GestureKind| {
            profile
                .bindings
                .iter()
                .find(|b| b.input == input && b.gesture == gesture)
                .unwrap_or_else(|| panic!("missing {input:?} {gesture:?}"))
        };
        let l2 = find(InputId::L2, GestureKind::Hold);
        assert_eq!(l2.trigger_threshold, Some(0.35));
        assert_eq!(l2.action, Action::KeyHold { key: "Fn".into(), modifiers: vec![] });
        assert!(l2.open_mic);
        assert_eq!(l2.haptic, Some(HapticCue::MicOpen));
        assert_eq!(l2.chord_with, None);

        let r2 = find(InputId::R2, GestureKind::Tap);
        assert_eq!(r2.trigger_threshold, Some(0.90));
        assert_eq!(r2.action, Action::KeyTap { key: "Return".into(), modifiers: vec![] });
        assert!(!r2.open_mic);
        assert_eq!(r2.haptic, Some(HapticCue::WallClick));
        assert_eq!(r2.chord_with, None);

        assert_eq!(
            find(InputId::Cross, GestureKind::Hold).action,
            Action::MouseHold { button: MouseButton::Left }
        );
        let cross = find(InputId::Cross, GestureKind::Hold);
        assert_eq!(cross.haptic, Some(HapticCue::TapConfirm));
        assert_eq!(cross.id, "default-cross-left-click");
        assert_eq!(cross.chord_with, None);
        assert_eq!(cross.trigger_threshold, None);
        assert_eq!(
            find(InputId::Circle, GestureKind::Tap).action,
            Action::MouseClick { button: MouseButton::Right }
        );
        assert_eq!(
            find(InputId::Square, GestureKind::Tap).action,
            Action::KeyTap { key: "Backspace".into(), modifiers: vec![] }
        );
        assert_eq!(
            find(InputId::Triangle, GestureKind::Tap).action,
            Action::KeyTap { key: "Space".into(), modifiers: vec![] }
        );
        // L1 is completely free of single-key bindings: it only participates in chords as
        // the held modifier (the app switcher and the transient edit/navigation layer).
        assert!(
            !profile
                .bindings
                .iter()
                .any(|binding| binding.input == InputId::L1 && binding.gesture != GestureKind::Chord),
            "L1 must not have a single-key binding"
        );
        let switcher = profile
            .bindings
            .iter()
            .find(|binding| binding.input == InputId::L1 && binding.gesture == GestureKind::Chord)
            .expect("L1+R1 app switcher chord");
        assert_eq!(switcher.id, "default-l1-r1-app-switcher");
        assert_eq!(switcher.chord_with, Some(InputId::R1));
        assert_eq!(switcher.action, Action::AppSwitcher);
        assert_eq!(switcher.haptic, Some(HapticCue::ScrollTick));
        assert!(!switcher.open_mic);
        assert_eq!(switcher.trigger_threshold, None);

        let l1_chords: &[(&str, InputId, Action)] = &[
            (
                "default-l1-cross-copy",
                InputId::Cross,
                Action::KeyTap {
                    key: "C".into(),
                    modifiers: vec!["cmd".into()],
                },
            ),
            (
                "default-l1-circle-paste",
                InputId::Circle,
                Action::KeyTap {
                    key: "V".into(),
                    modifiers: vec!["cmd".into()],
                },
            ),
            (
                "default-l1-square-cut",
                InputId::Square,
                Action::KeyTap {
                    key: "X".into(),
                    modifiers: vec!["cmd".into()],
                },
            ),
            (
                "default-l1-triangle-select-all",
                InputId::Triangle,
                Action::KeyTap {
                    key: "A".into(),
                    modifiers: vec!["cmd".into()],
                },
            ),
            (
                "default-l1-dpad-left-back",
                InputId::DpadLeft,
                Action::MouseClick {
                    button: MouseButton::Back,
                },
            ),
            (
                "default-l1-dpad-right-forward",
                InputId::DpadRight,
                Action::MouseClick {
                    button: MouseButton::Forward,
                },
            ),
            (
                "default-l1-dpad-down-undo",
                InputId::DpadDown,
                Action::KeyTap {
                    key: "Z".into(),
                    modifiers: vec!["cmd".into()],
                },
            ),
            (
                "default-l1-dpad-up-redo",
                InputId::DpadUp,
                Action::KeyTap {
                    key: "Z".into(),
                    modifiers: vec!["shift".into(), "cmd".into()],
                },
            ),
        ];
        for (id, partner, action) in l1_chords {
            let binding = profile
                .bindings
                .iter()
                .find(|binding| binding.id == *id)
                .unwrap_or_else(|| panic!("missing default binding {id}"));
            assert_eq!(binding.input, InputId::L1);
            assert_eq!(binding.gesture, GestureKind::Chord);
            assert_eq!(binding.chord_with, Some(*partner));
            assert_eq!(&binding.action, action);
            assert_eq!(binding.haptic, Some(HapticCue::TapConfirm));
            assert!(!binding.open_mic);
            assert_eq!(binding.trigger_threshold, None);
        }
        assert_eq!(
            profile
                .bindings
                .iter()
                .filter(|binding| binding.input == InputId::L1 && binding.gesture == GestureKind::Chord)
                .count(),
            9,
            "L1 carries the app switcher plus eight transient edit/navigation chords"
        );
        assert_eq!(
            find(InputId::R1, GestureKind::Tap).action,
            Action::KeyTap { key: "Escape".into(), modifiers: vec![] }
        );
        assert_eq!(
            find(InputId::DpadUp, GestureKind::Tap).action,
            Action::KeyTap { key: "ArrowUp".into(), modifiers: vec![] }
        );
        assert_eq!(
            find(InputId::DpadDown, GestureKind::Tap).action,
            Action::KeyTap { key: "ArrowDown".into(), modifiers: vec![] }
        );
        assert_eq!(
            find(InputId::DpadLeft, GestureKind::Tap).action,
            Action::KeyTap { key: "ArrowLeft".into(), modifiers: vec![] }
        );
        assert_eq!(
            find(InputId::DpadRight, GestureKind::Tap).action,
            Action::KeyTap { key: "ArrowRight".into(), modifiers: vec![] }
        );
        assert_eq!(
            find(InputId::TouchpadLeft, GestureKind::Tap).action,
            Action::MouseClick { button: MouseButton::Left }
        );
        assert_eq!(
            find(InputId::TouchpadRight, GestureKind::Tap).action,
            Action::MouseClick { button: MouseButton::Right }
        );
        assert_eq!(find(InputId::Mute, GestureKind::Tap).action, Action::ToggleMic);
        assert_eq!(find(InputId::Ps, GestureKind::Hold).action, Action::ToggleDesktop);

        // Every shipped binding obeys the chord invariant and only L2/R2 carry thresholds.
        for binding in &profile.bindings {
            assert_eq!(binding.gesture == GestureKind::Chord, binding.chord_with.is_some());
            if !binding.input.is_trigger() {
                assert_eq!(binding.trigger_threshold, None, "{binding:?}");
            }
            if binding.action.is_toggle_desktop() {
                assert_eq!(binding.gesture, GestureKind::Hold);
            }
        }
    }

    #[test]
    fn every_input_supports_every_gesture_and_action_without_a_blacklist() {
        assert_eq!(InputId::ALL.len(), 25);
        let mut seen_names = std::collections::HashSet::new();
        for input in InputId::ALL {
            assert!(seen_names.insert(input.as_str()), "duplicate name for {input:?}");
            let json = serde_json::to_string(&input).unwrap();
            assert_eq!(json, format!("\"{}\"", input.as_str()));
            assert_eq!(serde_json::from_str::<InputId>(&json).unwrap(), input);
            // The physical bit exists for every input (touchpad zones share the pad button).
            assert!(!input.button().is_empty());

            // A binding for each input round-trips.
            let binding = Binding::new(input, GestureKind::Hold, Action::key_hold("Fn"));
            let json = serde_json::to_string(&binding).unwrap();
            assert_eq!(serde_json::from_str::<Binding>(&json).unwrap(), binding);

            // Any input can also be the chord partner.
            let chord = Binding::new(InputId::Cross, GestureKind::Chord, Action::ToggleMic)
                .with_chord(input)
                .with_haptic(HapticCue::TapConfirm);
            let json = serde_json::to_string(&chord).unwrap();
            assert_eq!(serde_json::from_str::<Binding>(&json).unwrap(), chord);
        }
        for (input, expected) in [
            (InputId::Cross, Buttons::CROSS),
            (InputId::Circle, Buttons::CIRCLE),
            (InputId::Square, Buttons::SQUARE),
            (InputId::Triangle, Buttons::TRIANGLE),
            (InputId::L1, Buttons::L1),
            (InputId::R1, Buttons::R1),
            (InputId::L2, Buttons::L2),
            (InputId::R2, Buttons::R2),
            (InputId::L3, Buttons::L3),
            (InputId::R3, Buttons::R3),
            (InputId::Create, Buttons::CREATE),
            (InputId::Options, Buttons::OPTIONS),
            (InputId::Ps, Buttons::PS),
            (InputId::Touchpad, Buttons::TOUCHPAD),
            (InputId::Mute, Buttons::MUTE),
            (InputId::DpadUp, Buttons::DPAD_UP),
            (InputId::DpadDown, Buttons::DPAD_DOWN),
            (InputId::DpadLeft, Buttons::DPAD_LEFT),
            (InputId::DpadRight, Buttons::DPAD_RIGHT),
            (InputId::FnLeft, Buttons::FN_LEFT),
            (InputId::FnRight, Buttons::FN_RIGHT),
            (InputId::PaddleLeft, Buttons::PADDLE_LEFT),
            (InputId::PaddleRight, Buttons::PADDLE_RIGHT),
        ] {
            assert_eq!(input.button(), expected, "{input:?}");
        }
        assert!(InputId::L2.is_trigger() && InputId::R2.is_trigger());
        assert!(!InputId::Cross.is_trigger());
        assert!(InputId::TouchpadLeft.is_touchpad_zone());
        assert!(!InputId::Touchpad.is_touchpad_zone());
        for action in [
            Action::ToggleDesktop,
            Action::ToggleMic,
            Action::AppSwitcher,
            Action::None,
            Action::key_tap("Return"),
            Action::key_hold("Fn"),
            Action::mouse_click(MouseButton::Left),
            Action::mouse_hold(MouseButton::Right),
            Action::media(MediaKey::PlayPause),
        ] {
            for gesture in [GestureKind::Tap, GestureKind::Hold, GestureKind::DoubleTap] {
                let binding = Binding::new(InputId::PaddleLeft, gesture, action.clone());
                let json = serde_json::to_string(&binding).unwrap();
                assert_eq!(serde_json::from_str::<Binding>(&json).unwrap(), binding);
            }
        }
    }

    #[test]
    fn action_json_uses_kind_tag_and_media_values() {
        let cases: [(Action, &str); 9] = [
            (
                Action::KeyTap { key: "Return".into(), modifiers: vec![] },
                r#"{"kind":"key_tap","key":"Return","modifiers":[]}"#,
            ),
            (
                Action::KeyHold { key: "Fn".into(), modifiers: vec!["cmd".into(), "shift".into()] },
                r#"{"kind":"key_hold","key":"Fn","modifiers":["cmd","shift"]}"#,
            ),
            (
                Action::MouseClick { button: MouseButton::Left },
                r#"{"kind":"mouse_click","button":"left"}"#,
            ),
            (
                Action::MouseHold { button: MouseButton::Middle },
                r#"{"kind":"mouse_hold","button":"middle"}"#,
            ),
            (Action::Media { key: MediaKey::Next }, r#"{"kind":"media","key":"next"}"#),
            (Action::ToggleDesktop, r#"{"kind":"toggle_desktop"}"#),
            (Action::ToggleMic, r#"{"kind":"toggle_mic"}"#),
            (Action::AppSwitcher, r#"{"kind":"app_switcher"}"#),
            (Action::None, r#"{"kind":"none"}"#),
        ];
        for (action, expected) in cases {
            let value: serde_json::Value = serde_json::to_value(&action).unwrap();
            let expected_value: serde_json::Value = serde_json::from_str(expected).unwrap();
            assert_eq!(value, expected_value);
            assert_eq!(value["kind"], expected_value["kind"]);
            assert!(value.get("type").is_none(), "must use kind, not type");
            assert_eq!(serde_json::from_str::<Action>(expected).unwrap(), action);
        }
        assert_eq!(Action::default(), Action::None);
        assert!(Action::AppSwitcher.is_app_switcher());
        assert!(!Action::ToggleMic.is_app_switcher());
        assert!(Action::ToggleDesktop.is_toggle_desktop());
        let alias: Action = serde_json::from_str(r#"{"kind":"appSwitcher"}"#).unwrap();
        assert_eq!(alias, Action::AppSwitcher);
        // Media key spellings from the UI contract.
        for (key, expected) in [
            (MediaKey::PlayPause, "play_pause"),
            (MediaKey::Next, "next"),
            (MediaKey::Prev, "prev"),
            (MediaKey::VolumeUp, "volume_up"),
            (MediaKey::VolumeDown, "volume_down"),
            (MediaKey::Mute, "mute"),
        ] {
            assert_eq!(serde_json::to_string(&key).unwrap(), format!("\"{expected}\""));
            assert_eq!(serde_json::from_str::<MediaKey>(&format!("\"{expected}\"")).unwrap(), key);
        }
        assert_eq!(serde_json::from_str::<MediaKey>("\"previous\"").unwrap(), MediaKey::Prev);
        // Missing fields inside an action default instead of rejecting it.
        let partial: Action = serde_json::from_str(r#"{"kind":"key_tap","key":"A"}"#).unwrap();
        assert_eq!(partial, Action::KeyTap { key: "A".into(), modifiers: vec![] });
        let partial: Action = serde_json::from_str(r#"{"kind":"mouse_click"}"#).unwrap();
        assert_eq!(partial, Action::MouseClick { button: MouseButton::Left });
        let partial: Action = serde_json::from_str(r#"{"kind":"media"}"#).unwrap();
        assert_eq!(partial, Action::Media { key: MediaKey::PlayPause });
        // Camel-case aliases accepted too.
        let camel: Action = serde_json::from_str(r#"{"kind":"keyTap","key":"Return"}"#).unwrap();
        assert_eq!(camel, Action::KeyTap { key: "Return".into(), modifiers: vec![] });
    }

    #[test]
    fn mouse_button_and_gesture_and_haptic_serde() {
        assert_eq!(serde_json::to_string(&MouseButton::Left).unwrap(), "\"left\"");
        assert_eq!(serde_json::to_string(&MouseButton::Right).unwrap(), "\"right\"");
        assert_eq!(serde_json::to_string(&MouseButton::Middle).unwrap(), "\"middle\"");
        assert_eq!(serde_json::to_string(&MouseButton::Back).unwrap(), "\"back\"");
        assert_eq!(serde_json::to_string(&MouseButton::Forward).unwrap(), "\"forward\"");
        assert_eq!(serde_json::from_str::<MouseButton>("\"Right\"").unwrap(), MouseButton::Right);
        assert_eq!(serde_json::from_str::<MouseButton>("\"back\"").unwrap(), MouseButton::Back);
        assert_eq!(serde_json::from_str::<MouseButton>("\"forward\"").unwrap(), MouseButton::Forward);
        for alias in ["Back", "button4", "Button4", "m4", "M4", "x1", "X1"] {
            assert_eq!(
                serde_json::from_str::<MouseButton>(&format!("\"{alias}\"")).unwrap(),
                MouseButton::Back,
                "alias {alias}"
            );
        }
        for alias in ["Forward", "button5", "Button5", "m5", "M5", "x2", "X2"] {
            assert_eq!(
                serde_json::from_str::<MouseButton>(&format!("\"{alias}\"")).unwrap(),
                MouseButton::Forward,
                "alias {alias}"
            );
        }
        let back_action: Action = serde_json::from_str(r#"{"kind":"mouse_click","button":"x1"}"#).unwrap();
        assert_eq!(
            back_action,
            Action::MouseClick {
                button: MouseButton::Back
            }
        );
        let forward_action: Action = serde_json::from_str(r#"{"kind":"mouse_hold","button":"button5"}"#).unwrap();
        assert_eq!(
            forward_action,
            Action::MouseHold {
                button: MouseButton::Forward
            }
        );
        for (gesture, expected) in [
            (GestureKind::Tap, "tap"),
            (GestureKind::Hold, "hold"),
            (GestureKind::DoubleTap, "double_tap"),
            (GestureKind::Chord, "chord"),
        ] {
            assert_eq!(serde_json::to_string(&gesture).unwrap(), format!("\"{expected}\""));
            assert_eq!(serde_json::from_str::<GestureKind>(&format!("\"{expected}\"")).unwrap(), gesture);
        }
        assert_eq!(serde_json::from_str::<GestureKind>("\"DoubleTap\"").unwrap(), GestureKind::DoubleTap);
        assert_eq!(GestureKind::default(), GestureKind::Tap);
        assert_eq!(serde_json::to_string(&HapticCue::WallClick).unwrap(), "\"wall_click\"");
        assert_eq!(serde_json::to_string(&HapticCue::MicOpen).unwrap(), "\"mic_open\"");
    }

    #[test]
    fn binding_chord_constructor_sets_switcher_shape_and_serializes_app_switcher() {
        let binding = Binding::chord(InputId::L1, InputId::R1, Action::AppSwitcher)
            .with_id("default-l1-r1-app-switcher")
            .with_haptic(HapticCue::ScrollTick);
        assert_eq!(binding.input, InputId::L1);
        assert_eq!(binding.gesture, GestureKind::Chord);
        assert_eq!(binding.chord_with, Some(InputId::R1));
        assert_eq!(binding.action, Action::AppSwitcher);
        assert_eq!(binding.id, "default-l1-r1-app-switcher");
        assert_eq!(binding.haptic, Some(HapticCue::ScrollTick));
        assert!(!binding.open_mic);
        assert_eq!(binding.trigger_threshold, None);
        let value = serde_json::to_value(&binding).unwrap();
        assert_eq!(value["input"], "l1");
        assert_eq!(value["gesture"], "chord");
        assert_eq!(value["chord_with"], "r1");
        assert_eq!(value["action"]["kind"], "app_switcher");
        assert_eq!(serde_json::from_value::<Binding>(value).unwrap(), binding);
    }

    #[test]
    fn binding_id_is_preserved_and_missing_ids_default_to_empty() {
        // The UI editor sends an opaque id with every binding; round-trip it untouched.
        let from_ui: Binding = serde_json::from_str(
            r#"{"id":"ui-abc-123","input":"cross","gesture":"tap","chord_with":null,"trigger_threshold":null,"action":{"kind":"key_tap","key":"A","modifiers":[]},"open_mic":false,"haptic":null}"#,
        )
        .unwrap();
        assert_eq!(from_ui.id, "ui-abc-123");
        let value = serde_json::to_value(&from_ui).unwrap();
        assert_eq!(value["id"], "ui-abc-123");
        assert_eq!(serde_json::from_value::<Binding>(value).unwrap(), from_ui);
        // Older files and Rust-constructed bindings without an id still load.
        let without_id: Binding =
            serde_json::from_str(r#"{"input":"cross","gesture":"tap","action":{"kind":"none"}}"#).unwrap();
        assert_eq!(without_id.id, "");
        assert_eq!(serde_json::to_value(&without_id).unwrap()["id"], "");
        assert_eq!(
            Binding::new(InputId::Cross, GestureKind::Tap, Action::None)
                .with_id("custom-1")
                .id,
            "custom-1"
        );
        // Shipped defaults carry their ids through JSON.
        let defaults = default_profiles();
        let text = defaults.to_json_string().unwrap();
        let back = ProfilesConfig::from_json_str(&text).unwrap();
        assert_eq!(back, defaults);
        assert!(back.global.bindings.iter().all(|b| !b.id.is_empty()));
        assert_eq!(back.global.bindings[0].id, "default-l2-fn");
    }

    #[test]
    fn stick_mouse_and_touchpad_field_names_and_defaults() {
        let stick = StickMouseConfig::default();
        assert!(stick.enabled);
        assert_eq!(stick.sensitivity, 1200.0);
        assert_eq!(stick.deadzone, 0.12);
        assert_eq!(stick.acceleration, 1.8);
        assert_eq!(stick.scroll_speed, 12.0);
        assert!(stick.natural_scroll);
        let json = serde_json::to_value(&stick).unwrap();
        for field in [
            "enabled",
            "sensitivity",
            "deadzone",
            "acceleration",
            "scroll_speed",
            "natural_scroll",
        ] {
            assert!(json.get(field).is_some(), "missing field {field}");
        }
        assert!(json.get("acceleration_exponent").is_none());
        let parsed: StickMouseConfig = serde_json::from_str(r#"{"sensitivity":500.0,"acceleration":2.0}"#).unwrap();
        assert_eq!(parsed.sensitivity, 500.0);
        assert_eq!(parsed.acceleration, 2.0);
        assert_eq!(parsed.deadzone, 0.12);

        let touch = TouchpadConfig::default();
        assert!(touch.enabled);
        assert_eq!(touch.sensitivity, 1.0);
        assert!(touch.split_click);
        let json = serde_json::to_value(&touch).unwrap();
        assert!(json.get("split_click").is_some());
        assert!(json.get("left_zone_click").is_none());
        let parsed: TouchpadConfig = serde_json::from_str(r#"{"split_click":false}"#).unwrap();
        assert!(!parsed.split_click);
        assert!(parsed.enabled);
        assert_eq!(parsed.sensitivity, 1.0);
        // The complete profile round-trips through JSON.
        let profile = default_profile();
        let text = serde_json::to_string(&profile).unwrap();
        assert_eq!(serde_json::from_str::<Profile>(&text).unwrap(), profile);
    }

    #[test]
    fn preferences_json_round_trip_and_partial_documents_are_accepted() {
        let prefs = Preferences {
            language: Language::ZhHans,
            launch_at_login: true,
            minimize_to_tray: false,
            mic_policy: MicPolicyConfig {
                mode: crate::mic_policy::MicPolicyMode::Manual,
                tail_ms: 250,
                allow_external_apps: false,
                auto_switch_default_input: true,
                excluded_processes: vec!["System Settings".into()],
            },
            haptic_enabled: false,
            haptic_gain: 0.65,
            cursor_boost_enabled: false,
            cursor_boost_scale: 2.5,
            bt_speaker_enabled: true,
            idle_power_off_enabled: false,
            idle_power_off_minutes: 45,
            light: LightConfig {
                enabled: false,
                idle_color: [1, 2, 3],
                voice_color: [4, 5, 6],
                paused_color: [7, 8, 9],
                voice_reactive: false,
                breathe: false,
                player_leds: false,
                mic_led_sync: false,
                low_battery_percent: 33,
            },
        };
        let text = prefs.to_json_string().unwrap();
        let back: Preferences = serde_json::from_str(&text).unwrap();
        assert_eq!(back, prefs);
        assert_eq!(Preferences::from_json_str(&text).unwrap(), prefs);
        assert_eq!(serde_json::from_str::<Preferences>("{}").unwrap(), default_preferences());
        // Changing language alone never rejects the document; everything else defaults.
        let en: Preferences = serde_json::from_str(r#"{"language":"en"}"#).unwrap();
        assert_eq!(en.language, Language::En);
        assert_eq!(en.mic_policy, MicPolicyConfig::default());
        assert_eq!(en.light, LightConfig::default());
        assert_eq!(en.haptic_gain, 1.0);
        assert!(en.cursor_boost_enabled);
        assert_eq!(en.cursor_boost_scale, 2.0);
        assert!(en.idle_power_off_enabled);
        assert_eq!(en.idle_power_off_minutes, 10);
        let zh: Preferences = serde_json::from_str(r#"{"language":"zh-Hans"}"#).unwrap();
        assert_eq!(zh.language, Language::ZhHans);
        assert_eq!(serde_json::to_string(&zh.language).unwrap(), "\"zh-Hans\"");
        assert_eq!(serde_json::to_string(&Language::En).unwrap(), "\"en\"");
        assert_eq!(serde_json::to_string(&Language::System).unwrap(), "\"system\"");
        // Unknown languages and null fall back to system instead of failing the whole file.
        assert_eq!(Language::parse("fr-FR"), None);
        assert_eq!(Language::parse_lossy("fr-FR"), Language::System);
        assert_eq!(serde_json::from_str::<Language>("\"fr-FR\"").unwrap(), Language::System);
        assert_eq!(serde_json::from_str::<Language>("null").unwrap(), Language::System);
        assert_eq!(Language::parse("zh_CN"), Some(Language::ZhHans));
        assert_eq!(Language::parse("EN-us"), Some(Language::En));
        // Unknown fields are ignored; partial nested objects fill their own defaults.
        let partial: Preferences = serde_json::from_str(
            r#"{"language":"en","future_flag":true,"mic_policy":{"tail_ms":123},"light":{"breathe":false}}"#,
        )
        .unwrap();
        assert_eq!(partial.language, Language::En);
        assert_eq!(partial.mic_policy.tail_ms, 123);
        assert_eq!(partial.mic_policy.mode, crate::mic_policy::MicPolicyMode::BindingAndSmart);
        assert!(partial.light.enabled);
        assert!(!partial.light.breathe);
        assert_eq!(partial.light.idle_color, [0, 77, 255]);
        assert_eq!(partial.haptic_gain, 1.0);
    }

    #[test]
    fn profiles_json_round_trip_partial_and_app_resolution() {
        let mut profiles = default_profiles();
        let override_profile = Profile {
            left_trigger: TriggerEffectConfig::Off,
            right_trigger: TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency: 30,
            },
            stick_mouse: StickMouseConfig {
                enabled: false,
                sensitivity: 800.0,
                deadzone: 0.2,
                acceleration: 1.0,
                scroll_speed: 6.0,
                natural_scroll: true,
            },
            touchpad: TouchpadConfig {
                enabled: false,
                sensitivity: 2.0,
                split_click: false,
            },
            bindings: vec![
                Binding::new(InputId::Cross, GestureKind::DoubleTap, Action::ToggleMic)
                    .with_haptic(HapticCue::TapConfirm),
                Binding::new(InputId::Ps, GestureKind::Chord, Action::ToggleDesktop)
                    .with_chord(InputId::PaddleLeft),
            ],
        };
        profiles.apps.push(AppProfile {
            bundle_id: "com.example.game".into(),
            name: "Example Game".into(),
            passthrough: true,
            override_profile: Some(override_profile.clone()),
        });
        profiles.apps.push(AppProfile {
            bundle_id: "com.example.work".into(),
            name: "Work".into(),
            passthrough: false,
            override_profile: None,
        });
        let text = profiles.to_json_string().unwrap();
        let back = ProfilesConfig::from_json_str(&text).unwrap();
        assert_eq!(back, profiles);
        assert_eq!(serde_json::from_str::<ProfilesConfig>(&text).unwrap(), profiles);

        // Defaults and partial documents.
        assert_eq!(serde_json::from_str::<ProfilesConfig>("{}").unwrap(), default_profiles());
        let partial: ProfilesConfig = serde_json::from_str(r#"{"global":{"bindings":[]}}"#).unwrap();
        assert!(partial.global.bindings.is_empty());
        assert_eq!(partial.global.left_trigger, TriggerEffectConfig::soft_damping());
        assert_eq!(partial.global.right_trigger, TriggerEffectConfig::safety_wall());
        let partial: ProfilesConfig = serde_json::from_str(
            r#"{"future":1,"apps":[{"bundle_id":"com.a","name":"A","future":2},{"bundle_id":"com.b","passthrough":true}]}"#,
        )
        .unwrap();
        assert_eq!(partial.apps.len(), 2);
        assert!(!partial.apps[0].passthrough);
        assert_eq!(partial.apps[0].override_profile, None);
        assert_eq!(partial.apps[1].bundle_id, "com.b");
        assert_eq!(partial.apps[1].name, "");
        assert!(partial.apps[1].passthrough);

        // Per-app resolution: override replaces global, passthrough is surfaced.
        let (profile, passthrough) = profiles.resolve(Some("com.example.game"));
        assert_eq!(profile, &override_profile);
        assert!(passthrough);
        let (profile, passthrough) = profiles.resolve(Some("com.example.work"));
        assert_eq!(profile, &profiles.global);
        assert!(!passthrough);
        let (profile, passthrough) = profiles.resolve(Some("com.unknown"));
        assert_eq!(profile, &profiles.global);
        assert!(!passthrough);
        let (profile, passthrough) = profiles.resolve(None);
        assert_eq!(profile, &profiles.global);
        assert!(!passthrough);
        assert_eq!(profiles.app("com.example.game").map(|a| a.name.as_str()), Some("Example Game"));
        assert!(profiles.app("missing").is_none());

        // An override can be renamed from the old "profile" key.
        let aliased: AppProfile = serde_json::from_str(
            r#"{"bundle_id":"com.c","profile":{"right_trigger":{"mode":"off"}}}"#,
        )
        .unwrap();
        assert_eq!(
            aliased.override_profile.as_ref().map(|p| &p.right_trigger),
            Some(&TriggerEffectConfig::Off)
        );
    }

    #[test]
    fn trigger_effect_json_in_profiles_uses_mode_tag() {
        let json = r#"{
            "global": {
                "left_trigger": {"mode": "linear", "start": 1, "strength": 2},
                "right_trigger": {"mode": "weapon", "start": 3, "end": 6, "strength": 8},
                "bindings": [
                    {"input":"l2","gesture":"hold","trigger_threshold":0.35,
                     "action":{"kind":"key_hold","key":"Fn","modifiers":[]},
                     "open_mic":true,"haptic":"mic_open"},
                    {"input":"r2","gesture":"tap","trigger_threshold":0.9,
                     "action":{"kind":"key_tap","key":"Return","modifiers":[]},"haptic":"wall_click"},
                    {"input":"touchpad_left","gesture":"tap","action":{"kind":"mouse_click","button":"left"}},
                    {"input":"fn_left","gesture":"double_tap","action":{"kind":"key_tap","key":"A"}},
                    {"input":"ps","gesture":"hold","action":{"kind":"toggle_desktop"}},
                    {"input":"mute","gesture":"tap","action":{"kind":"toggle_mic"}},
                    {"input":"cross","gesture":"chord","chord_with":"triangle","action":{"kind":"toggle_mic"}}
                ]
            }
        }"#;
        let parsed = ProfilesConfig::from_json_str(json).unwrap();
        let profile = &parsed.global;
        assert_eq!(profile.left_trigger, TriggerEffectConfig::Linear { start: 1, strength: 2 });
        assert_eq!(
            profile.right_trigger,
            TriggerEffectConfig::Weapon {
                start: 3,
                end: 6,
                strength: 8
            }
        );
        assert_eq!(profile.bindings.len(), 7);
        assert_eq!(profile.bindings[0].action, Action::KeyHold { key: "Fn".into(), modifiers: vec![] });
        assert_eq!(profile.bindings[3].input, InputId::FnLeft);
        assert_eq!(profile.bindings[4].action, Action::ToggleDesktop);
        assert_eq!(profile.bindings[5].input, InputId::Mute);
        assert_eq!(profile.bindings[6].gesture, GestureKind::Chord);
        assert_eq!(profile.bindings[6].chord_with, Some(InputId::Triangle));
        assert_eq!(profile.bindings[1].haptic, Some(HapticCue::WallClick));
        // Missing stick/touchpad fields keep their defaults.
        assert_eq!(profile.stick_mouse, StickMouseConfig::default());
        assert_eq!(profile.touchpad, TouchpadConfig::default());
        // Serialization emits "input" and chord_with only when present.
        let value = serde_json::to_value(&profile.bindings[6]).unwrap();
        assert_eq!(value["chord_with"], "triangle");
        assert_eq!(value["input"], "cross");
        assert!(value.get("open_mic").is_some());
        let value = serde_json::to_value(&profile.bindings[2]).unwrap();
        assert_eq!(value["input"], "touchpad_left");
        assert_eq!(value["chord_with"], serde_json::Value::Null);
    }

    #[test]
    fn key_and_modifier_normalization_is_case_insensitive() {
        for (raw, expected) in [
            ("Fn", "Fn"),
            ("fn", "Fn"),
            ("Cmd", "Cmd"),
            ("cmd", "Cmd"),
            ("command", "Cmd"),
            ("meta", "Cmd"),
            ("super", "Cmd"),
            ("Shift", "Shift"),
            ("shift", "Shift"),
            ("Alt", "Alt"),
            ("alt", "Alt"),
            ("option", "Alt"),
            ("opt", "Alt"),
            ("Ctrl", "Ctrl"),
            ("ctrl", "Ctrl"),
            ("control", "Ctrl"),
            ("Return", "Return"),
            ("return", "Return"),
            ("enter", "Return"),
            ("Escape", "Escape"),
            ("esc", "Escape"),
            ("Space", "Space"),
            ("spacebar", "Space"),
            ("Tab", "Tab"),
            ("Backspace", "Backspace"),
            ("Delete", "Delete"),
            ("ArrowUp", "ArrowUp"),
            ("up", "ArrowUp"),
            ("arrowdown", "ArrowDown"),
            ("Left", "ArrowLeft"),
            ("right", "ArrowRight"),
            ("Home", "Home"),
            ("end", "End"),
            ("PageUp", "PageUp"),
            ("pgdn", "PageDown"),
            ("F1", "F1"),
            ("f12", "F12"),
            ("f13", "f13"),
            ("A", "A"),
            ("a", "A"),
            ("z", "Z"),
            ("0", "0"),
            ("9", "9"),
            ("Grave", "Grave"),
            ("`", "Grave"),
            ("minus", "Minus"),
            ("=", "Equal"),
            ("leftbracket", "LeftBracket"),
            ("]", "RightBracket"),
            ("backslash", "Backslash"),
            (";", "Semicolon"),
            ("'", "Quote"),
            (",", "Comma"),
            (".", "Period"),
            ("/", "Slash"),
            ("CustomKey", "CustomKey"),
            ("", ""),
        ] {
            assert_eq!(normalize_key_name(raw), expected, "raw {raw:?}");
        }
        let mods = normalize_modifiers(&[
            "CMD".into(),
            "shift".into(),
            "Option".into(),
            "Control".into(),
            "FN".into(),
            "command".into(),
            "".into(),
            "Meta".into(),
        ]);
        assert_eq!(mods, vec!["cmd", "shift", "alt", "ctrl", "fn"]);
        assert!(normalize_modifiers(&[]).is_empty());
        assert_eq!(normalize_modifiers(&["Command".into(), "SHIFT".into()]), vec!["cmd", "shift"]);
    }

    #[test]
    fn files_load_and_save_round_trip_and_missing_files_use_defaults() {
        let prefs_path = temp_path("nested/preferences.json");
        let profiles_path = temp_path("nested/profiles.json");
        let dir = prefs_path.parent().unwrap().to_path_buf();
        assert!(!prefs_path.exists());
        assert_eq!(Preferences::load_or_default(&prefs_path).unwrap(), default_preferences());
        assert_eq!(ProfilesConfig::load_or_default(&profiles_path).unwrap(), default_profiles());

        let mut prefs = default_preferences();
        prefs.language = Language::En;
        prefs.haptic_gain = 0.5;
        prefs.save(&prefs_path).unwrap();
        assert!(prefs_path.exists());
        let loaded = Preferences::load(&prefs_path).unwrap();
        assert_eq!(loaded, prefs);
        assert_eq!(Preferences::load_or_default(&prefs_path).unwrap(), prefs);

        let mut profiles = default_profiles();
        profiles.apps.push(AppProfile {
            bundle_id: "com.example.app".into(),
            name: "Example".into(),
            passthrough: false,
            override_profile: None,
        });
        profiles.save(&profiles_path).unwrap();
        let loaded = ProfilesConfig::load(&profiles_path).unwrap();
        assert_eq!(loaded, profiles);

        // Malformed JSON is an error, not a silent reset.
        std::fs::write(&prefs_path, "{ not json").unwrap();
        assert!(matches!(Preferences::load(&prefs_path), Err(ConfigError::Json(_))));
        // Reading a missing path returns the default; other IO errors surface.
        assert_eq!(
            Preferences::load_or_default(temp_path("missing.json")).unwrap(),
            default_preferences()
        );
        std::fs::write(&profiles_path, r#"{"global":{"bindings":[]}}"#).unwrap();
        let partial = ProfilesConfig::load(&profiles_path).unwrap();
        assert!(partial.global.bindings.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
