//! Light-bar, player-light and microphone-light decisions.
//!
//! [`compute_light`] is a pure function of the light configuration and the current runtime
//! input. It chooses:
//!
//! - **paused** (`desktop_enabled == false` or `passthrough == true`): steady `paused_color`,
//!   player lights dark, no voice reaction;
//! - **voice reactive** (`enabled && desktop_enabled && !passthrough && voice_reactive &&
//!   mic_open`): the bar smoothly jumps between `idle_color` and the bright `voice_color`
//!   according to `voice_level` (smoothstep shaping, no breathing), and the microphone LED is
//!   lit when `mic_led_sync` is on;
//! - **idle**: `idle_color`, with a gentle 4-second breathing cycle when `breathe` is on;
//! - **low battery** (`!charging && battery_percent <= low_battery_percent`): the player
//!   lights switch to the leftmost LED (`0b00001`); the bar colour is unchanged, matching the
//!   upstream low-battery state.
//!
//! When `enabled` is false the bar is dark and player/microphone LEDs are written dark if
//! their respective features are enabled, or left untouched (`None`) when those features are
//! disabled. When `player_leds` is false the frame's `player_leds` is `None` (the controller's
//! player lights are never written); when `mic_led_sync` is false `mic_led` is `None`.

use serde::{Deserialize, Serialize};

fn default_idle_color() -> [u8; 3] {
    [0, 77, 255]
}
fn default_voice_color() -> [u8; 3] {
    [0, 220, 255]
}
fn default_paused_color() -> [u8; 3] {
    [255, 115, 0]
}
fn default_low_battery_percent() -> u8 {
    20
}

/// Light configuration (persisted in `preferences.json` under `light`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightConfig {
    /// Master light switch. False = dark bar.
    pub enabled: bool,
    /// Steady/idle bar colour.
    #[serde(default = "default_idle_color")]
    pub idle_color: [u8; 3],
    /// Bright colour the bar moves towards while dictating.
    #[serde(default = "default_voice_color")]
    pub voice_color: [u8; 3],
    /// Colour shown while desktop control is paused or a game has passthrough.
    #[serde(default = "default_paused_color")]
    pub paused_color: [u8; 3],
    /// Follow the microphone loudness while the microphone is open.
    pub voice_reactive: bool,
    /// Breathe slowly while idle.
    pub breathe: bool,
    /// Drive the five player lights. When false the frame leaves them untouched (`None`).
    pub player_leds: bool,
    /// Synchronise the controller's microphone LED with the microphone state.
    pub mic_led_sync: bool,
    /// Low-battery threshold in percent (not charging, at or below this value).
    #[serde(default = "default_low_battery_percent")]
    pub low_battery_percent: u8,
}

impl Default for LightConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_color: default_idle_color(),
            voice_color: default_voice_color(),
            paused_color: default_paused_color(),
            voice_reactive: true,
            breathe: true,
            player_leds: true,
            mic_led_sync: true,
            low_battery_percent: default_low_battery_percent(),
        }
    }
}

impl LightConfig {
    /// Whether `battery_percent` counts as low: not charging and at or below the threshold.
    pub fn is_low_battery(&self, battery_percent: u8, charging: bool) -> bool {
        !charging && battery_percent <= self.low_battery_percent
    }
}

/// Runtime inputs that decide the light frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightInput {
    /// Desktop pad control is active (false = paused).
    pub desktop_enabled: bool,
    /// The controller microphone is open (bindings or an allowed external app).
    pub mic_open: bool,
    /// Current voice loudness, 0..=1 (clamped and NaN-safe).
    pub voice_level: f32,
    /// Controller battery percentage, 0..=100.
    pub battery_percent: u8,
    /// Controller is charging.
    pub charging: bool,
    /// A game owns the controller (passthrough): light is paused.
    pub passthrough: bool,
    /// Monotonic time in seconds, used for the breathing cycle.
    pub now_sec: f64,
}

impl Default for LightInput {
    fn default() -> Self {
        Self {
            desktop_enabled: true,
            mic_open: false,
            voice_level: 0.0,
            battery_percent: 100,
            charging: false,
            passthrough: false,
            now_sec: 0.0,
        }
    }
}

