//! DualSense wire protocol.
//!
//! Byte layouts follow Linux `hid-playstation` and the upstream DS Control firmware-tested code:
//! USB input report `0x01`, IMU calibration feature report `0x05`, USB output report `0x02`,
//! Bluetooth input/output report `0x31`, Bluetooth audio configuration `0x31` and microphone
//! control `0x32`. All offsets are into the buffer that includes the report id when one is
//! present (USB `0x01`/`0x02`), and into the 78-byte Bluetooth packet when framed.

use serde::{Deserialize, Serialize};

use crate::haptic::soft_clip;

/// Input report family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    #[default]
    Usb,
    Bluetooth,
}

/// Report ids and lengths used by the DualSense.
pub const USB_REPORT_ID: u8 = 0x01;
pub const USB_INPUT_REPORT_LENGTH: usize = 64;
pub const USB_OUTPUT_REPORT_ID: u8 = 0x02;
pub const USB_OUTPUT_REPORT_LENGTH: usize = 63;
pub const BT_REPORT_ID: u8 = 0x31;
pub const BT_REPORT_LENGTH: usize = 78;
pub const BT_MIC_CONTROL_ID: u8 = 0x32;
pub const BT_MIC_CONTROL_LENGTH: usize = 142;
pub const CALIBRATION_REPORT_ID: u8 = 0x05;
pub const CALIBRATION_REPORT_LENGTH: usize = 41;

/// Resolution constants shared with `hid-playstation`.
pub const GYRO_RES_PER_DEG_S: f64 = 1024.0;
pub const ACC_RES_PER_G: f64 = 8192.0;
pub const TIMESTAMP_HZ: f64 = 3_000_000.0;

/// A bitmask of DualSense buttons, including the DualSense Edge inputs.
///
/// The wire layout is the upstream `Buttons` option set: the 23 named buttons cover every
/// standard button plus `FN_LEFT`, `FN_RIGHT`, `PADDLE_LEFT` and `PADDLE_RIGHT` on the Edge.
/// `Serialize`/`Deserialize` are transparent over the `u32` bitmask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Buttons(pub u32);

impl Buttons {
    pub const NONE: Self = Self(0);

    pub const CROSS: Self = Self(1 << 0);
    pub const CIRCLE: Self = Self(1 << 1);
    pub const SQUARE: Self = Self(1 << 2);
    pub const TRIANGLE: Self = Self(1 << 3);
    pub const L1: Self = Self(1 << 4);
    pub const R1: Self = Self(1 << 5);
    pub const L2: Self = Self(1 << 6);
    pub const R2: Self = Self(1 << 7);
    pub const L3: Self = Self(1 << 8);
    pub const R3: Self = Self(1 << 9);
    pub const CREATE: Self = Self(1 << 10);
    pub const OPTIONS: Self = Self(1 << 11);
    pub const PS: Self = Self(1 << 12);
    pub const TOUCHPAD: Self = Self(1 << 13);
    pub const MUTE: Self = Self(1 << 14);
    pub const DPAD_UP: Self = Self(1 << 15);
    pub const DPAD_DOWN: Self = Self(1 << 16);
    pub const DPAD_LEFT: Self = Self(1 << 17);
    pub const DPAD_RIGHT: Self = Self(1 << 18);
    pub const FN_LEFT: Self = Self(1 << 19);
    pub const FN_RIGHT: Self = Self(1 << 20);
    pub const PADDLE_LEFT: Self = Self(1 << 21);
    pub const PADDLE_RIGHT: Self = Self(1 << 22);

    /// Every named bit, paired with its upstream camelCase name.
    pub const NAMED: [(&'static str, Buttons); 23] = [
        ("cross", Self::CROSS),
        ("circle", Self::CIRCLE),
        ("square", Self::SQUARE),
        ("triangle", Self::TRIANGLE),
        ("l1", Self::L1),
        ("r1", Self::R1),
        ("l2", Self::L2),
        ("r2", Self::R2),
        ("l3", Self::L3),
        ("r3", Self::R3),
        ("create", Self::CREATE),
        ("options", Self::OPTIONS),
        ("ps", Self::PS),
        ("touchpad", Self::TOUCHPAD),
        ("mute", Self::MUTE),
        ("dpadUp", Self::DPAD_UP),
        ("dpadDown", Self::DPAD_DOWN),
        ("dpadLeft", Self::DPAD_LEFT),
        ("dpadRight", Self::DPAD_RIGHT),
        ("fnLeft", Self::FN_LEFT),
        ("fnRight", Self::FN_RIGHT),
        ("paddleLeft", Self::PADDLE_LEFT),
        ("paddleRight", Self::PADDLE_RIGHT),
    ];

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// Whether every bit of `other` is set in `self`.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Upstream camelCase names of the pressed buttons, in bit order.
    pub fn names(self) -> Vec<&'static str> {
        Self::NAMED
            .iter()
            .filter(|(_, button)| self.contains(*button))
            .map(|(name, _)| *name)
            .collect()
    }

    /// Look up a button by its upstream camelCase name (also accepts snake_case).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::NAMED
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name) || candidate.eq_ignore_ascii_case(&name.replace('_', "")))
            .map(|(_, button)| *button)
    }
}

impl std::ops::BitOr for Buttons {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Buttons {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl std::ops::BitAnd for Buttons {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl From<u32> for Buttons {
    fn from(bits: u32) -> Self {
        Self(bits)
    }
}

impl From<Buttons> for u32 {
    fn from(buttons: Buttons) -> Self {
        buttons.0
    }
}

/// One touchpad contact, as parsed from report bytes 33..40.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TouchPoint {
    pub active: bool,
    pub id: u8,
    /// 0..=1919
    pub x: u16,
    /// 0..=1079
    pub y: u16,
}

/// Per-axis IMU calibration: `value = (raw - bias) * numer / denom`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxisCalibration {
    pub bias: f64,
    pub numer: f64,
    pub denom: f64,
}

impl Default for AxisCalibration {
    fn default() -> Self {
        Self {
            bias: 0.0,
            numer: 1.0,
            denom: 1.0,
        }
    }
}

/// IMU calibration parsed from feature report `0x05`, or the identity fallback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImuCalibration {
    pub gyro: [AxisCalibration; 3],
    pub accel: [AxisCalibration; 3],
}

impl ImuCalibration {
    /// Fallback used when the calibration report has not been read or is unusable:
    /// gyroscope at 16.384 LSB/(deg/s), accelerometer at 8192 LSB/g.
    pub fn identity() -> Self {
        Self {
            gyro: [AxisCalibration {
                bias: 0.0,
                numer: GYRO_RES_PER_DEG_S,
                denom: 16.384,
            }; 3],
            accel: [AxisCalibration {
                bias: 0.0,
                numer: 1.0,
                denom: 1.0,
            }; 3],
        }
    }
}

impl Default for ImuCalibration {
    fn default() -> Self {
        Self::identity()
    }
}

