//! Complete DualSense output-report state and USB/Bluetooth report construction.
//!
//! Everything the app controls on the controller — lightbar, player lights, microphone LED,
//! both adaptive triggers and speaker routing — is held in one [`PadOutputState`] and written
//! as a complete 63-byte USB output report (`0x02`), so a light update can never wipe a
//! playing trigger or a route change can never wipe the lightbar.
//!
//! Hardware rules reproduced from the upstream `PadOutput` / `OutputReport`:
//!
//! - No report produced here ever sets `valid_flag0` bits `0x01`/`0x02` (compatible rumble /
//!   rumble select would switch the voice coils off) or `valid_flag2` bit `0x04`; only the
//!   connection-time unlock report sets `0x01`. Motors stay at zero.
//! - `lightbar_setup` (`valid_flag2` bit 1, report byte 42 = `0x02`) replays the controller's
//!   start-up fade when sent, and that fade owns the centre player LED. With the player LEDs
//!   on it is therefore sent only in the first report of a connection; with them off it is
//!   sent as before in every report.
//! - Player-lights (`valid_flag1` `0x10`, byte 44) and microphone LED (`valid_flag1` `0x01`,
//!   byte 9: 0 off, 1 on, 2 pulse) are always written as part of the complete state.
//! - Speaker routing is opt-in: `speaker_route == None` leaves `valid_flag0` bit 7
//!   (audio control) and byte 8 (`audio_control`) untouched, so a periodic output report does
//!   not overwrite the Bluetooth audio configuration's routing every 33 ms. Only an explicit
//!   `Some(SpeakerRoute::Speaker)` / `Some(SpeakerRoute::Headphones)` writes the route.

use serde::{Deserialize, Serialize};

use crate::protocol::{wrap_bt_output, BT_REPORT_LENGTH, USB_OUTPUT_REPORT_ID, USB_OUTPUT_REPORT_LENGTH};
use crate::triggers::{encode_trigger, TriggerEffectConfig, TriggerSide};

/// Explicit "trigger off" bytes: mode `0x05`, ten zero parameters.
pub const TRIGGER_OFF_BYTES: [u8; 11] = [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// Where output channels 1/2 are routed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerRoute {
    /// Headphone jack (default).
    #[default]
    Headphones,
    /// The controller's built-in speaker (only the right channel is audible).
    Speaker,
}

/// The complete state written to a DualSense output report.
///
/// Defaults describe a neutral, safe output: black lightbar, player lights off, microphone
/// LED off, both triggers explicitly off, headphone routing and no lightbar setup sent yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PadOutputState {
    /// Lightbar RGB, written to report bytes 45..48.
    pub lightbar: [u8; 3],
    /// Five-bit player-light mask (bit 0 = leftmost), written to byte 44. 0 = all dark.
    pub player_leds: u8,
    /// Microphone LED mode: 0 = off, 1 = on, 2 = pulse (values above 2 clamp to pulse).
    pub mic_led: u8,
    /// Eleven encoded bytes for the left trigger (L2), written to report bytes 22..33.
    pub left_trigger: [u8; 11],
    /// Eleven encoded bytes for the right trigger (R2), written to report bytes 11..22.
    pub right_trigger: [u8; 11],
    /// Speaker routing for channels 1/2. `None` (default) leaves the controller's audio
    /// route untouched: report byte 8 is not written and `valid_flag0` bit 7 is not set.
    pub speaker_route: Option<SpeakerRoute>,
    /// Whether the one-shot `lightbar_setup` has been sent on this connection.
    pub lightbar_setup_sent: bool,
}

impl Default for PadOutputState {
    fn default() -> Self {
        Self {
            lightbar: [0, 0, 0],
            player_leds: 0,
            mic_led: 0,
            left_trigger: TRIGGER_OFF_BYTES,
            right_trigger: TRIGGER_OFF_BYTES,
            speaker_route: None,
            lightbar_setup_sent: false,
        }
    }
}