/// One computed light frame.
///
/// `player_leds` is `Some(mask)` when the player lights should be written (this includes
/// `Some(0)` to turn them dark when the feature is enabled), and `None` when the feature is
/// off and the lights must be left alone. `mic_led` follows the same convention:
/// `Some(0)` off, `Some(1)` on, `None` leave untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LightFrame {
    pub rgb: [u8; 3],
    pub player_leds: Option<u8>,
    pub mic_led: Option<u8>,
}

fn mix_rgb(from: [u8; 3], to: [u8; 3], amount: f32) -> [u8; 3] {
    let t = if amount.is_finite() { amount.clamp(0.0, 1.0) } else { 0.0 };
    let channel = |a: u8, b: u8| -> u8 {
        let value = f32::from(a) + (f32::from(b) - f32::from(a)) * t;
        value.round().clamp(0.0, 255.0) as u8
    };
    [channel(from[0], to[0]), channel(from[1], to[1]), channel(from[2], to[2])]
}

fn scale_rgb(color: [u8; 3], factor: f32) -> [u8; 3] {
    let f = if factor.is_finite() { factor.clamp(0.0, 1.0) } else { 1.0 };
    let channel = |c: u8| -> u8 { (f32::from(c) * f).round().clamp(0.0, 255.0) as u8 };
    [channel(color[0]), channel(color[1]), channel(color[2])]
}

/// Breathing factor in `[0.7, 1.0]`, period 4 s (matches upstream's normal state).
fn breathe_factor(now_sec: f64) -> f32 {
    if !now_sec.is_finite() {
        return 1.0;
    }
    let phase = 2.0 * std::f64::consts::PI * now_sec / 4.0;
    // Starts at 0.85, reaches 1.0 at 1 s, dips to 0.7 at 3 s.
    0.7 + 0.3 * (0.5 + 0.5 * (phase.sin() as f32))
}

