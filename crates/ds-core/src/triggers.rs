//! Adaptive-trigger encodings for the DualSense L2/R2 trigger blocks.
//!
//! Each trigger occupies eleven bytes in the USB output report (and inside the Bluetooth
//! `0x31` payload): `[mode, p0..p9]`. The encodings follow Nielk1's TriggerEffectGenerator
//! reference and the upstream DS Control trigger model:
//!
//! - `0x05` off: explicit release, ten zero parameters;
//! - `0x21` linear/continuous resistance: a single strength from `start` through zone 9,
//!   encoded with the same zoned force packing as multi-zone feedback (the hardware's
//!   `0x01` "simple feedback" mode takes raw 0..=255 strengths, so a strength of 1..=8
//!   there is nearly imperceptible; `0x21` gives the intended 1..=8 force);
//! - `0x25` weapon wall: two-zone bitmask plus `strength - 1`;
//! - `0x21` multi-zone resistance: 10-bit active mask plus packed 3-bit `strength - 1`;
//! - `0x26` vibration: same zoned packing with the frequency in Hz at parameter byte 9.

use serde::{Deserialize, Serialize};

/// Which trigger an effect belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerSide {
    Left,
    Right,
}

impl TriggerSide {
    pub const fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

fn default_linear_start() -> u8 {
    1
}
fn default_linear_strength() -> u8 {
    2
}
fn default_weapon_start() -> u8 {
    3
}
fn default_weapon_end() -> u8 {
    6
}
fn default_weapon_strength() -> u8 {
    8
}
fn default_vibration_position() -> u8 {
    2
}
fn default_vibration_amplitude() -> u8 {
    6
}
fn default_vibration_frequency() -> u8 {
    30
}

/// A complete adaptive-trigger effect, serialized as `{"mode": "…", …}`.
///
/// Ranges (enforced by clamping when encoding, so no bad value can ever reach the hardware):
/// - `Linear`: start 0..=9, strength 1..=8 (`0x21`, continuous resistance from `start`
///   through the end of travel);
/// - `Weapon`: start 2..=7, end `start + 1..=8`, strength 1..=8 (`0x25`, segment wall);
/// - `MultiZone`: ten strengths in 0..=8 (`0x21`, all zero encodes as off);
/// - `Vibration`: position 0..=9, amplitude 0..=8, frequency 1..=255 Hz (`0x26`;
///   amplitude 0 or frequency 0 encodes as off).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TriggerEffectConfig {
    /// Release the trigger back to its neutral state (`0x05` + ten zero bytes).
    #[default]
    Off,
    /// Continuous resistance starting at `start` (0..=9) with `strength` (1..=8).
    ///
    /// Encoded in multi-zone feedback mode (`0x21`): zones `start..10` carry `strength`,
    /// the earlier zones carry 0. (The firmware's `0x01` simple-feedback mode expects raw
    /// 0..=255 strengths, so 1..=8 there would be almost no resistance.)
    Linear {
        #[serde(default = "default_linear_start")]
        start: u8,
        #[serde(default = "default_linear_strength")]
        strength: u8,
    },
    /// A resistance wall between `start` (2..=7) and `end` (`start+1..=8`), then a snap.
    Weapon {
        #[serde(default = "default_weapon_start")]
        start: u8,
        #[serde(default = "default_weapon_end")]
        end: u8,
        #[serde(default = "default_weapon_strength")]
        strength: u8,
    },
    /// Independent resistance per zone, each 0..=8 (0 = no resistance).
    #[serde(alias = "multiZone", alias = "MultiZone")]
    MultiZone {
        #[serde(default)]
        strengths: [u8; 10],
    },
    /// Vibration from `position` (0..=9) onwards: amplitude 0..=8, frequency 1..=255 Hz.
    Vibration {
        #[serde(default = "default_vibration_position")]
        position: u8,
        #[serde(default = "default_vibration_amplitude")]
        amplitude: u8,
        #[serde(default = "default_vibration_frequency")]
        frequency: u8,
    },
}

impl TriggerEffectConfig {
    /// Ready-made light damping for the left trigger (L2): `Linear { start: 1, strength: 2 }`.
    pub fn soft_damping() -> Self {
        Self::Linear { start: 1, strength: 2 }
    }

    /// Ready-made safety wall for the right trigger (R2): `Weapon { start: 3, end: 6, strength: 8 }`.
    pub fn safety_wall() -> Self {
        Self::Weapon {
            start: 3,
            end: 6,
            strength: 8,
        }
    }