/// Decoded controller state from a USB `0x01` or Bluetooth `0x31` input report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputState {
    /// Left stick x, -1..=1 (right positive).
    pub left_x: f64,
    /// Left stick y, -1..=1 (down positive).
    pub left_y: f64,
    /// Right stick x, -1..=1 (right positive).
    pub right_x: f64,
    /// Right stick y, -1..=1 (down positive).
    pub right_y: f64,
    /// L2 analog travel, 0..=1.
    pub l2: f64,
    /// R2 analog travel, 0..=1.
    pub r2: f64,
    pub buttons: Buttons,
    /// Gyroscope in deg/s: `[pitch(x), yaw(y), roll(z)]`.
    pub gyro: [f64; 3],
    /// Accelerometer in g: `[x, y, z]` (flat face up is about `[0, 1, 0]`).
    pub accel: [f64; 3],
    /// 3 MHz sensor timestamp, wraps.
    pub timestamp: u32,
    pub touch: [TouchPoint; 2],
    /// Battery percentage, 0..=100.
    pub battery: u8,
    pub charging: bool,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            left_x: 0.0,
            left_y: 0.0,
            right_x: 0.0,
            right_y: 0.0,
            l2: 0.0,
            r2: 0.0,
            buttons: Buttons::NONE,
            gyro: [0.0; 3],
            accel: [0.0, 1.0, 0.0],
            timestamp: 0,
            touch: [TouchPoint::default(); 2],
            battery: 0,
            charging: false,
        }
    }
}