impl PadOutputState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the lightbar RGB.
    pub fn set_lightbar(&mut self, r: u8, g: u8, b: u8) -> &mut Self {
        self.lightbar = [r, g, b];
        self
    }

    /// Set the five-bit player-light mask (bits above bit 4 are ignored).
    pub fn set_player_leds(&mut self, mask: u8) -> &mut Self {
        self.player_leds = mask & 0x1f;
        self
    }

    /// Set the microphone LED mode (0 off, 1 on, 2 pulse; higher values clamp to 2).
    pub fn set_mic_led(&mut self, mode: u8) -> &mut Self {
        self.mic_led = mode.min(2);
        self
    }

    /// Set one trigger from already-encoded eleven-byte trigger data.
    pub fn set_trigger_bytes(&mut self, side: TriggerSide, bytes: [u8; 11]) -> &mut Self {
        match side {
            TriggerSide::Left => self.left_trigger = bytes,
            TriggerSide::Right => self.right_trigger = bytes,
        }
        self
    }

    /// Encode a [`TriggerEffectConfig`] into the chosen trigger slot.
    pub fn set_trigger(&mut self, side: TriggerSide, effect: &TriggerEffectConfig) -> &mut Self {
        self.set_trigger_bytes(side, encode_trigger(effect))
    }

    /// Set both trigger blocks at once (left first, then right).
    pub fn set_triggers(&mut self, left: [u8; 11], right: [u8; 11]) -> &mut Self {
        self.left_trigger = left;
        self.right_trigger = right;
        self
    }

    /// Set the speaker route, or `None` to leave the controller's current routing untouched.
    pub fn set_speaker_route(&mut self, route: Option<SpeakerRoute>) -> &mut Self {
        self.speaker_route = route;
        self
    }

    /// Hand the controller back to a game: turn both triggers off, route audio back to the
    /// headphones and reset lights/player/microphone indicators to dark.
    ///
    /// Build and send one report afterwards ([`PadOutputState::build_usb_report`] or
    /// [`PadOutputState::passthrough_release_report`]) to make the controller let go of the
    /// custom effects. The next report also carries the lightbar setup again.
    pub fn reset_for_passthrough(&mut self) {
        self.lightbar = [0, 0, 0];
        self.player_leds = 0;
        self.mic_led = 0;
        self.left_trigger = TRIGGER_OFF_BYTES;
        self.right_trigger = TRIGGER_OFF_BYTES;
        self.speaker_route = None;
        self.lightbar_setup_sent = false;
    }

    /// Reset for passthrough and return the single release report to send.
    ///
    /// The returned report carries the one-shot lightbar setup (like a fresh state's first
    /// report), while the state itself is left fully reset (`lightbar_setup_sent` is false
    /// again), so it compares equal to [`PadOutputState::default`] and the next custom frame
    /// sets the lightbar up anew.
    pub fn passthrough_release_report(&mut self) -> [u8; USB_OUTPUT_REPORT_LENGTH] {
        self.reset_for_passthrough();
        let report = self.build_usb_report();
        self.lightbar_setup_sent = false;
        report
    }

    /// Compose the complete 63-byte USB output report (`0x02`) for the current state and
    /// return it. Only `lightbar_setup_sent` changes.
    ///
    /// The report never sets `valid_flag0` bits `0x01`/`0x02` or `valid_flag2` bit `0x04`;
    /// motors (bytes 3 and 4) stay zero.
    pub fn build_usb_report(&mut self) -> [u8; USB_OUTPUT_REPORT_LENGTH] {
        let mut report = [0u8; USB_OUTPUT_REPORT_LENGTH];
        report[0] = USB_OUTPUT_REPORT_ID;

        // Triggers: complete state, valid bits in valid_flag0. 0x04 right, 0x08 left.
        report[1] |= 0x04 | 0x08;
        report[11..22].copy_from_slice(&self.right_trigger);
        report[22..33].copy_from_slice(&self.left_trigger);

        // Lightbar: valid_flag1 bit 2, full brightness (byte 43 = 0).
        report[2] |= 0x04;
        let player_mask = self.player_leds & 0x1f;
        let player_on = player_mask != 0;
        // lightbar_setup replays the start-up fade, which fades the centre player LED. With
        // the player lights on, send it once per connection; with them off, every report as
        // before. (When they are off the setup is harmless: no player light is lit.)
        if !player_on || !self.lightbar_setup_sent {
            report[39] |= 0x02; // valid_flag2: lightbar setup
            report[42] = 0x02; // lightbar_setup: cancel start-up animation, accept custom colour
            self.lightbar_setup_sent = true;
        }
        report[43] = 0x00;
        report[45..48].copy_from_slice(&self.lightbar);

        // Player lights (valid_flag1 0x10, byte 44, bits 0..4 left to right).
        report[2] |= 0x10;
        report[44] = player_mask;
        // Microphone LED (valid_flag1 0x01, byte 9: 0 off, 1 on, 2 pulse). Only the LED:
        // power_save_control (byte 10) is never touched.
        report[2] |= 0x01;
        report[9] = self.mic_led.min(2);

        // Speaker routing is opt-in: None leaves valid_flag0 bit 7 clear and byte 8 unwritten
        // (so periodic reports do not clobber the Bluetooth audio configuration's route).
        match self.speaker_route {
            Some(SpeakerRoute::Speaker) => {
                report[1] |= 0x80 | 0x20;
                report[2] |= 0x80;
                report[6] = 0x64; // speaker volume
                report[8] = 0x30; // audio control: high nibble 3 = speaker
                report[38] = 0x02; // audio_control2: required for speaker routing
            }
            Some(SpeakerRoute::Headphones) => {
                report[1] |= 0x80;
                report[8] = 0x00;
            }
            None => {}
        }

        // Bytes 3/4 are motors and stay zero. Never set compatible rumble / rumble select or
        // the new-firmware rumble bit: they would switch the voice coils off.
        debug_assert_eq!(report[1] & 0x03, 0);
        debug_assert_eq!(report[39] & 0x04, 0);
        report
    }

    /// Build the USB report and wrap it as a Bluetooth `0x31` output packet with sequence
    /// nibble `seq` and CRC-32.
    pub fn build_bt_report(&mut self, seq: u8) -> [u8; BT_REPORT_LENGTH] {
        let usb = self.build_usb_report();
        wrap_bt_output(&usb, seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_report_has_complete_state_and_never_disables_coils() {
        let mut state = PadOutputState::default();
        let report = state.build_usb_report();
        assert_eq!(report[0], 0x02);
        assert_eq!(report.len(), 63);
        // valid_flag0: both triggers only; no audio route by default, no 0x01 / 0x02.
        assert_eq!(report[1], 0x0C);
        assert_eq!(report[1] & 0x80, 0, "audio control is opt-in");
        assert_eq!(report[6], 0);
        assert_eq!(report[8], 0, "audio_control is not written when route is None");
        assert_eq!(report[38], 0);
        assert_eq!(report[1] & 0x03, 0);
        // valid_flag1: lightbar, player lights, mic LED; no speaker bit; valid_flag2: setup only.
        assert_eq!(report[2], 0x04 | 0x10 | 0x01);
        assert_eq!(report[39], 0x02);
        assert_eq!(report[39] & 0x04, 0);
        assert_eq!(report[3], 0);
        assert_eq!(report[4], 0);
        // Triggers are explicitly off and their valid bits are set.
        assert_eq!(&report[11..22], &TRIGGER_OFF_BYTES);
        assert_eq!(&report[22..33], &TRIGGER_OFF_BYTES);
        // Lightbar dark, brightness max, setup flag, player/mic dark, headphones.
        assert_eq!(report[42], 0x02);
        assert_eq!(report[43], 0x00);
        assert_eq!(report[44], 0);
        assert_eq!(&report[45..48], &[0, 0, 0]);
        assert_eq!(report[8], 0);
        assert_eq!(report[9], 0);
    }

    #[test]
    fn triggers_land_in_their_slots_with_both_valid_bits() {
        let mut state = PadOutputState::default();
        state.set_trigger(TriggerSide::Left, &TriggerEffectConfig::soft_damping());
        state.set_trigger(TriggerSide::Right, &TriggerEffectConfig::safety_wall());
        let report = state.build_usb_report();
        assert_eq!(report[1] & 0x0C, 0x0C);
        assert_eq!(&report[11..22], &[0x25, 0x48, 0x00, 7, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            &report[22..33],
            &[0x21, 0xFE, 0x03, 0x48, 0x92, 0x24, 0x09, 0, 0, 0, 0],
            "Linear uses 0x21 zone feedback (zones 1..=9 at strength 2)"
        );
        assert_eq!(report[1] & 0x03, 0);
        assert_eq!(report[39] & 0x04, 0);
    }

    #[test]
    fn lightbar_and_player_lights_share_the_report() {
        let mut state = PadOutputState::default();
        state.set_lightbar(1, 2, 3).set_player_leds(0b00100).set_mic_led(2);
        let first = state.build_usb_report();
        assert_eq!(&first[45..48], &[1, 2, 3]);
        assert_eq!(first[43], 0);
        assert_eq!(first[2] & 0x10, 0x10);
        assert_eq!(first[44], 0b00100);
        assert_eq!(first[2] & 0x01, 0x01);
        assert_eq!(first[9], 2);
        assert!(state.lightbar_setup_sent);
        assert_eq!(first[39] & 0x02, 0x02);
        assert_eq!(first[42], 0x02);

        // The next report keeps the player lights and lightbar but does NOT repeat setup,
        // which would fade the centre player LED out.
        let second = state.build_usb_report();
        assert_eq!(second[39] & 0x02, 0);
        assert_eq!(second[42], 0);
        assert_eq!(second[2] & 0x10, 0x10);
        assert_eq!(second[44], 0b00100);
        assert_eq!(&second[45..48], &[1, 2, 3]);
        for _ in 0..20 {
            let report = state.build_usb_report();
            assert_eq!(report[39] & 0x02, 0, "setup only once while player lights are on");
            assert_eq!(report[44], 0b00100);
        }
    }

    #[test]
    fn setup_is_repeated_every_report_when_player_lights_are_off() {
        let mut state = PadOutputState::default();
        state.set_lightbar(0, 77, 255);
        for _ in 0..3 {
            let report = state.build_usb_report();
            assert_eq!(report[39] & 0x02, 0x02);
            assert_eq!(report[42], 0x02);
            assert_eq!(&report[45..48], &[0, 77, 255]);
        }
        // Turning the player lights on afterwards does not replay the start-up animation; it
        // was already cancelled for this connection.
        state.set_player_leds(0b00100);
        let report = state.build_usb_report();
        assert_eq!(report[44], 0b00100);
        assert_eq!(report[39] & 0x02, 0);
    }

    #[test]
    fn player_and_mic_values_are_masked_and_clamped() {
        let mut state = PadOutputState::default();
        state.set_player_leds(0xFF).set_mic_led(99);
        assert_eq!(state.player_leds, 0x1F);
        assert_eq!(state.mic_led, 2);
        let report = state.build_usb_report();
        assert_eq!(report[44], 0x1F);
        assert_eq!(report[9], 2);
        state.set_mic_led(1);
        assert_eq!(state.build_usb_report()[9], 1);
        state.set_mic_led(0);
        assert_eq!(state.build_usb_report()[9], 0);
    }

    #[test]
    fn speaker_route_bytes_match_the_hardware_probe() {
        let mut state = PadOutputState::default();
        // Default None: no audio route bits are written at all.
        let untouched = state.build_usb_report();
        assert_eq!(untouched[1] & 0x80, 0);
        assert_eq!(untouched[1] & 0x20, 0);
        assert_eq!(untouched[8], 0);
        assert_eq!(untouched[6], 0);
        assert_eq!(untouched[38], 0);
        assert_eq!(untouched[2] & 0x80, 0);

        state.set_speaker_route(Some(SpeakerRoute::Speaker));
        let report = state.build_usb_report();
        assert_eq!(report[1] & 0xA0, 0xA0);
        assert_eq!(report[2] & 0x80, 0x80);
        assert_eq!(report[6], 0x64);
        assert_eq!(report[8], 0x30);
        assert_eq!(report[38], 0x02);
        assert_eq!(report[1] & 0x03, 0);

        state.set_speaker_route(Some(SpeakerRoute::Headphones));
        let report = state.build_usb_report();
        assert_eq!(report[1] & 0x80, 0x80);
        assert_eq!(report[1] & 0x20, 0);
        assert_eq!(report[2] & 0x80, 0);
        assert_eq!(report[8], 0);
        assert_eq!(report[6], 0);
        assert_eq!(report[38], 0);
        assert_eq!(report[1] & 0x03, 0);

        // Clearing the route again stops writing valid_flag0 bit 7.
        state.set_speaker_route(None);
        let report = state.build_usb_report();
        assert_eq!(report[1] & 0x80, 0);
        assert_eq!(report[1] & 0x20, 0);
        assert_eq!(report[6], 0);
        assert_eq!(report[8], 0);
        assert_eq!(report[38], 0);
    }

    #[test]
    fn reset_for_passthrough_turns_triggers_off_and_clears_state() {
        let mut state = PadOutputState::default();
        state
            .set_lightbar(10, 20, 30)
            .set_player_leds(0b10101)
            .set_mic_led(1)
            .set_speaker_route(Some(SpeakerRoute::Speaker))
            .set_trigger(TriggerSide::Left, &TriggerEffectConfig::soft_damping())
            .set_trigger(TriggerSide::Right, &TriggerEffectConfig::safety_wall());
        let active = state.build_usb_report();
        assert_eq!(active[44], 0b10101);
        assert_eq!(active[8], 0x30);
        assert_eq!(active[1] & 0x80, 0x80);

        state.reset_for_passthrough();
        assert_eq!(state.lightbar, [0, 0, 0]);
        assert_eq!(state.player_leds, 0);
        assert_eq!(state.mic_led, 0);
        assert_eq!(state.left_trigger, TRIGGER_OFF_BYTES);
        assert_eq!(state.right_trigger, TRIGGER_OFF_BYTES);
        assert_eq!(state.speaker_route, None);
        assert!(!state.lightbar_setup_sent);

        let release = state.passthrough_release_report();
        assert_eq!(&release[11..22], &TRIGGER_OFF_BYTES);
        assert_eq!(&release[22..33], &TRIGGER_OFF_BYTES);
        assert_eq!(release[1] & 0x04, 0x04);
        assert_eq!(release[1] & 0x08, 0x08);
        assert_eq!(release[1] & 0x80, 0, "passthrough stops forcing an audio route");
        assert_eq!(release[1] & 0x20, 0);
        assert_eq!(release[6], 0);
        assert_eq!(release[8], 0);
        assert_eq!(release[38], 0);
        assert_eq!(release[44], 0);
        assert_eq!(release[9], 0);
        assert_eq!(&release[45..48], &[0, 0, 0]);
        assert_eq!(release[39], 0x02);
        assert_eq!(release[42], 0x02);
        assert_eq!(release[1] & 0x03, 0);
        assert_eq!(release[39] & 0x04, 0);
        assert!(!state.lightbar_setup_sent, "release leaves the state fully reset");
        assert_eq!(state, PadOutputState::default());
    }

    #[test]
    fn no_report_ever_disables_the_voice_coils() {
        // Deterministic pseudo-random state sweep, like upstream's property test.
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        for _ in 0..500 {
            let mut left_trigger = [0u8; 11];
            let mut right_trigger = [0u8; 11];
            for slot in left_trigger.iter_mut().chain(right_trigger.iter_mut()) {
                *slot = next() as u8;
            }
            let mut state = PadOutputState {
                lightbar: [next() as u8, next() as u8, next() as u8],
                player_leds: next() as u8,
                mic_led: next() as u8,
                left_trigger,
                right_trigger,
                speaker_route: match next() % 3 {
                    0 => Some(SpeakerRoute::Speaker),
                    1 => Some(SpeakerRoute::Headphones),
                    _ => None,
                },
                ..PadOutputState::default()
            };
            let report = state.build_usb_report();
            assert_eq!(report[1] & 0x03, 0, "valid_flag0 rumble bits");
            assert_eq!(report[39] & 0x04, 0, "valid_flag2 new-firmware rumble bit");
            assert_eq!(report[3], 0);
            assert_eq!(report[4], 0);
            assert_eq!(report[0], 0x02);
            match state.speaker_route {
                None => {
                    assert_eq!(report[1] & 0x80, 0, "None must not set audio control");
                    assert_eq!(report[1] & 0x20, 0);
                    assert_eq!(report[8], 0);
                }
                Some(SpeakerRoute::Headphones) => {
                    assert_eq!(report[1] & 0x80, 0x80);
                    assert_eq!(report[8], 0);
                }
                Some(SpeakerRoute::Speaker) => {
                    assert_eq!(report[1] & 0xA0, 0xA0);
                    assert_eq!(report[8], 0x30);
                    assert_eq!(report[2] & 0x80, 0x80);
                    assert_eq!(report[38], 0x02);
                }
            }
        }
    }

    #[test]
    fn bluetooth_wrapped_output_carries_the_same_state_and_valid_crc() {
        let mut state = PadOutputState::default();
        state.set_lightbar(9, 8, 7).set_player_leds(0b00100);
        let _ = state.build_usb_report(); // consume the one-shot lightbar setup
        let usb = state.build_usb_report();
        let packet = state.build_bt_report(3);
        assert_eq!(packet.len(), 78);
        assert_eq!(packet[0], 0x31);
        assert_eq!(packet[1], 0x30);
        assert_eq!(packet[2], 0x10);
        assert_eq!(&packet[3..65], &usb[1..63]);
        let crc = crate::protocol::crc32_dualsense(0xa2, &packet[..74]);
        assert_eq!(u32::from_le_bytes(packet[74..78].try_into().unwrap()), crc);
        // The wrapped copy still never disables the coils.
        assert_eq!(packet[3] & 0x03, 0);
        assert_eq!(packet[41] & 0x04, 0);
    }

    #[test]
    fn state_serde_round_trips() {
        let mut state = PadOutputState::default();
        state
            .set_lightbar(1, 2, 3)
            .set_player_leds(0b01010)
            .set_mic_led(1)
            .set_speaker_route(Some(SpeakerRoute::Speaker))
            .set_trigger(TriggerSide::Left, &TriggerEffectConfig::heavy_damping());
        let json = serde_json::to_string(&state).unwrap();
        let back: PadOutputState = serde_json::from_str(&json).unwrap();
        assert_eq!(back, state);
    }
}