    /// Ready-made firm damping: `Linear { start: 0, strength: 8 }`.
    pub fn heavy_damping() -> Self {
        Self::Linear { start: 0, strength: 8 }
    }

    /// Whether this effect encodes to the controller's off state (`0x05`).
    ///
    /// This matches [`encode_trigger`]'s first byte for every configuration: `Off`, an
    /// all-zero `MultiZone`, and a `Vibration` with zero amplitude or zero frequency all
    /// count as off.
    pub fn is_off(&self) -> bool {
        self.mode_byte() == 0x05
    }

    /// The mode byte this effect encodes to (`0x05` for an effective off state, exactly
    /// matching `encode_trigger(self)[0]` in every case).
    pub fn mode_byte(&self) -> u8 {
        match self {
            Self::Off => 0x05,
            Self::Linear { .. } => 0x21,
            Self::Weapon { .. } => 0x25,
            Self::MultiZone { strengths } => {
                if strengths.iter().all(|&strength| strength == 0) {
                    0x05
                } else {
                    0x21
                }
            }
            Self::Vibration {
                amplitude, frequency, ..
            } => {
                if (*amplitude).min(8) == 0 || *frequency == 0 {
                    0x05
                } else {
                    0x26
                }
            }
        }
    }
}

const OFF_BYTES: [u8; 11] = [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn empty_zone_bytes(mode: u8, active: u16, packed: u32) -> [u8; 11] {
    [
        mode,
        (active & 0xff) as u8,
        (active >> 8) as u8,
        (packed & 0xff) as u8,
        ((packed >> 8) & 0xff) as u8,
        ((packed >> 16) & 0xff) as u8,
        ((packed >> 24) & 0xff) as u8,
        0,
        0,
        0,
        0,
    ]
}

fn pack_zones(strengths: &[u8; 10]) -> (u16, u32) {
    let mut active = 0u16;
    let mut packed = 0u32;
    for (i, raw) in strengths.iter().enumerate() {
        let strength = (*raw).min(8);
        if strength > 0 {
            active |= 1 << i;
            packed |= u32::from(strength - 1) << (3 * i);
        }
    }
    (active, packed)
}

/// Encode a trigger effect to its eleven hardware bytes.
///
/// Always returns eleven bytes; `Off` is `[0x05, 0, …]`, the hardware-tested explicit release
/// used by upstream's `TriggerBytes.off`. Out-of-range parameters are clamped to the ranges
/// documented on [`TriggerEffectConfig`]; effects that would produce no resistance or
/// vibration (all-zero zones, zero amplitude/frequency) encode as `Off`.
pub fn encode_trigger(effect: &TriggerEffectConfig) -> [u8; 11] {
    match effect {
        TriggerEffectConfig::Off => OFF_BYTES,
        TriggerEffectConfig::Linear { start, strength } => {
            let start = usize::from((*start).min(9));
            let strength = (*strength).clamp(1, 8);
            let mut strengths = [0u8; 10];
            for slot in strengths.iter_mut().skip(start) {
                *slot = strength;
            }
            let (active, packed) = pack_zones(&strengths);
            empty_zone_bytes(0x21, active, packed)
        }
        TriggerEffectConfig::Weapon { start, end, strength } => {
            let start = (*start).clamp(2, 7);
            let end = (*end).clamp(start + 1, 8);
            let strength = (*strength).clamp(1, 8);
            let zones = (1u16 << start) | (1u16 << end);
            [
                0x25,
                (zones & 0xff) as u8,
                (zones >> 8) as u8,
                strength - 1,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ]
        }
        TriggerEffectConfig::MultiZone { strengths } => {
            let (active, packed) = pack_zones(strengths);
            if active == 0 {
                OFF_BYTES
            } else {
                empty_zone_bytes(0x21, active, packed)
            }
        }
        TriggerEffectConfig::Vibration {
            position,
            amplitude,
            frequency,
        } => {
            let position = (*position).min(9);
            let amplitude = (*amplitude).min(8);
            let frequency = *frequency;
            if amplitude == 0 || frequency == 0 {
                return OFF_BYTES;
            }
            let mut strengths = [0u8; 10];
            for (zone, slot) in strengths.iter_mut().enumerate() {
                if zone >= usize::from(position) {
                    *slot = amplitude;
                }
            }
            let (active, packed) = pack_zones(&strengths);
            let mut bytes = empty_zone_bytes(0x26, active, packed);
            bytes[9] = frequency;
            bytes
        }
    }
}

impl TriggerEffectConfig {
    /// Convenience wrapper around [`encode_trigger`].
    pub fn encode(&self) -> [u8; 11] {
        encode_trigger(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_encodes_as_explicit_release() {
        assert_eq!(encode_trigger(&TriggerEffectConfig::Off), [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(TriggerEffectConfig::default(), TriggerEffectConfig::Off);
        assert!(TriggerEffectConfig::Off.is_off());
    }

    #[test]
    fn linear_uses_multi_zone_feedback_and_clamps_ranges() {
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Linear { start: 1, strength: 2 }),
            [0x21, 0xFE, 0x03, 0x48, 0x92, 0x24, 0x09, 0, 0, 0, 0],
            "zones 1..=9 at strength 2 (stored 1 in each 3-bit field)"
        );
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Linear { start: 0, strength: 8 }),
            [0x21, 0xFF, 0x03, 0xFF, 0xFF, 0xFF, 0x3F, 0, 0, 0, 0]
        );
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Linear {
                start: 200,
                strength: 0
            }),
            [0x21, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0, 0],
            "start clamps to 9 and strength to 1..=8"
        );
        // A 1..=8 strength is stored as (strength - 1) in 3 bits, so 0x21 really provides
        // the full resistance range; 0x01 is never emitted by any trigger config.
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Linear { start: 3, strength: 5 }),
            [0x21, 0xF8, 0x03, 0x00, 0x48, 0x92, 0x24, 0, 0, 0, 0]
        );
        for effect in [
            TriggerEffectConfig::Off,
            TriggerEffectConfig::Linear { start: 0, strength: 1 },
            TriggerEffectConfig::Linear { start: 5, strength: 8 },
            TriggerEffectConfig::Weapon { start: 2, end: 5, strength: 3 },
            TriggerEffectConfig::MultiZone { strengths: [1; 10] },
            TriggerEffectConfig::Vibration { position: 1, amplitude: 2, frequency: 30 },
        ] {
            assert_ne!(encode_trigger(&effect)[0], 0x01, "simple-feedback 0x01 must not be used");
        }
        assert_eq!(TriggerEffectConfig::soft_damping(), TriggerEffectConfig::Linear { start: 1, strength: 2 });
        assert_eq!(TriggerEffectConfig::heavy_damping(), TriggerEffectConfig::Linear { start: 0, strength: 8 });
    }

    #[test]
    fn weapon_encodes_zone_bitmask_and_strength_minus_one() {
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Weapon {
                start: 2,
                end: 5,
                strength: 8
            }),
            [0x25, 0x24, 0x00, 7, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Weapon {
                start: 3,
                end: 6,
                strength: 8
            }),
            [0x25, 0x48, 0x00, 7, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(TriggerEffectConfig::safety_wall(), TriggerEffectConfig::Weapon { start: 3, end: 6, strength: 8 });
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Weapon {
                start: 0,
                end: 9,
                strength: 20
            }),
            [0x25, 0x04, 0x01, 7, 0, 0, 0, 0, 0, 0, 0],
            "start clamps to 2..=7, end to start+1..=8, strength to 1..=8"
        );
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Weapon {
                start: 5,
                end: 4,
                strength: 1
            }),
            [0x25, 0x60, 0x00, 0, 0, 0, 0, 0, 0, 0, 0],
            "end is pulled up to start+1"
        );
    }

    #[test]
    fn multi_zone_packs_active_mask_and_three_bit_forces() {
        let effect = TriggerEffectConfig::MultiZone {
            strengths: [0, 0, 1, 2, 3, 7, 8, 0, 0, 0],
        };
        assert_eq!(
            encode_trigger(&effect),
            [0x21, 0x7C, 0x00, 0x00, 0x22, 0x1F, 0x00, 0, 0, 0, 0]
        );
        // Upstream's damped-wall preset: [0,0,1,2,3,7,8,0,0,0] is exactly the vector above.
        // Every zone at strength 8 sets all ten active bits and packed value 7 in each 3-bit slot.
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::MultiZone { strengths: [8; 10] }),
            [0x21, 0xFF, 0x03, 0xFF, 0xFF, 0xFF, 0x3F, 0, 0, 0, 0]
        );
        // Out-of-range strengths are clamped to 0..=8; all-zero means off.
        let mut strengths = [0u8; 10];
        strengths[0] = 99;
        strengths[9] = 3;
        let bytes = encode_trigger(&TriggerEffectConfig::MultiZone { strengths });
        assert_eq!(&bytes[0..2], &[0x21, 0x01]);
        assert_eq!(bytes[3], 7, "strength 99 clamps to 8 -> stored 7");
        assert_eq!(bytes[3 + 3], 2 << 3, "zone 9 strength 3 -> stored 2 in top bits");
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::MultiZone { strengths: [0; 10] }),
            [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn vibration_uses_zoned_packing_with_frequency_at_byte_nine() {
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency: 30
            }),
            [0x26, 0xFC, 0x03, 0x40, 0xDB, 0xB6, 0x2D, 0x00, 0x00, 30, 0x00]
        );
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Vibration {
                position: 0,
                amplitude: 8,
                frequency: 1
            }),
            [0x26, 0xFF, 0x03, 0xFF, 0xFF, 0xFF, 0x3F, 0x00, 0x00, 1, 0x00]
        );
        // amplitude or frequency zero means off.
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 0,
                frequency: 30
            }),
            [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency: 0
            }),
            [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        // position beyond 9 clamps to 9 (only the last zone vibrates).
        assert_eq!(
            encode_trigger(&TriggerEffectConfig::Vibration {
                position: 250,
                amplitude: 1,
                frequency: 77
            }),
            [0x26, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 77, 0x00]
        );
    }

    #[test]
    fn mode_bytes_match_the_encodings() {
        for effect in [
            TriggerEffectConfig::Off,
            TriggerEffectConfig::soft_damping(),
            TriggerEffectConfig::safety_wall(),
            TriggerEffectConfig::MultiZone { strengths: [1; 10] },
            TriggerEffectConfig::Vibration {
                position: 1,
                amplitude: 4,
                frequency: 20,
            },
        ] {
            assert_eq!(effect.mode_byte(), encode_trigger(&effect)[0]);
            assert_eq!(effect.encode(), encode_trigger(&effect));
        }
        assert_eq!(TriggerEffectConfig::soft_damping().mode_byte(), 0x21);
        assert_eq!(TriggerEffectConfig::heavy_damping().mode_byte(), 0x21);
        assert!(TriggerEffectConfig::Off.is_off());
        assert!(!TriggerEffectConfig::soft_damping().is_off());
    }

    #[test]
    fn mode_byte_and_is_off_agree_with_encode_at_boundaries() {
        let boundaries = [
            TriggerEffectConfig::Off,
            TriggerEffectConfig::MultiZone { strengths: [0; 10] },
            TriggerEffectConfig::MultiZone {
                strengths: [0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            },
            TriggerEffectConfig::MultiZone {
                strengths: [9, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            },
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 0,
                frequency: 30,
            },
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency: 0,
            },
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 0,
                frequency: 0,
            },
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency: 30,
            },
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 9,
                frequency: 1,
            },
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 10,
                frequency: 0,
            },
            TriggerEffectConfig::Linear { start: 0, strength: 1 },
            TriggerEffectConfig::Weapon {
                start: 2,
                end: 3,
                strength: 1,
            },
        ];
        for effect in boundaries {
            let bytes = encode_trigger(&effect);
            assert_eq!(effect.mode_byte(), bytes[0], "mode_byte mismatch for {effect:?}");
            assert_eq!(effect.encode(), bytes);
            assert_eq!(
                effect.is_off(),
                bytes[0] == 0x05,
                "is_off mismatch for {effect:?} ({bytes:?})"
            );
            assert_eq!(effect.is_off(), effect.mode_byte() == 0x05);
        }

        // The two effective-off configurations report mode 0x05 exactly like Off.
        let zero_zones = TriggerEffectConfig::MultiZone { strengths: [0; 10] };
        assert_eq!(zero_zones.mode_byte(), 0x05);
        assert!(zero_zones.is_off());
        assert_eq!(encode_trigger(&zero_zones), [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

        let zero_amplitude = TriggerEffectConfig::Vibration {
            position: 0,
            amplitude: 0,
            frequency: 30,
        };
        assert_eq!(zero_amplitude.mode_byte(), 0x05);
        assert!(zero_amplitude.is_off());
        assert_eq!(encode_trigger(&zero_amplitude), [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

        let zero_frequency = TriggerEffectConfig::Vibration {
            position: 0,
            amplitude: 6,
            frequency: 0,
        };
        assert_eq!(zero_frequency.mode_byte(), 0x05);
        assert!(zero_frequency.is_off());
        assert_eq!(encode_trigger(&zero_frequency), [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

        // Non-zero boundaries stay on their real modes.
        let one_zone = TriggerEffectConfig::MultiZone {
            strengths: [0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        };
        assert_eq!(one_zone.mode_byte(), 0x21);
        assert!(!one_zone.is_off());
        let vibration = TriggerEffectConfig::Vibration {
            position: 0,
            amplitude: 9,
            frequency: 1,
        };
        assert_eq!(vibration.mode_byte(), 0x26);
        assert!(!vibration.is_off());
    }

    #[test]
    fn serde_uses_mode_tag_and_defaults_missing_fields() {
        let off: TriggerEffectConfig = serde_json::from_str(r#"{"mode":"off"}"#).unwrap();
        assert_eq!(off, TriggerEffectConfig::Off);
        let linear: TriggerEffectConfig = serde_json::from_str(r#"{"mode":"linear"}"#).unwrap();
        assert_eq!(linear, TriggerEffectConfig::Linear { start: 1, strength: 2 });
        let weapon: TriggerEffectConfig = serde_json::from_str(r#"{"mode":"weapon","start":2,"end":5,"strength":7}"#).unwrap();
        assert_eq!(weapon, TriggerEffectConfig::Weapon { start: 2, end: 5, strength: 7 });
        let weapon_default: TriggerEffectConfig = serde_json::from_str(r#"{"mode":"weapon"}"#).unwrap();
        assert_eq!(weapon_default, TriggerEffectConfig::safety_wall());
        let multi: TriggerEffectConfig =
            serde_json::from_str(r#"{"mode":"multi_zone","strengths":[0,0,1,2,3,7,8,0,0,0]}"#).unwrap();
        assert_eq!(
            multi,
            TriggerEffectConfig::MultiZone {
                strengths: [0, 0, 1, 2, 3, 7, 8, 0, 0, 0]
            }
        );
        let multi_default: TriggerEffectConfig = serde_json::from_str(r#"{"mode":"multi_zone"}"#).unwrap();
        assert_eq!(multi_default, TriggerEffectConfig::MultiZone { strengths: [0; 10] });
        let vibration: TriggerEffectConfig =
            serde_json::from_str(r#"{"mode":"vibration","position":2,"amplitude":6,"frequency":30}"#).unwrap();
        assert_eq!(
            vibration,
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency: 30
            }
        );
        let vibration_default: TriggerEffectConfig = serde_json::from_str(r#"{"mode":"vibration"}"#).unwrap();
        assert_eq!(
            vibration_default,
            TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency: 30
            }
        );
        // Serialization keeps the expected tag and snake_case mode names.
        let json = serde_json::to_value(TriggerEffectConfig::soft_damping()).unwrap();
        assert_eq!(json["mode"], "linear");
        assert_eq!(json["start"], 1);
        assert_eq!(json["strength"], 2);
        let json = serde_json::to_value(TriggerEffectConfig::MultiZone { strengths: [1; 10] }).unwrap();
        assert_eq!(json["mode"], "multi_zone");
        let json = serde_json::to_value(TriggerEffectConfig::Vibration {
            position: 1,
            amplitude: 2,
            frequency: 3,
        })
        .unwrap();
        assert_eq!(json["mode"], "vibration");
        // Camel-case alias for multi_zone is accepted.
        let aliased: TriggerEffectConfig = serde_json::from_str(r#"{"mode":"multiZone","strengths":[1,0,0,0,0,0,0,0,0,0]}"#).unwrap();
        assert_eq!(aliased, TriggerEffectConfig::MultiZone { strengths: [1, 0, 0, 0, 0, 0, 0, 0, 0, 0] });
    }

    #[test]
    fn trigger_side_serde_and_other() {
        assert_eq!(TriggerSide::Left.other(), TriggerSide::Right);
        assert_eq!(TriggerSide::Right.other(), TriggerSide::Left);
        assert_eq!(serde_json::to_string(&TriggerSide::Left).unwrap(), "\"left\"");
        assert_eq!(serde_json::from_str::<TriggerSide>("\"right\"").unwrap(), TriggerSide::Right);
    }
}