/// IEEE 802.3 CRC-32 (reflected polynomial `0xEDB8_8320`, init/final `0xFFFF_FFFF`)
/// starting with `prefix` followed by `data`.
///
/// This is zlib's `crc32` over `[prefix] ++ data`: pass `0xa1` for Bluetooth input and
/// Bluetooth audio packets, and `0xa2` for Bluetooth output reports.
pub fn crc32_dualsense(prefix: u8, data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in std::iter::once(prefix).chain(data.iter().copied()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn crc32_bytes_le(crc: u32) -> [u8; 4] {
    crc.to_le_bytes()
}

fn read_s16(bytes: &[u8], offset: usize) -> f64 {
    f64::from(i16::from_le_bytes([bytes[offset], bytes[offset + 1]]))
}

fn axis_calibrated(cal: &AxisCalibration, raw: f64) -> f64 {
    // `ImuCalibration` is public and deserializable, so it may come from an untrusted or
    // hand-edited JSON document. Any non-finite field, a zero denominator or a calculation
    // that overflows falls back to the uncalibrated raw reading (always finite: it comes
    // from an int16); non-finite raw input becomes 0 instead of poisoning the state.
    if !raw.is_finite() {
        return 0.0;
    }
    if !cal.bias.is_finite()
        || !cal.numer.is_finite()
        || !cal.denom.is_finite()
        || cal.denom == 0.0
    {
        raw
    } else {
        let value = (raw - cal.bias) * cal.numer / cal.denom;
        if value.is_finite() {
            value
        } else {
            raw
        }
    }
}

fn stick_axis(raw: u8) -> f64 {
    ((f64::from(raw) - 128.0) / 127.0).clamp(-1.0, 1.0)
}

fn buttons_from_bytes(b0: u8, b1: u8, b2: u8) -> Buttons {
    let mut buttons = Buttons::NONE;
    let hat = b0 & 0x0f;
    if matches!(hat, 0 | 1 | 7) {
        buttons.insert(Buttons::DPAD_UP);
    }
    if matches!(hat, 1..=3) {
        buttons.insert(Buttons::DPAD_RIGHT);
    }
    if matches!(hat, 3..=5) {
        buttons.insert(Buttons::DPAD_DOWN);
    }
    if matches!(hat, 5..=7) {
        buttons.insert(Buttons::DPAD_LEFT);
    }
    let bits: [(u8, u8, Buttons); 19] = [
        (b0, 0x10, Buttons::SQUARE),
        (b0, 0x20, Buttons::CROSS),
        (b0, 0x40, Buttons::CIRCLE),
        (b0, 0x80, Buttons::TRIANGLE),
        (b1, 0x01, Buttons::L1),
        (b1, 0x02, Buttons::R1),
        (b1, 0x04, Buttons::L2),
        (b1, 0x08, Buttons::R2),
        (b1, 0x10, Buttons::CREATE),
        (b1, 0x20, Buttons::OPTIONS),
        (b1, 0x40, Buttons::L3),
        (b1, 0x80, Buttons::R3),
        (b2, 0x01, Buttons::PS),
        (b2, 0x02, Buttons::TOUCHPAD),
        (b2, 0x04, Buttons::MUTE),
        (b2, 0x10, Buttons::FN_LEFT),
        (b2, 0x20, Buttons::FN_RIGHT),
        (b2, 0x40, Buttons::PADDLE_LEFT),
        (b2, 0x80, Buttons::PADDLE_RIGHT),
    ];
    for (byte, mask, button) in bits {
        if byte & mask != 0 {
            buttons.insert(button);
        }
    }
    buttons
}

fn parse_state_block(block: &[u8; USB_INPUT_REPORT_LENGTH], cal: &ImuCalibration) -> InputState {
    let mut gyro = [0.0f64; 3];
    let mut accel = [0.0f64; 3];
    for i in 0..3 {
        let raw_gyro = read_s16(block, 16 + 2 * i);
        gyro[i] = axis_calibrated(&cal.gyro[i], raw_gyro) / GYRO_RES_PER_DEG_S;
        let raw_accel = read_s16(block, 22 + 2 * i);
        accel[i] = axis_calibrated(&cal.accel[i], raw_accel) / ACC_RES_PER_G;
    }
    let timestamp = u32::from_le_bytes([block[28], block[29], block[30], block[31]]);

    let mut touch = [TouchPoint::default(); 2];
    for (i, point) in touch.iter_mut().enumerate() {
        let p = 33 + 4 * i;
        let raw_x = u16::from(block[p + 1]) | (u16::from(block[p + 2] & 0x0f) << 8);
        let raw_y = u16::from(block[p + 2] >> 4) | (u16::from(block[p + 3]) << 4);
        *point = TouchPoint {
            active: block[p] & 0x80 == 0,
            id: block[p] & 0x7f,
            x: raw_x,
            y: raw_y,
        };
    }

    let capacity = block[53] & 0x0f;
    let charging = block[53] >> 4;
    InputState {
        left_x: stick_axis(block[1]),
        left_y: stick_axis(block[2]),
        right_x: stick_axis(block[3]),
        right_y: stick_axis(block[4]),
        l2: f64::from(block[5]) / 255.0,
        r2: f64::from(block[6]) / 255.0,
        buttons: buttons_from_bytes(block[8], block[9], block[10]),
        gyro,
        accel,
        timestamp,
        touch,
        battery: if charging == 2 {
            100
        } else {
            (u16::from(capacity) * 10 + 5).min(100) as u8
        },
        charging: charging == 1,
    }
}

/// Parse a USB input report (`report_id == 1`).
///
/// Accepts either the 64-byte report with its report id or the 63 state bytes without one
/// (some platforms strip the id). Returns `None` for any other report or length.
pub fn parse_usb_input(report_id: u32, bytes: &[u8], cal: &ImuCalibration) -> Option<InputState> {
    if report_id != u32::from(USB_REPORT_ID) {
        return None;
    }
    let block: [u8; USB_INPUT_REPORT_LENGTH] = if bytes.len() == USB_INPUT_REPORT_LENGTH && bytes[0] == USB_REPORT_ID {
        let mut block = [0u8; USB_INPUT_REPORT_LENGTH];
        block.copy_from_slice(bytes);
        block
    } else if bytes.len() == USB_INPUT_REPORT_LENGTH - 1 {
        let mut block = [0u8; USB_INPUT_REPORT_LENGTH];
        block[0] = USB_REPORT_ID;
        block[1..].copy_from_slice(bytes);
        block
    } else {
        return None;
    };
    Some(parse_state_block(&block, cal))
}

/// Parse a Bluetooth input report (`0x31`, 78 bytes, valid CRC-32, control frame).
///
/// Control frames carry the 63-byte USB state block in bytes `2..65`; microphone frames
/// (`packet[1] & 0x02 != 0`) and other report ids are rejected.
pub fn parse_bt_input(report_id: u32, bytes: &[u8], cal: &ImuCalibration) -> Option<InputState> {
    if report_id != u32::from(BT_REPORT_ID) || bytes.len() != BT_REPORT_LENGTH || bytes[0] != BT_REPORT_ID {
        return None;
    }
    let expected = crc32_dualsense(0xa1, &bytes[..BT_REPORT_LENGTH - 4]);
    let actual = u32::from_le_bytes([
        bytes[BT_REPORT_LENGTH - 4],
        bytes[BT_REPORT_LENGTH - 3],
        bytes[BT_REPORT_LENGTH - 2],
        bytes[BT_REPORT_LENGTH - 1],
    ]);
    if actual != expected {
        return None;
    }
    if bytes[1] & 0x0f != 1 {
        return None;
    }
    let mut block = [0u8; USB_INPUT_REPORT_LENGTH];
    block[0] = USB_REPORT_ID;
    block[1..].copy_from_slice(&bytes[2..65]);
    Some(parse_state_block(&block, cal))
}

/// On Bluetooth, report `0x01` is the short report a controller sends until its calibration
/// (feature report `0x05`) was read: the handler should re-read the calibration.
pub fn is_bt_short_report(report_id: u32) -> bool {
    report_id == u32::from(USB_REPORT_ID)
}

/// Whether a Bluetooth report carries a microphone audio frame: at least 74 bytes, id `0x31`
/// and bit 1 of byte 1 set (`[1]`, control bit cleared).
pub fn is_bt_mic_packet(bytes: &[u8]) -> bool {
    bytes.len() >= 74 && bytes[0] == BT_REPORT_ID && (bytes[1] & 0x02) != 0
}

/// Parse feature report `0x05` (41 bytes including the id) into IMU calibration.
///
/// Algorithm follows `hid-playstation`'s `dualsense_get_calibration_data`. Missing, short,
/// mis-numbered or obviously bogus (clone-controller) data yields [`ImuCalibration::identity`].
pub fn parse_calibration(bytes: &[u8]) -> ImuCalibration {
    if bytes.len() < CALIBRATION_REPORT_LENGTH || bytes[0] != CALIBRATION_REPORT_ID {
        return ImuCalibration::identity();
    }
    let speed_2x = read_s16(bytes, 19) + read_s16(bytes, 21);
    let gyro = [(1, 7, 9), (3, 11, 13), (5, 15, 17)].map(|(bias, plus, minus)| AxisCalibration {
        bias: read_s16(bytes, bias),
        numer: speed_2x * GYRO_RES_PER_DEG_S,
        denom: read_s16(bytes, plus) - read_s16(bytes, minus),
    });
    let accel = [(23, 25), (27, 29), (31, 33)].map(|(plus, minus)| {
        let range_2g = read_s16(bytes, plus) - read_s16(bytes, minus);
        AxisCalibration {
            bias: read_s16(bytes, plus) - range_2g / 2.0,
            numer: 2.0 * ACC_RES_PER_G,
            denom: range_2g,
        }
    });
    let sane = gyro
        .iter()
        .chain(accel.iter())
        .all(|c| c.denom != 0.0 && (c.numer / c.denom).abs() < 1e4);
    if sane {
        ImuCalibration { gyro, accel }
    } else {
        ImuCalibration::identity()
    }
}

/// USB "unlock" report: only `valid_flag0 = 0x01` (compatible rumble) with both motors at zero.
///
/// Sent once when a connection is established so the voice coils are re-enabled after any
/// program (including an older DS Control) switched them off with "rumble select" `0x02`.
/// No other report produced by this crate sets `valid_flag0` bits `0x01`/`0x02` or
/// `valid_flag2` bit `0x04`.
pub fn build_usb_unlock_report() -> [u8; USB_OUTPUT_REPORT_LENGTH] {
    let mut report = [0u8; USB_OUTPUT_REPORT_LENGTH];
    report[0] = USB_OUTPUT_REPORT_ID;
    report[1] = 0x01;
    report
}

/// Bluetooth control feature report ID (`0x08`, 47 bytes including 4-byte CRC-32).
pub const BT_POWER_OFF_FEATURE_REPORT_ID: u8 = 0x08;
/// Total byte length of the DualSense Bluetooth control feature report (`0x08`).
pub const BT_POWER_OFF_FEATURE_REPORT_LEN: usize = 47;
/// CRC-32 seed prefix byte used by DualSense Bluetooth feature reports (`0x53`).
pub const BT_FEATURE_CRC_PREFIX: u8 = 0x53;
/// Command byte in feature report `0x08` that disconnects Bluetooth and powers off the controller.
pub const BT_CONTROL_POWER_OFF: u8 = 0x02;

/// Build the 47-byte Bluetooth feature report (`0x08`) that instructs DualSense / DualSense Edge
/// firmware to disconnect Bluetooth and power off immediately (preserving host pairing).
pub fn build_bt_power_off_feature_report() -> [u8; BT_POWER_OFF_FEATURE_REPORT_LEN] {
    let mut report = [0u8; BT_POWER_OFF_FEATURE_REPORT_LEN];
    report[0] = BT_POWER_OFF_FEATURE_REPORT_ID;
    report[1] = BT_CONTROL_POWER_OFF;
    let crc_offset = BT_POWER_OFF_FEATURE_REPORT_LEN - 4;
    let crc = crc32_dualsense(BT_FEATURE_CRC_PREFIX, &report[..crc_offset]);
    report[crc_offset..].copy_from_slice(&crc32_bytes_le(crc));
    report
}

/// Seal the CRC-32 of a Bluetooth report in place: the last four bytes become the little-endian
/// CRC-32 of `0xa2` followed by all bytes before them. Works for 78-byte `0x31`/`0x32` audio
/// reports and 142-byte `0x32` microphone control packets alike.
pub fn seal_bt_packet(packet: &mut [u8]) {
    let Some(crc_offset) = packet.len().checked_sub(4) else {
        return;
    };
    let crc = crc32_dualsense(0xa2, &packet[..crc_offset]);
    packet[crc_offset..].copy_from_slice(&crc32_bytes_le(crc));
}

/// Frame a 63-byte USB output report as a Bluetooth `0x31` report.
///
/// `packet[0] = 0x31`, `packet[1] = seq << 4`, `packet[2] = 0x10`, then bytes `1..63` of the USB
/// report at `3..65`, zero padding to 74 bytes and the CRC-32.
pub fn wrap_bt_output(usb_report: &[u8; USB_OUTPUT_REPORT_LENGTH], seq: u8) -> [u8; BT_REPORT_LENGTH] {
    let mut packet = [0u8; BT_REPORT_LENGTH];
    packet[0] = BT_REPORT_ID;
    packet[1] = seq << 4;
    packet[2] = 0x10;
    packet[3..65].copy_from_slice(&usb_report[1..USB_OUTPUT_REPORT_LENGTH]);
    seal_bt_packet(&mut packet);
    packet
}

/// Bluetooth audio configuration packet (unsealed, sequence 0): speaker volume and pre-gain
/// at maximum, with only the audio valid bits (`0xE0`, `0x82`) set so lights, triggers and
/// coils are left untouched. Set `packet[1] = seq << 4` and call [`seal_bt_packet`] before
/// sending.
pub fn build_bt_audio_config() -> [u8; BT_REPORT_LENGTH] {
    let mut packet = [0u8; BT_REPORT_LENGTH];
    packet[0] = BT_REPORT_ID;
    packet[2] = 0x10;
    packet[3] = 0xE0;
    packet[4] = 0x82;
    packet[8] = 0x7F;
    packet[9] = 0x40;
    packet[10] = 0x31;
    packet[40] = 0x07;
    packet
}

/// Bluetooth microphone control packet (`0x32`, 142 bytes, unsealed).
///
/// `open = true` sends `0xFF` to open the microphone, `false` sends `0xFE` to close it.
/// `counter` is the audio counter shared with [`BluetoothComposer::take_counter`]. Call
/// [`seal_bt_packet`] before sending.
pub fn build_bt_mic_control(open: bool, counter: u8) -> [u8; BT_MIC_CONTROL_LENGTH] {
    let mut packet = [0u8; BT_MIC_CONTROL_LENGTH];
    packet[0] = BT_MIC_CONTROL_ID;
    packet[2] = 0x91;
    packet[3] = 7;
    packet[4] = if open { 0xFF } else { 0xFE };
    packet[9] = 48;
    packet[10] = counter;
    packet[11] = 0x92;
    packet[12] = 64;
    packet
}

/// Convert 48 kHz stereo PCM to the coils' Bluetooth format: interleaved signed 8-bit stereo
/// at 3 kHz, each sample the mean of 16 input samples that each pass [`soft_clip`] first.
///
/// The two channels must have equal length; an empty or mismatched pair yields no bytes.
/// Partial final blocks are averaged over 16 samples (zero-padded) and scaled by 127 with
/// halves rounded away from zero, matching the hardware-tested upstream encoder.
pub fn coil_pcm_from_48k(left: &[f32], right: &[f32]) -> Vec<u8> {
    if left.len() != right.len() || left.is_empty() {
        return Vec::new();
    }
    let mut pcm = Vec::with_capacity(2 * left.len().div_ceil(16));
    let sample_byte = |average: f32| -> u8 {
        let clamped = average.clamp(-1.0, 1.0);
        ((clamped * 127.0).round() as i8) as u8
    };
    for start in (0..left.len()).step_by(16) {
        let end = (start + 16).min(left.len());
        let mut sum_left = 0.0f32;
        let mut sum_right = 0.0f32;
        for i in start..end {
            sum_left += soft_clip(left[i]);
            sum_right += soft_clip(right[i]);
        }
        pcm.push(sample_byte(sum_left / 16.0));
        pcm.push(sample_byte(sum_right / 16.0));
    }
    pcm
}

/// Composer that shares one Bluetooth audio report stream between the voice coils and the
/// speaker, faithfully reproducing the hardware-tested upstream `BluetoothComposer`:
///
/// - the coils go first; each coil report carries 64 interleaved int8 samples and advances
///   the audio counter by one;
/// - a speaker report carries two 31-byte Opus frames and advances the counter by two, and it
///   leaves the next tick free (`speaker_turn` is false on that tick);
/// - all reports use flags `0x66 | (microphone ? 1 : 0)` and the coil buffer depth
///   `coil_depth(reports) = 8 * clamp(1, 6, reports)` so a cue waits for exactly itself;
/// - `next` returns the packet **without** sequence (`packet[1] = 0`) and CRC (last four
///   bytes zero); [`BluetoothComposer::next_sealed`] fills both, or the caller can set
///   `packet[1] = seq << 4` and call [`seal_bt_packet`].
#[derive(Debug, Clone)]
pub struct BluetoothComposer {
    /// Whether the microphone is open; included in the flags byte and must match the
    /// microphone control packet's state.
    pub microphone: bool,
    coil: Vec<u8>,
    coil_pos: usize,
    depth: u8,
    counter: u8,
    rest: bool,
}

impl BluetoothComposer {
    /// Bytes in one speaker Opus frame.
    pub const SPEAKER_FRAME: usize = 31;
    /// Speaker buffer depth byte (`48`).
    pub const SPEAKER_DEPTH: u8 = 48;
    /// Sample interval of one coil report: 32 samples at 3 kHz.
    pub const COIL_INTERVAL: f64 = 32.0 / 3000.0;

    /// Buffer depth for a cue of `reports` coil reports: `8 * clamp(1, 6, reports)`.
    ///
    /// One report (the scroll tick) plays as it arrives; a cue of six reports or more is
    /// capped at the old 48.
    pub fn coil_depth(reports: usize) -> u8 {
        8 * reports.clamp(1, 6) as u8
    }

    /// Convert 48 kHz stereo PCM to the coils' Bluetooth format; see [`coil_pcm_from_48k`].
    pub fn coil_pcm_from_48k(left: &[f32], right: &[f32]) -> Vec<u8> {
        coil_pcm_from_48k(left, right)
    }

    pub fn new() -> Self {
        Self {
            microphone: false,
            coil: Vec::new(),
            coil_pos: 0,
            depth: Self::coil_depth(6),
            counter: 0,
            rest: false,
        }
    }

    /// Whether any coil samples are still waiting to be sent.
    pub fn coiling(&self) -> bool {
        self.coil_pos < self.coil.len()
    }

    /// Whether this tick may carry the speaker: coils first, and a speaker report leaves the
    /// following tick free.
    pub fn speaker_turn(&self) -> bool {
        !self.coiling() && !self.rest
    }

    /// Flags byte: `0x66 | (microphone ? 1 : 0)`.
    pub fn flags(&self) -> u8 {
        0x66 | u8::from(self.microphone)
    }

    /// The audio counter for a report sent outside the composer (the microphone toggle),
    /// which advances the shared counter by one.
    pub fn take_counter(&mut self) -> u8 {
        let value = self.counter;
        self.counter = self.counter.wrapping_add(1);
        value
    }

    /// Reset the stream as on a new connection: stop the coils, close the microphone, reset
    /// the counter and restore the default six-report coil depth.
    pub fn reset(&mut self) {
        self.coil.clear();
        self.coil_pos = 0;
        self.microphone = false;
        self.counter = 0;
        self.rest = false;
        self.depth = Self::coil_depth(6);
    }

    /// Queue interleaved int8 stereo at 3 kHz (`coil_pcm_from_48k`); replaces anything still
    /// playing. The buffer depth becomes `coil_depth((pcm.len() + 63) / 64)`.
    pub fn play_coil(&mut self, pcm: &[u8]) {
        self.coil.clear();
        self.coil.extend_from_slice(pcm);
        self.coil_pos = 0;
        self.depth = Self::coil_depth(pcm.len().div_ceil(64));
    }

    /// Alias for [`BluetoothComposer::play_coil`].
    pub fn play(&mut self, pcm: &[u8]) {
        self.play_coil(pcm);
    }

    pub fn stop_coil(&mut self) {
        self.coil.clear();
        self.coil_pos = 0;
    }

    fn take_coil(&mut self, count: usize) -> [u8; 64] {
        let mut chunk = [0u8; 64];
        let remaining = self.coil.len().saturating_sub(self.coil_pos);
        let take = remaining.min(count).min(64);
        if take > 0 {
            chunk[..take].copy_from_slice(&self.coil[self.coil_pos..self.coil_pos + take]);
            self.coil_pos += take;
        }
        if self.coil_pos >= self.coil.len() {
            self.coil.clear();
            self.coil_pos = 0;
        }
        chunk
    }

    fn frame(&mut self, step: u8, coil_depth: u8, blocks: &[u8]) -> [u8; BT_REPORT_LENGTH] {
        let counter = self.counter;
        self.counter = self.counter.wrapping_add(step);
        let mut packet = [0u8; BT_REPORT_LENGTH];
        packet[0] = BT_REPORT_ID;
        packet[2] = 0x91;
        packet[3] = 4;
        packet[4] = self.flags();
        packet[5] = Self::SPEAKER_DEPTH;
        packet[6] = coil_depth;
        packet[7] = counter;
        packet[8..8 + blocks.len()].copy_from_slice(blocks);
        packet
    }

    /// This tick's report without sequence or checksum, or `None` when there is nothing to
    /// send. `speaker_frames` is one report's two Opus frames (62 bytes), pulled only on a
    /// speaker turn. Coil and speaker never share a report.
    pub fn next(&mut self, speaker_frames: Option<&[u8]>) -> Option<[u8; BT_REPORT_LENGTH]> {
        if self.coiling() {
            self.rest = false;
            let depth = self.depth;
            let mut blocks = [0u8; 66];
            blocks[0] = 0x92;
            blocks[1] = 64;
            blocks[2..].copy_from_slice(&self.take_coil(64));
            return Some(self.frame(1, depth, &blocks));
        }
        if !self.speaker_turn() {
            self.rest = false;
            return None;
        }
        let voice = speaker_frames?;
        if voice.len() != 2 * Self::SPEAKER_FRAME {
            return None;
        }
        self.rest = true;
        let mut blocks = [0u8; 64];
        blocks[0] = 0xD3;
        blocks[1] = Self::SPEAKER_FRAME as u8;
        blocks[2..].copy_from_slice(voice);
        Some(self.frame(2, Self::coil_depth(6), &blocks))
    }

    /// Convenience: [`BluetoothComposer::next`], then set the sequence nibble and seal the
    /// CRC-32 (`0xa2`).
    pub fn next_sealed(&mut self, speaker_frames: Option<&[u8]>, seq: u8) -> Option<[u8; BT_REPORT_LENGTH]> {
        let mut packet = self.next(speaker_frames)?;
        packet[1] = seq << 4;
        seal_bt_packet(&mut packet);
        Some(packet)
    }
}

impl Default for BluetoothComposer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_usb_state() -> [u8; USB_INPUT_REPORT_LENGTH] {
        let mut r = [0u8; USB_INPUT_REPORT_LENGTH];
        r[0] = 0x01;
        r[1..5].copy_from_slice(&[128, 128, 128, 128]);
        r[8] = 0x08;
        r[33] = 0x80;
        r[37] = 0x80;
        r
    }

    fn set_s16(bytes: &mut [u8], offset: usize, value: i16) {
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn bt_input_from_usb(block: &[u8; USB_INPUT_REPORT_LENGTH]) -> [u8; BT_REPORT_LENGTH] {
        let mut packet = [0u8; BT_REPORT_LENGTH];
        packet[0] = 0x31;
        packet[1] = 0x01;
        packet[2..65].copy_from_slice(&block[1..]);
        let crc = crc32_dualsense(0xa1, &packet[..74]);
        packet[74..].copy_from_slice(&crc.to_le_bytes());
        packet
    }

    #[test]
    fn crc_matches_zlib_reference_values() {
        // Reference values from Python's zlib.crc32(bytes([prefix]) + data), the same function
        // the hardware-tested upstream used.
        assert_eq!(crc32_dualsense(0xa1, &[0u8; 73]), 0x8CD3_CE82);
        assert_eq!(crc32_dualsense(0xa2, &[0u8; 73]), 0x7E72_EB2E);
        assert_eq!(crc32_dualsense(0x00, &[0u8; 73]), 0x95E7_48EF, "0x00 prefix is zlib's plain crc32 of 74 zeros");
        // A different prefix gives a different checksum.
        assert_ne!(crc32_dualsense(0xa1, b"abc"), crc32_dualsense(0xa2, b"abc"));
    }

    #[test]
    fn unlock_report_only_sets_compatible_rumble() {
        let report = build_usb_unlock_report();
        assert_eq!(report.len(), 63);
        assert_eq!(report[0], 0x02);
        assert_eq!(report[1], 0x01);
        assert!(report[2..].iter().all(|&b| b == 0));
    }

    #[test]
    fn bt_power_off_feature_report_has_valid_header_and_feature_crc() {
        let report = build_bt_power_off_feature_report();
        assert_eq!(report.len(), 47);
        assert_eq!(report[0], 0x08);
        assert_eq!(report[1], 0x02);
        assert!(report[2..43].iter().all(|&b| b == 0));
        let expected = crc32_dualsense(0x53, &report[..43]);
        assert_eq!(&report[43..47], &expected.to_le_bytes());
    }

    #[test]
    fn bt_output_is_framed_with_zlib_crc() {
        let mut report = [0u8; 63];
        report[0] = 0x02;
        for (i, byte) in report.iter_mut().enumerate().skip(1) {
            *byte = (i * 7 + 3) as u8;
        }
        let packet = wrap_bt_output(&report, 5);
        assert_eq!(packet.len(), 78);
        assert_eq!(&packet[0..3], &[0x31, 0x50, 0x10]);
        assert_eq!(&packet[3..65], &report[1..63]);
        assert_eq!(&packet[65..74], &[0u8; 9]);
        assert_eq!(&packet[74..], &[178, 200, 232, 9], "zlib: 0x09E8C8B2 over 0xa2 and 74 bytes");
    }

    #[test]
    fn audio_and_mic_control_packets_match_hardware_bytes() {
        let mut config = build_bt_audio_config();
        assert_eq!(&config[0..11], &[0x31, 0x00, 0x10, 0xE0, 0x82, 0, 0, 0, 0x7F, 0x40, 0x31]);
        assert_eq!(config[40], 0x07);
        assert!(config[74..].iter().all(|&b| b == 0), "returned unsealed");
        config[1] = 3 << 4;
        seal_bt_packet(&mut config);
        assert_eq!(&config[74..], &[0xEC, 0x51, 0xA8, 0x2E], "zlib: 0x2EA851EC");

        let open = build_bt_mic_control(true, 9);
        assert_eq!(open.len(), 142);
        assert_eq!(&open[0..5], &[0x32, 0x00, 0x91, 7, 0xFF]);
        assert_eq!(&open[9..13], &[48, 9, 0x92, 64]);
        let mut sealed = open;
        seal_bt_packet(&mut sealed);
        assert_eq!(&sealed[138..], &[0xDB, 0xD7, 0x5E, 0xBE], "zlib: 0xBE5ED7DB");

        let close = build_bt_mic_control(false, 12);
        assert_eq!(close[4], 0xFE);
        assert_eq!(close[10], 12);
    }

    #[test]
    fn seal_bt_packet_handles_short_buffers_without_panicking() {
        let mut short = [0u8; 3];
        seal_bt_packet(&mut short);
        assert_eq!(short, [0u8; 3]);
        let mut empty: [u8; 0] = [];
        seal_bt_packet(&mut empty);
    }

    #[test]
    fn usb_input_accepts_64_and_63_bytes_and_rejects_others() {
        let cal = ImuCalibration::identity();
        let mut b64 = blank_usb_state();
        b64[1] = 0;
        b64[2] = 255;
        b64[5] = 255;
        b64[6] = 51;
        let parsed = parse_usb_input(1, &b64, &cal).expect("64-byte report");
        assert_eq!(parsed.left_x, -1.0);
        assert_eq!(parsed.left_y, 1.0);
        assert_eq!(parsed.l2, 1.0);
        assert!((parsed.r2 - 0.2).abs() < 1e-9);
        let parsed63 = parse_usb_input(1, &b64[1..], &cal).expect("63-byte report");
        assert_eq!(parsed, parsed63);
        assert!(parse_usb_input(2, &b64, &cal).is_none());
        assert!(parse_usb_input(1, &[0u8; 62], &cal).is_none());
        assert!(parse_usb_input(1, &[0u8; 65], &cal).is_none());
        let mut wrong_id = b64;
        wrong_id[0] = 0x31;
        assert!(parse_usb_input(1, &wrong_id, &cal).is_none());
    }

    #[test]
    fn every_button_bit_and_the_dpad_hat_decode() {
        let cal = ImuCalibration::identity();
        let cases: [(usize, u8, Buttons); 19] = [
            (8, 0x10, Buttons::SQUARE),
            (8, 0x20, Buttons::CROSS),
            (8, 0x40, Buttons::CIRCLE),
            (8, 0x80, Buttons::TRIANGLE),
            (9, 0x01, Buttons::L1),
            (9, 0x02, Buttons::R1),
            (9, 0x04, Buttons::L2),
            (9, 0x08, Buttons::R2),
            (9, 0x10, Buttons::CREATE),
            (9, 0x20, Buttons::OPTIONS),
            (9, 0x40, Buttons::L3),
            (9, 0x80, Buttons::R3),
            (10, 0x01, Buttons::PS),
            (10, 0x02, Buttons::TOUCHPAD),
            (10, 0x04, Buttons::MUTE),
            (10, 0x10, Buttons::FN_LEFT),
            (10, 0x20, Buttons::FN_RIGHT),
            (10, 0x40, Buttons::PADDLE_LEFT),
            (10, 0x80, Buttons::PADDLE_RIGHT),
        ];
        for (byte, mask, button) in cases {
            let mut r = blank_usb_state();
            r[byte] |= mask;
            assert_eq!(parse_usb_input(1, &r, &cal).unwrap().buttons, button, "{button:?}");
        }
        assert_eq!(Buttons::NAMED.len(), 23);

        let hats: [(u8, Buttons); 10] = [
            (0, Buttons::DPAD_UP),
            (1, Buttons::DPAD_UP.union(Buttons::DPAD_RIGHT)),
            (2, Buttons::DPAD_RIGHT),
            (3, Buttons::DPAD_RIGHT.union(Buttons::DPAD_DOWN)),
            (4, Buttons::DPAD_DOWN),
            (5, Buttons::DPAD_DOWN.union(Buttons::DPAD_LEFT)),
            (6, Buttons::DPAD_LEFT),
            (7, Buttons::DPAD_LEFT.union(Buttons::DPAD_UP)),
            (8, Buttons::NONE),
            (15, Buttons::NONE),
        ];
        for (hat, expected) in hats {
            let mut r = blank_usb_state();
            r[8] = hat;
            assert_eq!(parse_usb_input(1, &r, &cal).unwrap().buttons, expected, "hat {hat}");
        }
        let mut r = blank_usb_state();
        r[8] = 0x22; // east + cross: low nibble and high nibble independent
        let buttons = parse_usb_input(1, &r, &cal).unwrap().buttons;
        assert_eq!(buttons, Buttons::DPAD_RIGHT.union(Buttons::CROSS));
        assert_eq!(buttons.names(), vec!["cross", "dpadRight"]);
        assert_eq!(Buttons::from_name("dpad_right"), Some(Buttons::DPAD_RIGHT));
        assert_eq!(Buttons::from_name("DPADUP"), Some(Buttons::DPAD_UP));
        assert_eq!(Buttons::from_name("nope"), None);
    }

    #[test]
    fn touch_timestamp_battery_and_imu_decode() {
        let cal = ImuCalibration::identity();
        let mut r = blank_usb_state();
        // Touch 0: active, id 5, x=1919 (0x77F), y=1079 (0x437)
        r[33..37].copy_from_slice(&[0x05, 0x7F, 0x77, 0x43]);
        // Touch 1: lifted, id 9, x=0x010, y=0x032
        r[37..41].copy_from_slice(&[0x89, 0x10, 0x20, 0x03]);
        r[28..32].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
        set_s16(&mut r, 16, 16384); // 1000 deg/s uncalibrated
        set_s16(&mut r, 22, -8192); // -1 g
        set_s16(&mut r, 24, 8192); // +1 g on y
        let s = parse_usb_input(1, &r, &cal).unwrap();
        assert_eq!(s.touch[0], TouchPoint { active: true, id: 5, x: 1919, y: 1079 });
        assert_eq!(s.touch[1], TouchPoint { active: false, id: 9, x: 0x010, y: 0x032 });
        assert_eq!(s.timestamp, u32::MAX);
        assert!((s.gyro[0] - 1000.0).abs() < 1e-9);
        assert!((s.accel[0] + 1.0).abs() < 1e-9);
        assert!((s.accel[1] - 1.0).abs() < 1e-9, "default accel y is 1 g when raw is 0");
        assert_eq!(s.buttons, Buttons::NONE);
        assert_eq!(s.touch[0].x, 1919);
        assert_eq!(s.touch[1].y, 0x032);
    }

    #[test]
    fn battery_capacity_and_charging_decode() {
        let cal = ImuCalibration::identity();
        let mut r = blank_usb_state();
        r[53] = 0x07;
        let s = parse_usb_input(1, &r, &cal).unwrap();
        assert_eq!((s.battery, s.charging), (75, false));
        r[53] = 0x13;
        let s = parse_usb_input(1, &r, &cal).unwrap();
        assert_eq!((s.battery, s.charging), (35, true));
        r[53] = 0x2A;
        let s = parse_usb_input(1, &r, &cal).unwrap();
        assert_eq!((s.battery, s.charging), (100, false));
    }

    #[test]
    fn bluetooth_input_checks_id_length_crc_and_control_flag() {
        let cal = ImuCalibration::identity();
        let mut block = blank_usb_state();
        block[1] = 64;
        block[8] = 0x48; // released d-pad hat (8) + circle (0x40)
        let packet = bt_input_from_usb(&block);
        let expected = parse_usb_input(1, &block, &cal).unwrap();
        let actual = parse_bt_input(0x31, &packet, &cal).expect("valid BT control report");
        assert_eq!(actual, expected);
        assert_eq!(actual.buttons, Buttons::CIRCLE);

        let mut flipped = packet;
        flipped[35] ^= 1;
        assert!(parse_bt_input(0x31, &flipped, &cal).is_none(), "one bit of state changed");
        let mut other_id = packet;
        other_id[0] = 0x01;
        assert!(parse_bt_input(0x31, &other_id, &cal).is_none());
        assert!(parse_bt_input(0x01, &packet, &cal).is_none());
        assert!(parse_bt_input(0x31, &packet[..77], &cal).is_none());
        let mut mic_flag = packet;
        mic_flag[1] = 0x03; // microphone frame bit set
        // Re-seal after changing the control byte so only the control-frame check rejects it.
        let crc = crc32_dualsense(0xa1, &mic_flag[..74]);
        mic_flag[74..].copy_from_slice(&crc.to_le_bytes());
        assert!(parse_bt_input(0x31, &mic_flag, &cal).is_none());
        assert!(is_bt_mic_packet(&mic_flag));
        assert!(!is_bt_mic_packet(&packet));
        assert!(!is_bt_mic_packet(&packet[..73]));
    }

    #[test]
    fn bluetooth_short_report_and_mic_packet_detection() {
        assert!(is_bt_short_report(1));
        assert!(!is_bt_short_report(0x31));
        assert!(!is_bt_short_report(2));
        let mut packet = [0u8; 78];
        packet[0] = 0x31;
        packet[1] = 0x02;
        assert!(is_bt_mic_packet(&packet));
        packet[1] = 0x01;
        assert!(!is_bt_mic_packet(&packet));
        let mut short = [0u8; 74];
        short[0] = 0x31;
        short[1] = 0x02;
        assert!(is_bt_mic_packet(&short), "74 bytes is the minimum microphone report");
        assert!(!is_bt_mic_packet(&short[..73]));
    }

    #[test]
    fn calibration_parses_hid_playstation_math_and_falls_back_to_identity() {
        assert_eq!(parse_calibration(&[]), ImuCalibration::identity());
        assert_eq!(parse_calibration(&[0u8; 41]), ImuCalibration::identity());
        let mut zeros = [0u8; 41];
        zeros[0] = 0x05;
        assert_eq!(parse_calibration(&zeros), ImuCalibration::identity(), "zero denominators");

        let mut r = [0u8; 41];
        r[0] = 0x05;
        set_s16(&mut r, 1, 10);
        set_s16(&mut r, 3, -20);
        set_s16(&mut r, 5, 30);
        set_s16(&mut r, 7, 12000);
        set_s16(&mut r, 9, 4000);
        set_s16(&mut r, 11, 13000);
        set_s16(&mut r, 13, 5000);
        set_s16(&mut r, 15, 14000);
        set_s16(&mut r, 17, 6000);
        set_s16(&mut r, 19, 1000);
        set_s16(&mut r, 21, 500);
        set_s16(&mut r, 23, 16384);
        set_s16(&mut r, 25, 0);
        set_s16(&mut r, 27, 16384);
        set_s16(&mut r, 29, 0);
        set_s16(&mut r, 31, 16384);
        set_s16(&mut r, 33, 0);
        let cal = parse_calibration(&r);
        assert_ne!(cal, ImuCalibration::identity());
        assert_eq!(
            cal.gyro[0],
            AxisCalibration {
                bias: 10.0,
                numer: 1500.0 * 1024.0,
                denom: 8000.0
            }
        );
        assert_eq!(cal.gyro[1].bias, -20.0);
        assert_eq!(cal.gyro[2].denom, 8000.0);
        // accel bias = plus - range/2 = 16384 - 8192
        assert_eq!(
            cal.accel[0],
            AxisCalibration {
                bias: 8192.0,
                numer: 16384.0,
                denom: 16384.0
            }
        );
        assert_eq!(cal.accel[2].bias, 8192.0);

        // And the parsed calibration is applied when decoding a report.
        let mut block = blank_usb_state();
        set_s16(&mut block, 16, 16384);
        set_s16(&mut block, 24, 16384);
        let state = parse_usb_input(1, &block, &cal).unwrap();
        let expected = (16384.0 - 10.0) * (1500.0 * 1024.0) / 8000.0 / 1024.0;
        assert!((state.gyro[0] - expected).abs() < 1e-9);
        assert!((state.accel[1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn coil_pcm_clips_averages_and_rounds_like_upstream() {
        let left = [vec![1.0f32; 16], vec![-0.5f32; 16], vec![0.25f32; 8]].concat();
        let right = [vec![-2.0f32; 16], vec![0.0f32; 16], vec![1.0f32; 8]].concat();
        assert_eq!(
            coil_pcm_from_48k(&left, &right),
            vec![97, (-122i8) as u8, (-59i8) as u8, 0, 16, 48]
        );
        assert!(coil_pcm_from_48k(&[], &[]).is_empty());
        assert!(coil_pcm_from_48k(&[1.0], &[]).is_empty(), "channels must match");
        assert_eq!(BluetoothComposer::coil_pcm_from_48k(&left, &right), coil_pcm_from_48k(&left, &right));
    }

    #[test]
    fn coil_depth_follows_reports_clamped_to_one_through_six() {
        assert_eq!(BluetoothComposer::coil_depth(0), 8);
        assert_eq!(BluetoothComposer::coil_depth(1), 8);
        assert_eq!(BluetoothComposer::coil_depth(2), 16);
        assert_eq!(BluetoothComposer::coil_depth(3), 24);
        assert_eq!(BluetoothComposer::coil_depth(6), 48);
        assert_eq!(BluetoothComposer::coil_depth(7), 48);
        assert_eq!(BluetoothComposer::coil_depth(100), 48);
    }

    #[test]
    fn composer_gives_coils_every_tick_and_speaker_every_other() {
        let mut composer = BluetoothComposer::new();
        let voice = vec![0xABu8; 2 * BluetoothComposer::SPEAKER_FRAME];
        assert!(composer.next(None).is_none(), "nothing to send");
        assert!(composer.next(Some(&voice[..10])).is_none(), "wrong speaker frame size");

        let spoken = composer.next(Some(&voice)).expect("speaker report");
        assert_eq!(&spoken[0..10], &[0x31, 0, 0x91, 4, 0x66, 48, 48, 0, 0xD3, 31]);
        assert_eq!(&spoken[10..72], &voice[..]);
        assert!(!composer.speaker_turn(), "a speaker report leaves the next tick free");
        assert!(composer.next(Some(&voice)).is_none());
        assert!(composer.speaker_turn());

        composer.play_coil(&(0..100).map(|i| i as u8).collect::<Vec<_>>());
        composer.microphone = true;
        let first = composer.next(Some(&voice)).expect("coils go before the speaker");
        assert_eq!(&first[0..10], &[0x31, 0, 0x91, 4, 0x67, 48, 16, 2, 0x92, 64]);
        assert_eq!(&first[10..74], &(0..64).map(|i| i as u8).collect::<Vec<_>>()[..]);
        let second = composer.next(Some(&voice)).expect("second coil chunk");
        assert_eq!(second[7], 3);
        assert_eq!(&second[10..46], &(64..100).map(|i| i as u8).collect::<Vec<_>>()[..]);
        assert!(second[46..].iter().all(|&b| b == 0), "the last piece is filled with silence");
        assert!(!composer.coiling());
        assert_eq!(composer.take_counter(), 4);
        assert_eq!(composer.next(Some(&voice)).unwrap()[7], 5);

        composer.reset();
        assert!(!composer.microphone);
        assert_eq!(composer.take_counter(), 0);
        assert_eq!(composer.flags(), 0x66);
        assert!(composer.next(Some(&voice)).is_some());
    }

    #[test]
    fn composer_last_chunk_is_zero_padded_and_sealed_packets_are_valid() {
        let mut composer = BluetoothComposer::new();
        composer.play_coil(&(0..100u8).collect::<Vec<_>>());
        let first = composer.next(None).unwrap();
        let second = composer.next(None).unwrap();
        assert_eq!(first[6], 16);
        assert_eq!(second[6], 16);
        assert_eq!(&second[10..46], &(64..100u8).collect::<Vec<_>>()[..]);
        assert!(second[46..].iter().all(|&b| b == 0), "the last piece is filled with silence");
        assert!(composer.next(None).is_none(), "speaker turn with no frames");
        let voice = [0x55u8; 2 * BluetoothComposer::SPEAKER_FRAME];
        assert!(composer.next(Some(&voice)).is_some());
        assert!(composer.next(None).is_none(), "a speaker report consumes the next tick");
        assert!(composer.next(Some(&voice)).is_some());

        let mut sealed = BluetoothComposer::new();
        assert!(sealed.next_sealed(None, 7).is_none(), "nothing to send yet");
        sealed.play_coil(&[0u8; 64]);
        let packet = sealed.next_sealed(None, 7).unwrap();
        assert_eq!(packet[1], 0x70);
        let expected = crc32_dualsense(0xa2, &packet[..74]);
        assert_eq!(u32::from_le_bytes(packet[74..78].try_into().unwrap()), expected);
    }

    #[test]
    fn transport_round_trips_and_buttons_serialize_transparently() {
        let usb = serde_json::to_string(&Transport::Usb).unwrap();
        assert_eq!(usb, "\"usb\"");
        assert_eq!(serde_json::from_str::<Transport>("\"bluetooth\"").unwrap(), Transport::Bluetooth);
        let pressed = Buttons::CROSS.union(Buttons::FN_LEFT);
        let json = serde_json::to_string(&pressed).unwrap();
        assert_eq!(json, (Buttons::CROSS.bits() | Buttons::FN_LEFT.bits()).to_string());
        assert_eq!(serde_json::from_str::<Buttons>(&json).unwrap(), pressed);
    }

    #[test]
    fn malformed_imu_calibration_falls_back_to_finite_uncalibrated_values() {
        let mut block = blank_usb_state();
        set_s16(&mut block, 16, 16384); // gyro x raw: 16384 / 1024 = 16 when fallback
        set_s16(&mut block, 18, -8192); // gyro y raw: -8192 / 1024 = -8
        set_s16(&mut block, 22, 8192); // accel x raw: 8192 / 8192 = 1
        set_s16(&mut block, 24, -4096); // accel y raw: -4096 / 8192 = -0.5

        let bad_axes = [
            AxisCalibration {
                bias: f64::NAN,
                numer: 1.0,
                denom: 1.0,
            },
            AxisCalibration {
                bias: 0.0,
                numer: f64::NAN,
                denom: 1.0,
            },
            AxisCalibration {
                bias: 0.0,
                numer: 1.0,
                denom: f64::NAN,
            },
            AxisCalibration {
                bias: f64::INFINITY,
                numer: 1.0,
                denom: 1.0,
            },
            AxisCalibration {
                bias: 0.0,
                numer: f64::NEG_INFINITY,
                denom: 1.0,
            },
            AxisCalibration {
                bias: 0.0,
                numer: 1.0,
                denom: f64::INFINITY,
            },
            AxisCalibration {
                bias: 0.0,
                numer: 1.0,
                denom: 0.0,
            },
            AxisCalibration {
                bias: 0.0,
                numer: f64::MAX,
                denom: 1e-300, // multiplication overflows to infinity
            },
            AxisCalibration {
                bias: 0.0,
                numer: 1e300,
                denom: 1e-300, // division overflows to infinity
            },
        ];
        for axis in bad_axes {
            let cal = ImuCalibration {
                gyro: [axis; 3],
                accel: [axis; 3],
            };
            let state = parse_usb_input(1, &block, &cal).unwrap();
            assert!(
                state.gyro.iter().all(|value| value.is_finite()),
                "gyro non-finite for {axis:?}: {:?}",
                state.gyro
            );
            assert!(
                state.accel.iter().all(|value| value.is_finite()),
                "accel non-finite for {axis:?}: {:?}",
                state.accel
            );
            // Fallback is the uncalibrated raw reading (raw / resolution).
            assert!((state.gyro[0] - 16.0).abs() < 1e-9, "{axis:?}");
            assert!((state.gyro[1] + 8.0).abs() < 1e-9, "{axis:?}");
            assert!((state.accel[0] - 1.0).abs() < 1e-9, "{axis:?}");
            assert!((state.accel[1] + 0.5).abs() < 1e-9, "{axis:?}");
        }

        // Malformed (but finite) calibrations from untrusted JSON stay finite too.
        let json = r#"{
            "gyro": [
                {"bias": 0.0, "numer": 1e308, "denom": 1e-308},
                {"bias": 0.0, "numer": 1.0, "denom": 0.0},
                {"bias": 1e308, "numer": 1e308, "denom": 1.0}
            ],
            "accel": [
                {"bias": 0.0, "numer": 1e308, "denom": 1e-308},
                {"bias": 0.0, "numer": 1.0, "denom": 0.0},
                {"bias": 1e308, "numer": 1e308, "denom": 1.0}
            ]
        }"#;
        let cal: ImuCalibration = serde_json::from_str(json).unwrap();
        let state = parse_usb_input(1, &block, &cal).unwrap();
        assert!(state.gyro.iter().all(|value| value.is_finite()), "{:?}", state.gyro);
        assert!(state.accel.iter().all(|value| value.is_finite()), "{:?}", state.accel);
        assert!((state.gyro[0] - 16.0).abs() < 1e-9);
        assert!((state.accel[0] - 1.0).abs() < 1e-9);

        // A malformed calibration never breaks the subsequent normal calibration path.
        let good = ImuCalibration::identity();
        let state = parse_usb_input(1, &block, &good).unwrap();
        assert!(state.gyro.iter().all(|value| value.is_finite()));
        assert!((state.gyro[0] - 16384.0 / 16.384).abs() < 1e-9);
    }
}