/// Compute the light frame for `cfg` and `input`.
///
/// Pure and allocation-free; see the module documentation for the full precedence rules.
pub fn compute_light(cfg: &LightConfig, input: &LightInput) -> LightFrame {
    let paused = !input.desktop_enabled || input.passthrough;
    let voice_active = cfg.enabled && cfg.voice_reactive && input.mic_open && !paused;
    let low_battery = cfg.is_low_battery(input.battery_percent, input.charging);
    let level = if input.voice_level.is_finite() {
        input.voice_level.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let rgb = if !cfg.enabled {
        [0, 0, 0]
    } else if voice_active {
        // Smoothstep keeps the jump between colours fluid around the middle of the voice
        // range while still reaching both endpoints exactly.
        let shaped = level * level * (3.0 - 2.0 * level);
        mix_rgb(cfg.idle_color, cfg.voice_color, shaped)
    } else if paused {
        cfg.paused_color
    } else if cfg.breathe {
        scale_rgb(cfg.idle_color, breathe_factor(input.now_sec))
    } else {
        cfg.idle_color
    };

    let player_leds = if cfg.player_leds {
        let pattern = if !cfg.enabled || paused {
            0b00000
        } else if low_battery {
            0b00001
        } else {
            0b00100
        };
        Some(pattern)
    } else {
        None
    };

    let mic_led = if cfg.mic_led_sync {
        Some(if cfg.enabled && input.mic_open { 1 } else { 0 })
    } else {
        None
    };

    LightFrame {
        rgb,
        player_leds,
        mic_led,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn base_config() -> LightConfig {
        LightConfig {
            breathe: false,
            ..LightConfig::default()
        }
    }

    #[test]
    fn defaults_are_documented_values() {
        let cfg = LightConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.idle_color, [0, 77, 255]);
        assert_eq!(cfg.voice_color, [0, 220, 255]);
        assert_eq!(cfg.paused_color, [255, 115, 0]);
        assert!(cfg.voice_reactive);
        assert!(cfg.breathe);
        assert!(cfg.player_leds);
        assert!(cfg.mic_led_sync);
        assert_eq!(cfg.low_battery_percent, 20);
        let input = LightInput::default();
        assert!(input.desktop_enabled);
        assert!(!input.mic_open);
        assert_eq!(input.voice_level, 0.0);
        assert_eq!(input.battery_percent, 100);
        assert!(!input.charging);
        assert!(!input.passthrough);
        assert_eq!(input.now_sec, 0.0);
        assert_eq!(LightFrame::default().rgb, [0, 0, 0]);
        assert_eq!(LightFrame::default().player_leds, None);
        assert_eq!(LightFrame::default().mic_led, None);
    }

    #[test]
    fn disabled_light_is_dark_and_writes_enabled_indicators_dark() {
        let cfg = LightConfig {
            enabled: false,
            ..LightConfig::default()
        };
        let input = LightInput {
            mic_open: true,
            voice_level: 1.0,
            now_sec: 1.0,
            ..LightInput::default()
        };
        let frame = compute_light(&cfg, &input);
        assert_eq!(frame.rgb, [0, 0, 0]);
        assert_eq!(frame.player_leds, Some(0));
        assert_eq!(frame.mic_led, Some(0));
        // Features switched off entirely stay untouched.
        let off_features = LightConfig {
            enabled: false,
            player_leds: false,
            mic_led_sync: false,
            ..LightConfig::default()
        };
        let frame = compute_light(&off_features, &input);
        assert_eq!(frame.player_leds, None);
        assert_eq!(frame.mic_led, None);
    }

    #[test]
    fn idle_shows_idle_colour_breathes_and_lights_the_middle_player_led() {
        let cfg = base_config();
        let frame = compute_light(&cfg, &LightInput::default());
        assert_eq!(frame.rgb, [0, 77, 255]);
        assert_eq!(frame.player_leds, Some(0b00100));
        assert_eq!(frame.mic_led, Some(0));

        let breathing = LightConfig::default();
        let at_zero = compute_light(&breathing, &LightInput { now_sec: 0.0, ..LightInput::default() });
        let at_one = compute_light(&breathing, &LightInput { now_sec: 1.0, ..LightInput::default() });
        let at_three = compute_light(&breathing, &LightInput { now_sec: 3.0, ..LightInput::default() });
        assert_eq!(at_one.rgb, [0, 77, 255], "peak of the breath is full idle colour");
        assert_eq!(at_three.rgb, [0, 54, 179], "trough is 70% of idle colour");
        assert_eq!(at_zero.rgb, [0, 65, 217], "start is 85%");
        assert_ne!(at_zero.rgb, at_three.rgb);
        // Player lights do not breathe.
        assert_eq!(at_zero.player_leds, Some(0b00100));
    }

    #[test]
    fn paused_and_passthrough_show_paused_colour_and_dark_player_lights() {
        let cfg = LightConfig::default();
        let paused = compute_light(
            &cfg,
            &LightInput {
                desktop_enabled: false,
                now_sec: 1.0,
                ..LightInput::default()
            },
        );
        assert_eq!(paused.rgb, [255, 115, 0], "paused colour is steady (no breathing)");
        assert_eq!(paused.player_leds, Some(0b00000));
        assert_eq!(paused.mic_led, Some(0));

        let passthrough = compute_light(
            &cfg,
            &LightInput {
                passthrough: true,
                mic_open: true,
                voice_level: 1.0,
                ..LightInput::default()
            },
        );
        assert_eq!(passthrough.rgb, [255, 115, 0]);
        assert_eq!(passthrough.player_leds, Some(0b00000));
        // The microphone LED still reflects the real microphone state.
        assert_eq!(passthrough.mic_led, Some(1));

        let off_features = LightConfig {
            player_leds: false,
            mic_led_sync: false,
            ..LightConfig::default()
        };
        let frame = compute_light(
            &off_features,
            &LightInput {
                desktop_enabled: false,
                ..LightInput::default()
            },
        );
        assert_eq!(frame.player_leds, None);
        assert_eq!(frame.mic_led, None);
    }

    #[test]
    fn voice_reactive_jumps_smoothly_between_idle_and_voice_colour() {
        let cfg = base_config();
        let at = |level: f32| {
            compute_light(
                &cfg,
                &LightInput {
                    mic_open: true,
                    voice_level: level,
                    ..LightInput::default()
                },
            )
        };
        let silent = at(0.0);
        let mid = at(0.5);
        let loud = at(1.0);
        assert_eq!(silent.rgb, [0, 77, 255], "voice level 0 is idle colour");
        assert_eq!(loud.rgb, [0, 220, 255], "voice level 1 is voice colour");
        // Smoothstep(0.5) = 0.5 -> halfway in every channel.
        assert_eq!(mid.rgb, [0, 149, 255]);
        assert_eq!(silent.mic_led, Some(1), "microphone LED is lit while open");
        assert_eq!(mid.mic_led, Some(1));
        assert_eq!(loud.mic_led, Some(1));
        assert_eq!(loud.player_leds, Some(0b00100));

        // Monotonic in the voice level, and no wild jumps between neighbouring levels.
        let mut previous = i32::from(silent.rgb[1]);
        for step in 1..=100 {
            let level = step as f32 / 100.0;
            let rgb = at(level).rgb;
            let green = i32::from(rgb[1]);
            assert!(green >= previous, "level {level} went backwards");
            assert!(green - previous <= 5, "level {level} jumped by {}", green - previous);
            previous = green;
        }
        // Out-of-range and NaN levels are clamped safely.
        assert_eq!(at(5.0).rgb, loud.rgb);
        assert_eq!(at(-3.0).rgb, silent.rgb);
        assert_eq!(at(f32::NAN).rgb, silent.rgb);
    }

    #[test]
    fn voice_reaction_requires_open_mic_reactive_switch_and_unpaused_control() {
        let cfg = base_config();
        let loud = LightInput {
            mic_open: true,
            voice_level: 1.0,
            ..LightInput::default()
        };
        let closed = compute_light(
            &cfg,
            &LightInput {
                mic_open: false,
                voice_level: 1.0,
                ..LightInput::default()
            },
        );
        assert_eq!(closed.rgb, [0, 77, 255], "closed microphone stays idle");
        assert_eq!(closed.mic_led, Some(0));

        let not_reactive = LightConfig {
            voice_reactive: false,
            ..base_config()
        };
        let frame = compute_light(&not_reactive, &loud);
        assert_eq!(frame.rgb, [0, 77, 255], "voice_reactive=false ignores the level");
        assert_eq!(frame.mic_led, Some(1), "the microphone LED still syncs");

        let paused = compute_light(
            &cfg,
            &LightInput {
                desktop_enabled: false,
                ..loud.clone()
            },
        );
        assert_eq!(paused.rgb, [255, 115, 0], "paused wins over voice reaction");
        let passthrough = compute_light(
            &cfg,
            &LightInput {
                passthrough: true,
                ..loud
            },
        );
        assert_eq!(passthrough.rgb, [255, 115, 0]);
    }

    #[test]
    fn mic_led_sync_and_player_leds_switches_control_optional_fields() {
        let mic_open = LightInput {
            mic_open: true,
            ..LightInput::default()
        };
        let cfg = base_config();
        assert_eq!(compute_light(&cfg, &mic_open).mic_led, Some(1));
        let no_sync = LightConfig {
            mic_led_sync: false,
            ..base_config()
        };
        assert_eq!(compute_light(&no_sync, &mic_open).mic_led, None);
        let no_player = LightConfig {
            player_leds: false,
            ..base_config()
        };
        let frame = compute_light(&no_player, &LightInput::default());
        assert_eq!(frame.player_leds, None);
        assert_eq!(frame.rgb, [0, 77, 255], "the bar still works");
        // Mic open but voice_reactive false still lights the mic LED when sync is on.
        let not_reactive = LightConfig {
            voice_reactive: false,
            ..base_config()
        };
        assert_eq!(compute_light(&not_reactive, &mic_open).mic_led, Some(1));
    }

    #[test]
    fn low_battery_uses_the_leftmost_player_light_unless_charging() {
        let cfg = base_config();
        let low = compute_light(
            &cfg,
            &LightInput {
                battery_percent: 15,
                charging: false,
                ..LightInput::default()
            },
        );
        assert_eq!(low.player_leds, Some(0b00001));
        assert_eq!(low.rgb, [0, 77, 255], "bar colour is unchanged by low battery");
        assert_eq!(low.mic_led, Some(0));

        let charging = compute_light(
            &cfg,
            &LightInput {
                battery_percent: 15,
                charging: true,
                ..LightInput::default()
            },
        );
        assert_eq!(charging.player_leds, Some(0b00100));

        let healthy = compute_light(
            &cfg,
            &LightInput {
                battery_percent: 80,
                charging: false,
                ..LightInput::default()
            },
        );
        assert_eq!(healthy.player_leds, Some(0b00100));

        // Exactly at the threshold counts as low; one above does not.
        assert!(cfg.is_low_battery(20, false));
        assert!(!cfg.is_low_battery(21, false));
        assert!(!cfg.is_low_battery(20, true));
        let custom = LightConfig {
            low_battery_percent: 50,
            ..base_config()
        };
        assert_eq!(
            compute_light(
                &custom,
                &LightInput {
                    battery_percent: 40,
                    ..LightInput::default()
                }
            )
            .player_leds,
            Some(0b00001)
        );
        // Low battery yields to paused (dark) and to disabled (dark) player lights.
        let paused_low = compute_light(
            &cfg,
            &LightInput {
                battery_percent: 5,
                desktop_enabled: false,
                ..LightInput::default()
            },
        );
        assert_eq!(paused_low.player_leds, Some(0b00000));
    }

    #[test]
    fn breathing_matches_a_four_second_cycle() {
        let cfg = LightConfig::default();
        let frame = |t: f64| compute_light(&cfg, &LightInput { now_sec: t, ..LightInput::default() }).rgb;
        let at_one = frame(1.0);
        let at_five = frame(5.0);
        assert_eq!(at_one, at_five, "4 s period repeats");
        let at_three = frame(3.0);
        assert_ne!(at_one, at_three);
        // 0.5s in is a quarter cycle: factor 0.7 + 0.3*(0.5+0.5*sin(pi/4)) ≈ 0.956
        let expected = (0.7f32 + 0.3 * (0.5 + 0.5 * (PI / 4.0).sin())) * 77.0;
        assert_eq!(frame(0.5)[1], expected.round() as u8);
        // NaN time does not produce NaN colour.
        assert_eq!(frame(f64::NAN), [0, 77, 255]);
    }

    #[test]
    fn light_config_and_input_serde_tolerate_missing_fields() {
        let cfg: LightConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(cfg, LightConfig::default());
        let cfg: LightConfig = serde_json::from_str(r#"{"enabled":false,"low_battery_percent":33}"#).unwrap();
        assert!(!cfg.enabled);
        assert_eq!(cfg.low_battery_percent, 33);
        assert_eq!(cfg.idle_color, [0, 77, 255], "missing colours keep defaults");
        let input: LightInput = serde_json::from_str("{}").unwrap();
        assert_eq!(input, LightInput::default());
        let input: LightInput = serde_json::from_str(r#"{"mic_open":true,"voice_level":0.5}"#).unwrap();
        assert!(input.mic_open);
        assert!(input.desktop_enabled, "missing fields default");
        let frame = LightFrame {
            rgb: [1, 2, 3],
            player_leds: Some(0b00100),
            mic_led: Some(1),
        };
        let json = serde_json::to_string(&frame).unwrap();
        assert_eq!(serde_json::from_str::<LightFrame>(&json).unwrap(), frame);
        let cfg = LightConfig {
            enabled: true,
            idle_color: [1, 2, 3],
            voice_color: [4, 5, 6],
            paused_color: [7, 8, 9],
            voice_reactive: false,
            breathe: false,
            player_leds: false,
            mic_led_sync: false,
            low_battery_percent: 11,
        };
        let json = serde_json::to_string(&cfg).unwrap();
        assert_eq!(serde_json::from_str::<LightConfig>(&json).unwrap(), cfg);
    }
}
