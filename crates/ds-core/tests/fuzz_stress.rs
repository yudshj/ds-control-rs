//! High-intensity deterministic property-based stress tests for `ds-core`.
//!
//! The suite is driven by a deterministic SplitMix64 PRNG with one stream per worker.
//! By default it runs a quick smoke profile so ordinary `cargo test` stays cheap; set
//! `DS_FUZZ_HEAVY=1` (used by `scripts/xrb-fuzz.sh` on the 112-core XRB host) to run the
//! multi-million-iteration multi-threaded stress profile. `DS_FUZZ_THREADS`,
//! `DS_FUZZ_SCALE` and `DS_FUZZ_SEED` provide further control.
//!
//! Invariants checked here deliberately describe the public contract from the module docs.
//! Known contract violations are collected (up to a small cap per category) instead of
//! aborting the first worker, so one run reports every issue it can find.

#![allow(clippy::all)]

use std::collections::{BTreeMap, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ds_core::config::{
    default_preferences, default_profile, default_profiles, Action, AppProfile, Binding, ConfigError, GestureKind,
    InputId, Language, MediaKey, MouseButton, Preferences, Profile, ProfilesConfig, StickMouseConfig, TouchpadConfig,
};
use ds_core::haptic::{synthesize_cue, HapticCue, HapticMixer, MixerCommand};
use ds_core::light::{compute_light, LightConfig, LightInput};
use ds_core::loudness::VoiceLoudness;
use ds_core::mapper::{InputMapper, MapperEvent};
use ds_core::mic_policy::{
    MicDecision, MicPolicyConfig, MicPolicyEngine, MicPolicyInput, MicPolicyMode, MicReason,
};
use ds_core::output::{PadOutputState, SpeakerRoute};
use ds_core::protocol::{
    build_bt_audio_config, build_bt_mic_control, build_usb_unlock_report, coil_pcm_from_48k, crc32_dualsense,
    is_bt_mic_packet, is_bt_short_report, parse_bt_input, parse_calibration, parse_usb_input, seal_bt_packet,
    wrap_bt_output, AxisCalibration, BluetoothComposer, Buttons, ImuCalibration, InputState, TouchPoint,
    BT_REPORT_LENGTH, USB_OUTPUT_REPORT_LENGTH,
};
use ds_core::triggers::{encode_trigger, TriggerEffectConfig};

// ---------------------------------------------------------------------------------------
// Deterministic PRNG, environment tuning and failure collection
// ---------------------------------------------------------------------------------------

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
const DEFAULT_SEED: u64 = 0xD5C0_7A01_2026_1212;
const MAX_STORED_FAILURES: usize = 16;

#[derive(Clone)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    #[inline]
    fn usize(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    #[inline]
    fn bool(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }

    #[inline]
    fn byte(&mut self) -> u8 {
        self.next_u64() as u8
    }

    #[inline]
    fn unit_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / ((1u32 << 24) as f32)
    }

    #[inline]
    fn unit_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    #[inline]
    fn unit_range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit_f32()
    }
}

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(default)
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|value| {
            let value = value.trim();
            if let Some(hex) = value.strip_prefix("0x").or_else(|| value.strip_prefix("0X")) {
                u64::from_str_radix(hex, 16).ok()
            } else {
                value.parse::<u64>().ok()
            }
        })
        .unwrap_or(default)
}

#[derive(Clone, Copy)]
struct FuzzConfig {
    heavy: bool,
    scale: usize,
    threads: usize,
    seed: u64,
}

impl FuzzConfig {
    fn load() -> Self {
        let heavy_var = std::env::var("DS_FUZZ_HEAVY").unwrap_or_default();
        let heavy = matches!(heavy_var.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
        let scale = env_usize("DS_FUZZ_SCALE", 1).max(1);
        let available = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8);
        let default_threads = if heavy { available.min(64) } else { available.min(8) };
        let threads = env_usize("DS_FUZZ_THREADS", default_threads).max(1);
        let seed = env_u64("DS_FUZZ_SEED", DEFAULT_SEED);
        Self {
            heavy,
            scale,
            threads,
            seed,
        }
    }

    fn n(&self, heavy: usize, mini: usize) -> usize {
        let base = if self.heavy { heavy } else { mini };
        base.saturating_mul(self.scale)
    }
}

fn partition(total: usize, workers: usize, index: usize) -> usize {
    if workers == 0 {
        return 0;
    }
    total / workers + usize::from(index < total % workers)
}

struct Findings {
    category: &'static str,
    violations: AtomicUsize,
    stored: Mutex<Vec<String>>,
    stop: AtomicBool,
}

impl Findings {
    fn new(category: &'static str) -> Self {
        Self {
            category,
            violations: AtomicUsize::new(0),
            stored: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
        }
    }

    #[inline]
    fn fail(&self, message: impl FnOnce() -> String) {
        let slot = self.violations.fetch_add(1, Ordering::Relaxed);
        if slot < MAX_STORED_FAILURES {
            if let Ok(mut stored) = self.stored.lock() {
                stored.push(format!("[{}] {}", self.category, message()));
            }
        }
    }

    #[inline]
    fn panicked(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

fn panic_payload(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

#[derive(Default, Clone)]
struct Stats {
    iterations: u64,
    extra: Vec<(&'static str, u64)>,
}

impl Stats {
    fn bump(&mut self, key: &'static str, amount: u64) {
        if let Some((_, value)) = self.extra.iter_mut().find(|(existing, _)| *existing == key) {
            *value += amount;
        } else {
            self.extra.push((key, amount));
        }
    }
}

struct Outcome {
    name: &'static str,
    iterations: u64,
    extras: BTreeMap<&'static str, u64>,
    elapsed: Duration,
    violations: usize,
    failures: Vec<String>,
    workers: usize,
}

fn run_category<F>(cfg: &FuzzConfig, name: &'static str, salt: u64, worker_fn: F) -> Outcome
where
    F: Fn(usize, u64, &Findings) -> Stats + Sync,
{
    let findings = Findings::new(name);
    let base_seed = cfg.seed ^ salt;
    let start = Instant::now();
    let mut iterations = 0u64;
    let mut extras: BTreeMap<&'static str, u64> = BTreeMap::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(cfg.threads);
        for index in 0..cfg.threads {
            let worker_seed = base_seed.wrapping_add((index as u64).wrapping_mul(GOLDEN));
            let findings_ref = &findings;
            let worker_ref = &worker_fn;
            handles.push(scope.spawn(move || {
                match catch_unwind(AssertUnwindSafe(|| worker_ref(index, worker_seed, findings_ref))) {
                    Ok(stats) => stats,
                    Err(payload) => {
                        findings_ref.stop.store(true, Ordering::Relaxed);
                        findings_ref.fail(|| {
                            format!(
                                "worker {index} (seed {worker_seed:#018x}) panicked: {}",
                                panic_payload(payload)
                            )
                        });
                        Stats::default()
                    }
                }
            }));
        }
        for handle in handles {
            match handle.join() {
                Ok(stats) => {
                    iterations += stats.iterations;
                    for (key, value) in stats.extra {
                        *extras.entry(key).or_insert(0) += value;
                    }
                }
                Err(payload) => {
                    findings.stop.store(true, Ordering::Relaxed);
                    findings.fail(|| format!("worker thread panicked outside catch: {}", panic_payload(payload)));
                }
            }
        }
    });
    let elapsed = start.elapsed();
    let violations = findings.violations.load(Ordering::Relaxed);
    let failures = findings.stored.lock().map(|guard| guard.clone()).unwrap_or_default();
    Outcome {
        name,
        iterations,
        extras,
        elapsed,
        violations,
        failures,
        workers: cfg.threads,
    }
}

// ---------------------------------------------------------------------------------------
// Shared random value helpers
// ---------------------------------------------------------------------------------------

fn fill_random_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    let mut offset = 0usize;
    while offset + 8 <= len {
        bytes[offset..offset + 8].copy_from_slice(&rng.next_u64().to_le_bytes());
        offset += 8;
    }
    if offset < len {
        let tail = rng.next_u64().to_le_bytes();
        let remaining = len - offset;
        bytes[offset..].copy_from_slice(&tail[..remaining]);
    }
    bytes
}

fn random_bytes(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let len = rng.usize(max_len + 1);
    fill_random_bytes(rng, len)
}

fn nasty_f32(rng: &mut Rng) -> f32 {
    match rng.usize(20) {
        0 => f32::NAN,
        1 => f32::INFINITY,
        2 => f32::NEG_INFINITY,
        3 => f32::MAX,
        4 => f32::MIN,
        5 => f32::MIN_POSITIVE,
        6 => -0.0,
        7 => 0.0,
        8 => f32::from_bits(1),
        9 => f32::from_bits(rng.next_u32()),
        10 => -1.0,
        11 => 1.0,
        12 => rng.unit_range_f32(-2.0, 2.0),
        13 => rng.unit_range_f32(-1e6, 1e6),
        14 => rng.unit_range_f32(0.0, 1.0),
        15 => f32::from_bits(0x7F80_0000 | (rng.next_u32() & 0x007F_FFFF)),
        _ => rng.unit_range_f32(-0.25, 0.25),
    }
}

fn nasty_f64(rng: &mut Rng) -> f64 {
    match rng.usize(20) {
        0 => f64::NAN,
        1 => f64::INFINITY,
        2 => f64::NEG_INFINITY,
        3 => f64::MAX,
        4 => f64::MIN,
        5 => f64::MIN_POSITIVE,
        6 => -0.0,
        7 => 0.0,
        8 => f64::from_bits(1),
        9 => f64::from_bits(rng.next_u64()),
        10 => -1.0,
        11 => 1.0,
        12 => rng.unit_f64() * 4.0 - 2.0,
        13 => rng.unit_f64() * 2e6 - 1e6,
        14 => rng.unit_f64(),
        15 => f64::from_bits(0x7FF0_0000_0000_0000 | (rng.next_u64() & 0x000F_FFFF_FFFF_FFFF)),
        _ => rng.unit_f64() * 0.5 - 0.25,
    }
}

fn random_input_state_chaos(rng: &mut Rng) -> InputState {
    let mut touch = [TouchPoint::default(); 2];
    for point in &mut touch {
        *point = TouchPoint {
            active: rng.bool(),
            id: rng.byte(),
            x: if rng.usize(8) == 0 {
                rng.next_u16()
            } else {
                (rng.usize(1920)) as u16
            },
            y: if rng.usize(8) == 0 {
                rng.next_u16()
            } else {
                (rng.usize(1080)) as u16
            },
        };
    }
    InputState {
        left_x: nasty_stick_value(rng),
        left_y: nasty_stick_value(rng),
        right_x: nasty_stick_value(rng),
        right_y: nasty_stick_value(rng),
        l2: nasty_trigger_value(rng),
        r2: nasty_trigger_value(rng),
        buttons: Buttons::from_bits(rng.next_u32()),
        gyro: [nasty_f64(rng), nasty_f64(rng), nasty_f64(rng)],
        accel: [nasty_f64(rng), nasty_f64(rng), nasty_f64(rng)],
        timestamp: rng.next_u32(),
        touch,
        battery: rng.byte(),
        charging: rng.bool(),
    }
}

trait RngExt {
    fn next_u16(&mut self) -> u16;
}

impl RngExt for Rng {
    fn next_u16(&mut self) -> u16 {
        self.next_u64() as u16
    }
}

fn nasty_stick_value(rng: &mut Rng) -> f64 {
    match rng.usize(14) {
        0 => f64::NAN,
        1 => f64::INFINITY,
        2 => f64::NEG_INFINITY,
        3 => f64::MAX,
        4 => f64::MIN,
        5 => -0.0,
        6 => rng.unit_f64() * 3.0 - 1.5,
        7 => rng.unit_f64() * 2.0 - 1.0,
        8 => 1.0,
        9 => -1.0,
        10 => 0.0,
        _ => rng.unit_f64() * 2.0 - 1.0,
    }
}

fn nasty_trigger_value(rng: &mut Rng) -> f64 {
    match rng.usize(18) {
        0 => f64::NAN,
        1 => f64::INFINITY,
        2 => f64::NEG_INFINITY,
        3 => f64::MAX,
        4 => f64::MIN,
        5 => -0.5,
        6 => 1.5,
        7 => 0.0,
        8 => 1.0,
        9 => 0.34,
        10 => 0.35,
        11 => 0.36,
        12 => 0.27,
        13 => 0.28,
        14 => 0.82,
        15 => 0.9,
        _ => rng.unit_f64(),
    }
}

// ---------------------------------------------------------------------------------------
// Category 1a: DualSense byte protocol raw fuzz
// ---------------------------------------------------------------------------------------

fn input_state_numeric_fields_finite(state: &InputState) -> bool {
    state.left_x.is_finite()
        && state.left_y.is_finite()
        && state.right_x.is_finite()
        && state.right_y.is_finite()
        && state.l2.is_finite()
        && state.r2.is_finite()
        && state.gyro.iter().all(|v| v.is_finite())
        && state.accel.iter().all(|v| v.is_finite())
}

fn protocol_bytes_worker(cfg: &FuzzConfig, _worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let total = cfg.n(1_000_000, 20_000);
    let count = partition(total, cfg.threads, _worker);
    let mut rng = Rng::new(seed);
    let mut parsed_usb = 0u64;
    let mut parsed_bt = 0u64;
    let mut bytes_processed = 0u64;
    let mut seals = 0u64;
    let mut crc_checks = 0u64;

    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;

        // Calibration bytes: exercise both valid-length and truncated inputs.
        let cal_len = match rng.usize(10) {
            0 => 0,
            1 => 1,
            2 => 40,
            3 => 41,
            4 => 42,
            5 => 64,
            6 => 256,
            7 => rng.usize(64),
            _ => 41,
        };
        let mut cal_bytes = fill_random_bytes(&mut rng, cal_len);
        if cal_len >= 41 && rng.usize(4) != 0 {
            cal_bytes[0] = 0x05;
        }
        let cal = parse_calibration(&cal_bytes);
        bytes_processed += cal_bytes.len() as u64;
        for (kind, axes) in [("gyro", &cal.gyro), ("accel", &cal.accel)] {
            for (axis, entry) in axes.iter().enumerate() {
                if !entry.bias.is_finite()
                    || !entry.numer.is_finite()
                    || !entry.denom.is_finite()
                    || entry.denom == 0.0
                {
                    findings.fail(|| {
                        format!(
                            "iteration {iteration} seed {seed:#x}: parse_calibration produced unusable {kind}[{axis}] {:?}",
                            entry
                        )
                    });
                }
            }
        }

        // USB input report fuzz. Bias towards the accepted lengths 63 and 64.
        let usb_len = match rng.usize(12) {
            0 => 63,
            1 => 63,
            2 => 64,
            3 => 64,
            4 => 62,
            5 => 65,
            6 => 0,
            7 => 256,
            _ => rng.usize(257),
        };
        let mut usb_bytes = fill_random_bytes(&mut rng, usb_len);
        if (usb_len == 64 || usb_len == 63) && rng.usize(3) != 0 {
            if usb_len == 64 {
                usb_bytes[0] = 0x01;
            } else {
                usb_bytes[0] = 0x01;
            }
        }
        let usb_id = match rng.usize(8) {
            0 => 0,
            1 => 2,
            2 => 0x31,
            3 => rng.next_u32(),
            _ => 1,
        };
        let cal_for_input = if rng.usize(5) == 0 {
            ImuCalibration::identity()
        } else {
            cal.clone()
        };
        if let Some(state) = parse_usb_input(usb_id, &usb_bytes, &cal_for_input) {
            parsed_usb += 1;
            if !input_state_numeric_fields_finite(&state) {
                findings.fail(|| {
                    format!(
                        "iteration {iteration} seed {seed:#x}: parse_usb_input returned non-finite state \
                         (l=({},{}), r=({},{}), l2={}, r2={}, gyro={:?}, accel={:?}) from cal={:?}",
                        state.left_x, state.left_y, state.right_x, state.right_y, state.l2, state.r2,
                        state.gyro, state.accel, cal_for_input
                    )
                });
            }
        }
        bytes_processed += usb_bytes.len() as u64;

        // Bluetooth input: random packets plus valid-CRC control packets so parsing goes deep.
        let bt_bytes: Vec<u8> = if rng.usize(4) == 0 {
            let mut packet = vec![0u8; BT_REPORT_LENGTH];
            packet[0] = 0x31;
            packet[1] = match rng.usize(4) {
                0 => 0x01,
                1 => 0x01,
                2 => 0x03,
                _ => rng.byte(),
            };
            for byte in &mut packet[2..74] {
                *byte = rng.byte();
            }
            let crc = crc32_dualsense(0xa1, &packet[..74]);
            packet[74..78].copy_from_slice(&crc.to_le_bytes());
            if rng.usize(4) == 0 {
                let index = rng.usize(74);
                packet[index] ^= 1 << rng.usize(8);
            }
            packet
        } else {
            let len = match rng.usize(10) {
                0 => 78,
                1 => 78,
                2 => 77,
                3 => 79,
                4 => 74,
                5 => 73,
                6 => 0,
                7 => 142,
                _ => rng.usize(257),
            };
            let mut bytes = fill_random_bytes(&mut rng, len);
            if len >= 1 && rng.usize(2) == 0 {
                bytes[0] = 0x31;
            }
            bytes
        };
        let bt_id = match rng.usize(8) {
            0 => 1,
            1 => 2,
            2 => rng.next_u32(),
            _ => 0x31,
        };
        let bt_cal = if rng.usize(5) == 0 {
            ImuCalibration::identity()
        } else {
            cal.clone()
        };
        if let Some(state) = parse_bt_input(bt_id, &bt_bytes, &bt_cal) {
            parsed_bt += 1;
            if !input_state_numeric_fields_finite(&state) {
                findings.fail(|| {
                    format!(
                        "iteration {iteration} seed {seed:#x}: parse_bt_input returned non-finite state \
                         gyro={:?} accel={:?} from cal={:?}",
                        state.gyro, state.accel, bt_cal
                    )
                });
            }
        }
        bytes_processed += bt_bytes.len() as u64;

        // is_bt_mic_packet must agree with its documented byte-level predicate.
        let expected_mic = bt_bytes.len() >= 74 && bt_bytes[0] == 0x31 && (bt_bytes[1] & 0x02) != 0;
        let actual_mic = is_bt_mic_packet(&bt_bytes);
        if actual_mic != expected_mic {
            findings.fail(|| {
                format!(
                    "iteration {iteration} seed {seed:#x}: is_bt_mic_packet disagreed (len={}, prefix={:02x?})",
                    bt_bytes.len(),
                    &bt_bytes[..bt_bytes.len().min(2)]
                )
            });
        }
        let expected_short = bt_id == 1;
        if is_bt_short_report(bt_id) != expected_short {
            findings.fail(|| format!("iteration {iteration}: is_bt_short_report({bt_id}) mismatch"));
        }

        // seal_bt_packet: never panics, is a reversible CRC for every length >= 4, no-op < 4.
        let seal_len = match rng.usize(8) {
            0 => 0,
            1 => 1,
            2 => 3,
            3 => 4,
            4 => 78,
            5 => 142,
            6 => 256,
            _ => rng.usize(257),
        };
        let mut packet = fill_random_bytes(&mut rng, seal_len);
        let original_prefix = if seal_len >= 4 {
            packet[..seal_len - 4].to_vec()
        } else {
            Vec::new()
        };
        let original = packet.clone();
        seal_bt_packet(&mut packet);
        seals += 1;
        if seal_len < 4 {
            if packet != original {
                findings.fail(|| format!("iteration {iteration}: seal_bt_packet modified short buffer len {seal_len}"));
            }
        } else {
            let prefix = &packet[..seal_len - 4];
            if prefix != original_prefix.as_slice() {
                findings.fail(|| format!("iteration {iteration}: seal_bt_packet modified prefix len {seal_len}"));
            }
            let expected = crc32_dualsense(0xa2, prefix);
            let stored = u32::from_le_bytes(packet[seal_len - 4..].try_into().unwrap());
            crc_checks += 1;
            if stored != expected {
                findings.fail(|| {
                    format!(
                        "iteration {iteration} seed {seed:#x}: sealed CRC mismatch len {seal_len}: stored {stored:#010x} expected {expected:#010x}"
                    )
                });
            }
            let once = packet.clone();
            seal_bt_packet(&mut packet);
            if packet != once {
                findings.fail(|| format!("iteration {iteration}: seal_bt_packet not idempotent len {seal_len}"));
            }
        }
        bytes_processed += packet.len() as u64;
    }

    stats.bump("bytes_processed", bytes_processed);
    stats.bump("parsed_usb", parsed_usb);
    stats.bump("parsed_bt", parsed_bt);
    stats.bump("seals_checked", seals);
    stats.bump("crc_recomputed", crc_checks);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 1b: adversarial public ImuCalibration values
// ---------------------------------------------------------------------------------------

fn protocol_calibration_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let total = cfg.n(20_000, 256);
    let count = partition(total, cfg.threads, worker);
    let mut rng = Rng::new(seed);
    let mut state_bytes = [0u8; 64];
    for byte in &mut state_bytes {
        *byte = rng.byte();
    }
    state_bytes[0] = 0x01;

    if worker == 0 {
        // Minimal deterministic reproducer: one public calibration axis with denom = NaN.
        let mut nan_cal = ImuCalibration::identity();
        nan_cal.gyro[0].denom = f64::NAN;
        let mut clean_report = [0u8; 64];
        clean_report[0] = 0x01;
        clean_report[16..18].copy_from_slice(&123i16.to_le_bytes());
        if let Some(state) = parse_usb_input(1, &clean_report, &nan_cal) {
            if !input_state_numeric_fields_finite(&state) {
                findings.fail(|| {
                    format!(
                        "targeted adversarial ImuCalibration {{gyro[0].denom: NaN}} produced non-finite InputState: gyro={:?} accel={:?}",
                        state.gyro, state.accel
                    )
                });
            }
        }
        let mut inf_cal = ImuCalibration::identity();
        inf_cal.accel[1].numer = f64::INFINITY;
        clean_report[22..24].copy_from_slice(&(-123i16).to_le_bytes());
        if let Some(state) = parse_usb_input(1, &clean_report, &inf_cal) {
            if !input_state_numeric_fields_finite(&state) {
                findings.fail(|| {
                    format!(
                        "targeted adversarial ImuCalibration {{accel[1].numer: +Inf}} produced non-finite InputState: gyro={:?} accel={:?}",
                        state.gyro, state.accel
                    )
                });
            }
        }
    }

    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        let mut axes = [AxisCalibration::default(); 6];
        for (index, axis) in axes.iter_mut().enumerate() {
            if index < 3 {
                *axis = AxisCalibration {
                    bias: nasty_f64(&mut rng),
                    numer: nasty_f64(&mut rng),
                    denom: nasty_f64(&mut rng),
                };
            } else {
                *axis = AxisCalibration {
                    bias: nasty_f64(&mut rng),
                    numer: nasty_f64(&mut rng),
                    denom: nasty_f64(&mut rng),
                };
            }
        }
        // Frequently force the classic failure shapes directly.
        match rng.usize(8) {
            0 => axes[0].denom = f64::NAN,
            1 => axes[0].denom = 0.0,
            2 => axes[0].numer = f64::INFINITY,
            3 => {
                axes[0].numer = f64::MAX;
                axes[0].denom = f64::MIN_POSITIVE;
            }
            4 => axes[3].bias = f64::NEG_INFINITY,
            5 => axes[4].denom = f64::from_bits(1),
            _ => {}
        }
        let cal = ImuCalibration {
            gyro: [axes[0], axes[1], axes[2]],
            accel: [axes[3], axes[4], axes[5]],
        };
        // Random raw report bytes, including extreme i16 values.
        for byte in &mut state_bytes[1..] {
            *byte = rng.byte();
        }
        if let Some(state) = parse_usb_input(1, &state_bytes, &cal) {
            if !input_state_numeric_fields_finite(&state) {
                findings.fail(|| {
                    format!(
                        "worker {worker} iteration {iteration} seed {seed:#x}: random adversarial ImuCalibration caused \
                         non-finite InputState from parse_usb_input: gyro={:?} accel={:?}",
                        state.gyro, state.accel
                    )
                });
            }
        }
        // Also exercise parse_usb_input's 63-byte form with an all-zero calibration and raw extremes.
        let mut raw = [0u8; 64];
        raw[0] = 0x01;
        for (i, chunk) in raw[16..28].chunks_mut(2).enumerate() {
            let value: i16 = match i % 4 {
                0 => i16::MIN,
                1 => i16::MAX,
                2 => 0,
                _ => rng.next_u16() as i16,
            };
            chunk.copy_from_slice(&value.to_le_bytes());
        }
        let zero_cal = ImuCalibration {
            gyro: [AxisCalibration {
                bias: 0.0,
                numer: 1.0,
                denom: 0.0,
            }; 3],
            accel: [AxisCalibration {
                bias: 0.0,
                numer: 1.0,
                denom: 0.0,
            }; 3],
        };
        if let Some(state) = parse_usb_input(1, &raw[1..], &zero_cal) {
            if !input_state_numeric_fields_finite(&state) {
                findings.fail(|| format!("zero-denominator calibration produced non-finite state: {state:?}"));
            }
        }
    }
    stats
}

// ---------------------------------------------------------------------------------------
// Category 2: PCM conversion + BluetoothComposer + CRC/wrap framing
// ---------------------------------------------------------------------------------------

fn random_pcm(rng: &mut Rng, len: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(len);
    let mode = rng.usize(5);
    match mode {
        0 => {
            for _ in 0..len {
                out.push(rng.unit_range_f32(-1.0, 1.0));
            }
        }
        1 => {
            for _ in 0..len {
                out.push(if rng.bool() { 1.0 } else { -1.0 });
            }
        }
        2 => {
            for index in 0..len {
                out.push(if index % 2 == 0 { 0.25 } else { -0.25 });
            }
        }
        3 => {
            for _ in 0..len {
                out.push(nasty_f32(rng));
            }
        }
        _ => {
            for _ in 0..len {
                out.push(match rng.usize(10) {
                    0 => f32::NAN,
                    1 => f32::INFINITY,
                    2 => f32::NEG_INFINITY,
                    3 => f32::MAX,
                    4 => f32::MIN,
                    5 => 0.0,
                    6 => -0.0,
                    7 => f32::MIN_POSITIVE,
                    _ => rng.unit_range_f32(-1.0, 1.0),
                });
            }
        }
    }
    out
}

fn check_bt_packet(
    findings: &Findings,
    packet: &[u8; BT_REPORT_LENGTH],
    sealed: bool,
    seq: u8,
    microphone: bool,
    context: &str,
) {
    if packet[0] != 0x31 {
        findings.fail(|| format!("{context}: BT packet[0]={:#04x}, expected 0x31", packet[0]));
    }
    if packet[2] != 0x91 {
        findings.fail(|| format!("{context}: composer BT packet[2]={:#04x}, expected 0x91", packet[2]));
    }
    let expected_header_mask = if sealed { seq << 4 } else { 0 };
    if packet[1] != expected_header_mask {
        findings.fail(|| {
            format!(
                "{context}: BT packet[1]={:#04x}, expected {:#04x} (sealed={sealed}, seq={seq})",
                packet[1], expected_header_mask
            )
        });
    }
    let depth = packet[6];
    if !(8..=48).contains(&depth) || depth % 8 != 0 {
        findings.fail(|| format!("{context}: coil depth {depth} outside 8..=48 / multiple of 8"));
    }
    let expected_flags = 0x66 | u8::from(microphone);
    if packet[4] != expected_flags {
        findings.fail(|| format!("{context}: flags {:#04x}, expected {expected_flags:#04x}", packet[4]));
    }
    if packet[3] != 4 || packet[5] != BluetoothComposer::SPEAKER_DEPTH {
        findings.fail(|| format!("{context}: header bytes [3]={}, [5]={}", packet[3], packet[5]));
    }
    if sealed {
        let expected_crc = crc32_dualsense(0xa2, &packet[..74]);
        let stored = u32::from_le_bytes(packet[74..78].try_into().unwrap());
        if stored != expected_crc {
            findings.fail(|| {
                format!("{context}: sealed CRC mismatch stored={stored:#010x} expected={expected_crc:#010x}")
            });
        }
        // Verify reversal: recomputing over the prefix must reproduce the trailer.
        let mut copy = *packet;
        seal_bt_packet(&mut copy);
        if copy != *packet {
            findings.fail(|| format!("{context}: seal_bt_packet on sealed packet changed bytes"));
        }
    } else if packet[74..78] != [0, 0, 0, 0] {
        findings.fail(|| format!("{context}: unsealed BT packet has non-zero CRC trailer {:?}", &packet[74..78]));
    }
    match packet[8] {
        0x92 => {
            // Coil block: 0x92, 64, 64 interleaved samples => 74 bytes exactly.
            if packet[9] != 64 {
                findings.fail(|| format!("{context}: coil block length byte {}", packet[9]));
            }
        }
        0xD3 => {
            if packet[9] != 31 || packet[6] != 48 {
                findings.fail(|| {
                    format!("{context}: speaker block length={} depth={}", packet[9], packet[6])
                });
            }
            if packet[72..74] != [0, 0] {
                findings.fail(|| format!("{context}: speaker block padding non-zero {:?}", &packet[72..74]));
            }
        }
        other => {
            findings.fail(|| format!("{context}: unknown BT audio block tag {other:#04x}"));
        }
    }
}

fn protocol_composer_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let total = cfg.n(300_000, 3_000);
    let count = partition(total, cfg.threads, worker);
    let mut rng = Rng::new(seed);
    let mut composer = BluetoothComposer::new();
    let mut samples = 0u64;
    let mut packets = 0u64;
    let mut wraps = 0u64;
    let mut crc_checks = 0u64;
    let mut play_coils = 0u64;

    // One deliberately large PCM pair per worker exercises the "very large" path without
    // making every iteration allocate megabytes.
    {
        let n = 1_048_576usize;
        let mut left = Vec::with_capacity(n);
        let mut right = Vec::with_capacity(n);
        let pattern = [0.0f32, 0.25, -0.25, 1.0, -1.0, f32::NAN, f32::MAX, f32::MIN];
        for i in 0..n {
            left.push(pattern[i % pattern.len()]);
            right.push(pattern[(i * 7 + 3) % pattern.len()]);
        }
        let pcm = coil_pcm_from_48k(&left, &right);
        let expected = 2 * n.div_ceil(16);
        if pcm.len() != expected {
            findings.fail(|| format!("large PCM: length {} expected {expected}", pcm.len()));
        }
        samples += (n * 2) as u64;
        composer.play_coil(&pcm);
        play_coils += 1;
        if let Some(packet) = composer.next(None) {
            packets += 1;
            check_bt_packet(findings, &packet, false, 0, composer.microphone, "large PCM first coil packet");
            if packet[6] != 48 {
                findings.fail(|| format!("large PCM coil depth {} expected 48", packet[6]));
            }
        }
        composer.stop_coil();
    }

    // Fixed exhaustive boundary sweep for coil_depth.
    for reports in (0usize..=32).chain([100, 1_000, usize::MAX]) {
        let depth = BluetoothComposer::coil_depth(reports);
        if !(8..=48).contains(&depth) || depth % 8 != 0 {
            findings.fail(|| format!("coil_depth({reports}) = {depth} violates 8..=48/multiple-of-8"));
        }
    }

    let sizes = [0usize, 1, 2, 3, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 479, 480, 481, 1023, 1024, 4096];
    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;

        let left_len = if rng.usize(1000) == 0 {
            65_536
        } else {
            sizes[rng.usize(sizes.len())]
        };
        let right_len = if rng.usize(10) == 0 {
            sizes[rng.usize(sizes.len())]
        } else {
            left_len
        };
        let left = random_pcm(&mut rng, left_len);
        let right = random_pcm(&mut rng, right_len);
        samples += (left_len + right_len) as u64;
        let pcm = coil_pcm_from_48k(&left, &right);
        if left_len != right_len || left_len == 0 {
            if !pcm.is_empty() {
                findings.fail(|| {
                    format!(
                        "iteration {iteration}: coil_pcm_from_48k({left_len},{right_len}) returned {} bytes, expected empty",
                        pcm.len()
                    )
                });
            }
        } else {
            let expected = 2 * left_len.div_ceil(16);
            if pcm.len() != expected {
                findings.fail(|| {
                    format!(
                        "iteration {iteration} seed {seed:#x}: coil_pcm_from_48k len {} expected {expected} for {left_len} frames",
                        pcm.len()
                    )
                });
            }
        }
        if rng.usize(8) == 0 {
            let via = BluetoothComposer::coil_pcm_from_48k(&left, &right);
            if via != pcm {
                findings.fail(|| format!("iteration {iteration}: BluetoothComposer::coil_pcm_from_48k diverged"));
            }
        }

        // Random composer operations.
        let ops = 1 + rng.usize(6);
        for _ in 0..ops {
            match rng.usize(10) {
                0 | 1 => {
                    // play_coil with either converted PCM or arbitrary random bytes.
                    let bytes = if rng.bool() {
                        if pcm.is_empty() {
                            if rng.bool() {
                                Vec::new()
                            } else {
                                random_bytes(&mut rng, 300)
                            }
                        } else {
                            let start = rng.usize(pcm.len());
                            let end = start + rng.usize(pcm.len() - start + 1);
                            pcm[start..end].to_vec()
                        }
                    } else {
                        let len = sizes[rng.usize(sizes.len())].min(4096);
                        random_bytes(&mut rng, len)
                    };
                    composer.play_coil(&bytes);
                    play_coils += 1;
                    let expected_depth = BluetoothComposer::coil_depth(bytes.len().div_ceil(64));
                    if rng.usize(2) == 0 {
                        if let Some(packet) = composer.next(None) {
                            packets += 1;
                            check_bt_packet(
                                findings,
                                &packet,
                                false,
                                0,
                                composer.microphone,
                                &format!("iteration {iteration} coil after play len {}", bytes.len()),
                            );
                            if bytes.is_empty() {
                                // Empty play has no coil samples; next() only produces a speaker report.
                                if packet[8] != 0xD3 {
                                    findings.fail(|| format!("empty play_coil produced non-speaker packet tag {:#04x}", packet[8]));
                                }
                            } else if packet[8] == 0x92 && packet[6] != expected_depth {
                                findings.fail(|| {
                                    format!(
                                        "iteration {iteration}: coil depth {} expected {expected_depth} for {} bytes",
                                        packet[6], bytes.len()
                                    )
                                });
                            }
                        }
                    }
                }
                2 => {
                    composer.microphone = rng.bool();
                }
                3 => {
                    composer.reset();
                }
                4 => {
                    composer.stop_coil();
                }
                5 => {
                    composer.take_counter();
                }
                6 => {
                    // next() with arbitrary speaker frame lengths.
                    let frames: Option<Vec<u8>> = match rng.usize(6) {
                        0 => None,
                        1 => Some(vec![rng.byte(); 62]),
                        2 => Some(vec![rng.byte(); rng.usize(80)]),
                        3 => Some(Vec::new()),
                        _ => Some(vec![rng.byte(); 62]),
                    };
                    if let Some(packet) = composer.next(frames.as_deref()) {
                        packets += 1;
                        check_bt_packet(
                            findings,
                            &packet,
                            false,
                            0,
                            composer.microphone,
                            &format!("iteration {iteration} next()"),
                        );
                    }
                }
                7 => {
                    let seq = rng.byte();
                    let frames: Option<Vec<u8>> = if rng.usize(2) == 0 {
                        None
                    } else {
                        Some(vec![rng.byte(); 62])
                    };
                    if let Some(packet) = composer.next_sealed(frames.as_deref(), seq) {
                        packets += 1;
                        crc_checks += 1;
                        check_bt_packet(
                            findings,
                            &packet,
                            true,
                            seq,
                            composer.microphone,
                            &format!("iteration {iteration} next_sealed()"),
                        );
                    }
                }
                8 => {
                    // wrap_bt_output framing and CRC reversibility.
                    let mut usb = [0u8; USB_OUTPUT_REPORT_LENGTH];
                    for byte in &mut usb {
                        *byte = rng.byte();
                    }
                    let seq = rng.byte();
                    let packet = wrap_bt_output(&usb, seq);
                    wraps += 1;
                    crc_checks += 1;
                    if packet[0] != 0x31 || packet[1] != seq << 4 || packet[2] != 0x10 {
                        findings.fail(|| {
                            format!(
                                "iteration {iteration}: wrap_bt_output header {:02x?}",
                                &packet[..3]
                            )
                        });
                    }
                    if packet[3..65] != usb[1..63] {
                        findings.fail(|| format!("iteration {iteration}: wrap_bt_output payload mismatch"));
                    }
                    if packet[65..74] != [0u8; 9] {
                        findings.fail(|| format!("iteration {iteration}: wrap_bt_output padding non-zero"));
                    }
                    let expected_crc = crc32_dualsense(0xa2, &packet[..74]);
                    let stored = u32::from_le_bytes(packet[74..78].try_into().unwrap());
                    if stored != expected_crc {
                        findings.fail(|| {
                            format!("iteration {iteration}: wrap_bt_output CRC {stored:#010x} != {expected_crc:#010x}")
                        });
                    }
                    let mut copy = packet;
                    seal_bt_packet(&mut copy);
                    if copy != packet {
                        findings.fail(|| format!("iteration {iteration}: sealed wrap_bt_output changed by re-seal"));
                    }
                }
                _ => {
                    // Audio config / mic control packets must also seal reversibly.
                    let mut config = build_bt_audio_config();
                    config[1] = rng.byte() << 4;
                    seal_bt_packet(&mut config);
                    crc_checks += 1;
                    let expected = crc32_dualsense(0xa2, &config[..74]);
                    if u32::from_le_bytes(config[74..78].try_into().unwrap()) != expected {
                        findings.fail(|| format!("iteration {iteration}: audio config CRC mismatch"));
                    }
                    let mut mic = build_bt_mic_control(rng.bool(), rng.byte());
                    seal_bt_packet(&mut mic);
                    crc_checks += 1;
                    let expected = crc32_dualsense(0xa2, &mic[..138]);
                    if u32::from_le_bytes(mic[138..142].try_into().unwrap()) != expected {
                        findings.fail(|| format!("iteration {iteration}: mic control CRC mismatch"));
                    }
                }
            }
        }
    }

    // Public framing helpers should remain consistent too.
    let unlock = build_usb_unlock_report();
    if unlock.len() != 63 || unlock[0] != 0x02 || unlock[1] != 0x01 || unlock[2..].iter().any(|&b| b != 0) {
        findings.fail(|| format!("build_usb_unlock_report unexpected bytes {unlock:?}"));
    }

    stats.bump("pcm_samples_generated", samples);
    stats.bump("packets_checked", packets);
    stats.bump("wraps_checked", wraps);
    stats.bump("crc_checks", crc_checks);
    stats.bump("play_coil_calls", play_coils);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 3: adaptive triggers + PadOutputState hardware-safety invariants
// ---------------------------------------------------------------------------------------

const OFF_BYTES_EXPECTED: [u8; 11] = [0x05, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn expected_pack_zones(strengths: &[u8; 10]) -> (u16, u32) {
    let mut active = 0u16;
    let mut packed = 0u32;
    for (index, raw) in strengths.iter().enumerate() {
        let strength = (*raw).min(8);
        if strength > 0 {
            active |= 1u16 << index;
            packed |= u32::from(strength - 1) << (3 * index);
        }
    }
    (active, packed)
}

fn expected_zone_bytes(mode: u8, active: u16, packed: u32) -> [u8; 11] {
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

/// Independent re-derivation of the documented encoding contract.
fn expected_trigger_encoding(effect: &TriggerEffectConfig) -> [u8; 11] {
    match effect {
        TriggerEffectConfig::Off => OFF_BYTES_EXPECTED,
        TriggerEffectConfig::Linear { start, strength } => {
            let start = usize::from((*start).min(9));
            let strength = (*strength).clamp(1, 8);
            let mut zones = [0u8; 10];
            for slot in zones.iter_mut().skip(start) {
                *slot = strength;
            }
            let (active, packed) = expected_pack_zones(&zones);
            expected_zone_bytes(0x21, active, packed)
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
            let (active, packed) = expected_pack_zones(strengths);
            if active == 0 {
                OFF_BYTES_EXPECTED
            } else {
                expected_zone_bytes(0x21, active, packed)
            }
        }
        TriggerEffectConfig::Vibration {
            position,
            amplitude,
            frequency,
        } => {
            let position = (*position).min(9);
            let amplitude = (*amplitude).min(8);
            if amplitude == 0 || *frequency == 0 {
                return OFF_BYTES_EXPECTED;
            }
            let mut zones = [0u8; 10];
            for (zone, slot) in zones.iter_mut().enumerate() {
                if zone >= usize::from(position) {
                    *slot = amplitude;
                }
            }
            let (active, packed) = expected_pack_zones(&zones);
            let mut bytes = expected_zone_bytes(0x26, active, packed);
            bytes[9] = *frequency;
            bytes
        }
    }
}

fn check_trigger_effect<C: Fn() -> String>(
    findings: &Findings,
    effect: &TriggerEffectConfig,
    context: C,
) {
    let encoded = encode_trigger(effect);
    let mode = effect.mode_byte();
    if encoded[0] != mode {
        findings.fail(|| {
            format!(
                "{}: mode byte {:#04x} != mode_byte() {mode:#04x} for {effect:?}",
                context(),
                encoded[0]
            )
        });
    }
    if encoded[0] == 0x01 {
        findings.fail(|| format!("{}: trigger encoded forbidden simple-feedback 0x01: {effect:?}", context()));
    }
    if matches!(effect, TriggerEffectConfig::Linear { .. }) && encoded[0] != 0x21 {
        findings.fail(|| {
            format!(
                "{}: Linear must use 0x21, got {:#04x}: {effect:?}",
                context(),
                encoded[0]
            )
        });
    }
    let expected = expected_trigger_encoding(effect);
    if encoded != expected {
        findings.fail(|| {
            format!(
                "{}: encoding mismatch for {effect:?}: got {encoded:02x?}, expected {expected:02x?}",
                context()
            )
        });
    }
    if effect.encode() != encoded {
        findings.fail(|| format!("{}: encode() wrapper diverged from encode_trigger()", context()));
    }
    if encoded.len() != 11 {
        findings.fail(|| format!("{}: encoded length {}", context(), encoded.len()));
    }
}

fn random_boundary_u8(rng: &mut Rng) -> u8 {
    match rng.usize(12) {
        0 => u8::MIN,
        1 => 1,
        2 => 2,
        3 => 7,
        4 => 8,
        5 => 9,
        6 => 10,
        7 => 127,
        8 => 128,
        9 => 254,
        10 => u8::MAX,
        _ => rng.byte(),
    }
}

fn random_trigger_effect(rng: &mut Rng) -> TriggerEffectConfig {
    match rng.usize(12) {
        0 | 1 => TriggerEffectConfig::Off,
        2 | 3 | 4 => TriggerEffectConfig::Linear {
            start: random_boundary_u8(rng),
            strength: random_boundary_u8(rng),
        },
        5 | 6 => TriggerEffectConfig::Weapon {
            start: random_boundary_u8(rng),
            end: random_boundary_u8(rng),
            strength: random_boundary_u8(rng),
        },
        7 | 8 | 9 => {
            let mut strengths = [0u8; 10];
            for slot in &mut strengths {
                *slot = random_boundary_u8(rng);
            }
            TriggerEffectConfig::MultiZone { strengths }
        }
        _ => TriggerEffectConfig::Vibration {
            position: random_boundary_u8(rng),
            amplitude: random_boundary_u8(rng),
            frequency: random_boundary_u8(rng),
        },
    }
}

fn random_pad_output_state(rng: &mut Rng) -> PadOutputState {
    let mut left = [0u8; 11];
    let mut right = [0u8; 11];
    for slot in left.iter_mut().chain(right.iter_mut()) {
        *slot = rng.byte();
    }
    PadOutputState {
        lightbar: [rng.byte(), rng.byte(), rng.byte()],
        player_leds: rng.byte(),
        mic_led: rng.byte(),
        left_trigger: left,
        right_trigger: right,
        speaker_route: match rng.usize(3) {
            0 => Some(SpeakerRoute::Speaker),
            1 => Some(SpeakerRoute::Headphones),
            _ => None,
        },
        lightbar_setup_sent: rng.bool(),
    }
}

fn random_route(rng: &mut Rng) -> Option<SpeakerRoute> {
    match rng.usize(4) {
        0 => Some(SpeakerRoute::Speaker),
        1 => Some(SpeakerRoute::Headphones),
        _ => None,
    }
}

fn check_usb_report<C: Fn() -> String>(
    findings: &Findings,
    before: &PadOutputState,
    report: &[u8; USB_OUTPUT_REPORT_LENGTH],
    context: C,
) {
    if report.len() != 63 || report[0] != 0x02 {
        findings.fail(|| format!("{}: bad report header {:?}", context(), &report[..2.min(report.len())]));
    }
    // STRONG HARDWARE SAFETY INVARIANTS: never disable the voice coils via either flag byte.
    if report[1] & 0x03 != 0 {
        findings.fail(|| format!("{}: report[1]={:#04x} sets coil-disabling bits 0x03", context(), report[1]));
    }
    if report[39] & 0x04 != 0 {
        findings.fail(|| format!("{}: report[39]={:#04x} sets new-firmware rumble bit 0x04", context(), report[39]));
    }
    if report[3] != 0 || report[4] != 0 {
        findings.fail(|| format!("{}: motors not zero: bytes 3/4 = {}/{}", context(), report[3], report[4]));
    }
    let player_mask = before.player_leds & 0x1f;
    let player_on = player_mask != 0;
    let should_setup = !player_on || !before.lightbar_setup_sent;
    let route_bits = match before.speaker_route {
        Some(SpeakerRoute::Speaker) => 0x80 | 0x20,
        Some(SpeakerRoute::Headphones) => 0x80,
        None => 0,
    };
    let expected_valid0 = 0x0C | route_bits;
    if report[1] != expected_valid0 {
        findings.fail(|| {
            format!(
                "{}: valid_flag0 {:#04x} expected {expected_valid0:#04x} (route {:?})",
                context(),
                report[1],
                before.speaker_route
            )
        });
    }
    let expected_valid1 = 0x04 | 0x10 | 0x01 | if before.speaker_route == Some(SpeakerRoute::Speaker) { 0x80 } else { 0 };
    if report[2] != expected_valid1 {
        findings.fail(|| {
            format!(
                "{}: valid_flag1 {:#04x} expected {expected_valid1:#04x}",
                context(),
                report[2]
            )
        });
    }
    let expected_valid2 = if should_setup { 0x02 } else { 0 };
    if report[39] != expected_valid2 {
        findings.fail(|| {
            format!(
                "{}: valid_flag2 {:#04x} expected {expected_valid2:#04x} (player_on={player_on}, setup_sent={})",
                context(),
                report[39],
                before.lightbar_setup_sent
            )
        });
    }
    if report[39] & 0x04 != 0 {
        findings.fail(|| format!("{}: valid_flag2 rumble bit set ({:#04x})", context(), report[39]));
    }
    let expected_setup_byte = if should_setup { 0x02 } else { 0 };
    if report[42] != expected_setup_byte {
        findings.fail(|| format!("{}: report[42]={:#04x} expected {expected_setup_byte:#04x}", context(), report[42]));
    }
    if report[43] != 0 {
        findings.fail(|| format!("{}: brightness byte 43 = {:#04x}", context(), report[43]));
    }
    if report[44] != player_mask {
        findings.fail(|| format!("{}: player LED mask {:#04x} expected {player_mask:#04x}", context(), report[44]));
    }
    if report[9] != before.mic_led.min(2) {
        findings.fail(|| format!("{}: mic LED mode {} expected {}", context(), report[9], before.mic_led.min(2)));
    }
    if report[45..48] != before.lightbar {
        findings.fail(|| format!("{}: lightbar bytes mismatch", context()));
    }
    if report[11..22] != before.right_trigger {
        findings.fail(|| format!("{}: right trigger bytes mismatch", context()));
    }
    if report[22..33] != before.left_trigger {
        findings.fail(|| format!("{}: left trigger bytes mismatch", context()));
    }
    match before.speaker_route {
        None => {
            if report[1] & 0x80 != 0 || report[8] != 0 || report[6] != 0 || report[38] != 0 || report[2] & 0x80 != 0 {
                findings.fail(|| {
                    format!(
                        "{}: speaker_route None wrote audio fields: valid0={:#04x} valid1={:#04x} byte6={} byte8={} byte38={}",
                        context(),
                        report[1],
                        report[2],
                        report[6],
                        report[8],
                        report[38]
                    )
                });
            }
        }
        Some(SpeakerRoute::Headphones) => {
            if report[1] & 0x80 == 0 || report[1] & 0x20 != 0 || report[8] != 0 || report[6] != 0 || report[38] != 0 || report[2] & 0x80 != 0 {
                findings.fail(|| {
                    format!(
                        "{}: Headphones route fields wrong: valid0={:#04x} valid1={:#04x} byte6={} byte8={} byte38={}",
                        context(),
                        report[1],
                        report[2],
                        report[6],
                        report[8],
                        report[38]
                    )
                });
            }
        }
        Some(SpeakerRoute::Speaker) => {
            if report[1] & 0xA0 != 0xA0 || report[2] & 0x80 == 0 || report[6] != 0x64 || report[8] != 0x30 || report[38] != 0x02 {
                findings.fail(|| {
                    format!(
                        "{}: Speaker route fields wrong: valid0={:#04x} valid1={:#04x} byte6={} byte8={} byte38={}",
                        context(),
                        report[1],
                        report[2],
                        report[6],
                        report[8],
                        report[38]
                    )
                });
            }
        }
    }
    if matches!(before.speaker_route, None) && (report[1] & 0x80 != 0 || report[8] != 0) {
        findings.fail(|| format!("{}: speaker_route None violated strong invariant", context()));
    }
}

fn check_bt_output_report<C: Fn() -> String>(
    findings: &Findings,
    before: &PadOutputState,
    packet: &[u8; BT_REPORT_LENGTH],
    seq: u8,
    context: C,
) {
    if packet[0] != 0x31 || packet[1] != seq << 4 || packet[2] != 0x10 {
        findings.fail(|| {
            format!(
                "{}: BT output header {:02x?} expected 31/{:02x}/10",
                context(),
                &packet[..3],
                seq << 4
            )
        });
    }
    // Wrapped copy still must satisfy hardware safety invariants at shifted offsets.
    if packet[3] & 0x03 != 0 {
        findings.fail(|| format!("{}: wrapped valid_flag0 {:#04x} sets coil bits", context(), packet[3]));
    }
    if packet[41] & 0x04 != 0 {
        findings.fail(|| format!("{}: wrapped valid_flag2 {:#04x} sets rumble bit", context(), packet[41]));
    }
    if before.speaker_route.is_none() && (packet[3] & 0x80 != 0 || packet[10] != 0) {
        findings.fail(|| {
            format!(
                "{}: wrapped None route wrote audio: packet[3]={:#04x} packet[10]={}",
                context(),
                packet[3],
                packet[10]
            )
        });
    }
    let mut clone = before.clone();
    let expected_usb = clone.build_usb_report();
    check_usb_report(findings, before, &expected_usb, &context);
    if packet[3..65] != expected_usb[1..63] {
        findings.fail(|| format!("{}: wrapped payload does not match USB report bytes 1..63", context()));
    }
    if packet[65..74] != [0u8; 9] {
        findings.fail(|| format!("{}: wrapped padding 65..74 not zero", context()));
    }
    let expected_crc = crc32_dualsense(0xa2, &packet[..74]);
    let stored = u32::from_le_bytes(packet[74..78].try_into().unwrap());
    if stored != expected_crc {
        findings.fail(|| {
            format!(
                "{}: wrapped CRC mismatch stored={stored:#010x} expected={expected_crc:#010x}",
                context()
            )
        });
    }
}

fn triggers_output_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let mut rng = Rng::new(seed);
    let random_trigger_total = cfg.n(300_000, 3_000);
    let trigger_count = partition(random_trigger_total, cfg.threads, worker);
    let output_total = cfg.n(500_000, 5_000);
    let output_count = partition(output_total, cfg.threads, worker);
    let mut systematic_triggers = 0u64;

    if worker == 0 {
        // Minimal deterministic boundary reproducers for mode_byte vs encoded OFF.
        let zero_multizone = TriggerEffectConfig::MultiZone { strengths: [0; 10] };
        check_trigger_effect(findings, &zero_multizone, || {
            "targeted MultiZone all-zero encodes OFF but mode_byte()".to_string()
        });
        let zero_vibration = TriggerEffectConfig::Vibration {
            position: 2,
            amplitude: 0,
            frequency: 30,
        };
        check_trigger_effect(findings, &zero_vibration, || {
            "targeted Vibration amplitude=0 encodes OFF but mode_byte()".to_string()
        });
        let zero_freq_vibration = TriggerEffectConfig::Vibration {
            position: 2,
            amplitude: 6,
            frequency: 0,
        };
        check_trigger_effect(findings, &zero_freq_vibration, || {
            "targeted Vibration frequency=0 encodes OFF but mode_byte()".to_string()
        });
        // Full u8 sweep for Linear (256 * 256), plus boundary sweeps for every other field.
        for start in 0u8..=u8::MAX {
            for strength in 0u8..=u8::MAX {
                let effect = TriggerEffectConfig::Linear { start, strength };
                check_trigger_effect(findings, &effect, || {
                    format!("systematic Linear start={start} strength={strength}")
                });
                systematic_triggers += 1;
            }
        }
        for start in 0u8..=u8::MAX {
            for end in [0u8, 1, 2, 3, 6, 7, 8, 9, 255] {
                for strength in [0u8, 1, 8, 9, 255] {
                    let effect = TriggerEffectConfig::Weapon { start, end, strength };
                    check_trigger_effect(findings, &effect, || {
                        format!("systematic Weapon start={start} end={end} strength={strength}")
                    });
                    systematic_triggers += 1;
                }
            }
        }
        for strength in 0u8..=u8::MAX {
            for (start, end) in [(0u8, 0u8), (2, 3), (5, 4), (7, 8), (255, 255)] {
                let effect = TriggerEffectConfig::Weapon { start, end, strength };
                check_trigger_effect(findings, &effect, || {
                    format!("systematic Weapon strength={strength} start={start} end={end}")
                });
                systematic_triggers += 1;
            }
        }
        for position in 0u8..=u8::MAX {
            for (amplitude, frequency) in [(0u8, 0u8), (1, 1), (8, 30), (9, 255), (255, 255)] {
                let effect = TriggerEffectConfig::Vibration {
                    position,
                    amplitude,
                    frequency,
                };
                check_trigger_effect(findings, &effect, || {
                    format!("systematic Vibration position={position} amplitude={amplitude} frequency={frequency}")
                });
                systematic_triggers += 1;
            }
        }
        for amplitude in 0u8..=u8::MAX {
            for (position, frequency) in [(0u8, 1u8), (2, 30), (9, 255), (255, 0)] {
                let effect = TriggerEffectConfig::Vibration {
                    position,
                    amplitude,
                    frequency,
                };
                check_trigger_effect(findings, &effect, || {
                    format!("systematic Vibration amplitude={amplitude} position={position} frequency={frequency}")
                });
                systematic_triggers += 1;
            }
        }
        for frequency in 0u8..=u8::MAX {
            let effect = TriggerEffectConfig::Vibration {
                position: 2,
                amplitude: 6,
                frequency,
            };
            check_trigger_effect(findings, &effect, || format!("systematic Vibration frequency={frequency}"));
            systematic_triggers += 1;
        }
        for zone in 0..10 {
            for value in 0u8..=u8::MAX {
                let mut strengths = [0u8; 10];
                strengths[zone] = value;
                let effect = TriggerEffectConfig::MultiZone { strengths };
                check_trigger_effect(findings, &effect, || {
                    format!("systematic MultiZone zone={zone} value={value}")
                });
                systematic_triggers += 1;
            }
        }
        for effect in [
            TriggerEffectConfig::Off,
            TriggerEffectConfig::MultiZone { strengths: [0; 10] },
            TriggerEffectConfig::MultiZone { strengths: [255; 10] },
            TriggerEffectConfig::MultiZone { strengths: [0, 1, 2, 3, 4, 5, 6, 7, 8, 255] },
        ] {
            check_trigger_effect(findings, &effect, || format!("systematic boundary {effect:?}"));
            systematic_triggers += 1;
        }
    }

    for iteration in 0..trigger_count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        let effect = random_trigger_effect(&mut rng);
        check_trigger_effect(findings, &effect, || {
            format!("worker {worker} trigger iteration {iteration} seed {seed:#x}")
        });
    }

    let mut usb_builds = 0u64;
    let mut bt_builds = 0u64;
    let mut passthrough_builds = 0u64;
    let mut state = PadOutputState::default();
    for iteration in 0..output_count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        let ops = 1 + rng.usize(3);
        for _ in 0..ops {
            match rng.usize(14) {
                0 => state = random_pad_output_state(&mut rng),
                1 => {
                    let (r, g, b) = (rng.byte(), rng.byte(), rng.byte());
                    state.set_lightbar(r, g, b);
                }
                2 => {
                    let mask = rng.byte();
                    state.set_player_leds(mask);
                }
                3 => {
                    let mode = rng.byte();
                    state.set_mic_led(mode);
                }
                4 => {
                    let effect = random_trigger_effect(&mut rng);
                    let side = if rng.bool() { ds_core::triggers::TriggerSide::Left } else { ds_core::triggers::TriggerSide::Right };
                    state.set_trigger(side, &effect);
                }
                5 => {
                    let mut bytes = [0u8; 11];
                    for slot in &mut bytes {
                        *slot = rng.byte();
                    }
                    let side = if rng.bool() { ds_core::triggers::TriggerSide::Left } else { ds_core::triggers::TriggerSide::Right };
                    state.set_trigger_bytes(side, bytes);
                }
                6 => {
                    let mut left = [0u8; 11];
                    let mut right = [0u8; 11];
                    for slot in left.iter_mut().chain(right.iter_mut()) {
                        *slot = rng.byte();
                    }
                    state.set_triggers(left, right);
                }
                7 => {
                    let route = random_route(&mut rng);
                    state.set_speaker_route(route);
                }
                8 => {
                    // Direct public-field mutation, simulating deserialized/garbage state.
                    state.left_trigger = random_pad_output_state(&mut rng).left_trigger;
                }
                9 => {
                    let garbage = random_pad_output_state(&mut rng);
                    state.right_trigger = garbage.right_trigger;
                    state.player_leds = garbage.player_leds;
                    state.mic_led = garbage.mic_led;
                    state.speaker_route = garbage.speaker_route;
                    state.lightbar_setup_sent = garbage.lightbar_setup_sent;
                }
                10 => {
                    state.reset_for_passthrough();
                }
                11 => {
                    // passthrough_release_report must equal a fresh default state's first report.
                    let mut garbage = random_pad_output_state(&mut rng);
                    let report = garbage.passthrough_release_report();
                    let mut fresh = PadOutputState::default();
                    let expected = fresh.build_usb_report();
                    passthrough_builds += 1;
                    if report != expected {
                        findings.fail(|| {
                            format!(
                                "worker {worker} output iteration {iteration}: passthrough_release_report mismatch"
                            )
                        });
                    }
                    check_usb_report(findings, &PadOutputState::default(), &report, || {
                        format!("worker {worker} output iteration {iteration} passthrough release")
                    });
                    // passthrough_release_report() resets the state, emits a report carrying
                    // the one-shot lightbar setup, and leaves the state fully reset.
                    if garbage != PadOutputState::default() {
                        findings.fail(|| {
                            format!(
                                "worker {worker} output iteration {iteration}: passthrough_release_report left unexpected state {garbage:?}"
                            )
                        });
                    }
                }
                12 => {
                    state.lightbar = [rng.byte(), rng.byte(), rng.byte()];
                }
                _ => {
                    state.lightbar_setup_sent = rng.bool();
                }
            }
        }
        let before = state.clone();
        match rng.usize(5) {
            0 | 1 => {
                let report = state.build_usb_report();
                usb_builds += 1;
                check_usb_report(findings, &before, &report, || {
                    format!("worker {worker} output iteration {iteration} usb seed {seed:#x}")
                });
                if !state.lightbar_setup_sent {
                    findings.fail(|| format!("worker {worker}: build_usb_report did not set lightbar_setup_sent"));
                }
            }
            2 | 3 => {
                let seq = rng.byte();
                let packet = state.build_bt_report(seq);
                bt_builds += 1;
                check_bt_output_report(findings, &before, &packet, seq, || {
                    format!("worker {worker} output iteration {iteration} bt seq={seq} seed {seed:#x}")
                });
                if !state.lightbar_setup_sent {
                    findings.fail(|| format!("worker {worker}: build_bt_report did not set lightbar_setup_sent"));
                }
            }
            _ => {
                let report = state.build_usb_report();
                let usb_builds_local = report;
                usb_builds += 1;
                check_usb_report(findings, &before, &usb_builds_local, || {
                    format!("worker {worker} output iteration {iteration} usb-both seed {seed:#x}")
                });
                let mut clone = before.clone();
                let seq = rng.byte();
                let packet = clone.build_bt_report(seq);
                bt_builds += 1;
                check_bt_output_report(findings, &before, &packet, seq, || {
                    format!("worker {worker} output iteration {iteration} bt-both seq={seq} seed {seed:#x}")
                });
            }
        }
    }

    stats.bump("systematic_trigger_checks", systematic_triggers);
    stats.bump("usb_reports_checked", usb_builds);
    stats.bump("bt_reports_checked", bt_builds);
    stats.bump("passthrough_reports_checked", passthrough_builds);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 4a: VoiceLoudness numerical robustness and NaN-poisoning probes
// ---------------------------------------------------------------------------------------

fn check_voice_level(findings: &Findings, level: f32, context: impl FnOnce() -> String) {
    if !level.is_finite() || !(0.0..=1.0).contains(&level) {
        findings.fail(|| format!("{}: VoiceLoudness::level()={level} outside finite 0..=1", context()));
    }
}

fn random_audio_block(rng: &mut Rng, len: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(len);
    let mode = rng.usize(10);
    for index in 0..len {
        let value = match mode {
            0 => 0.0,
            1 => if index % 2 == 0 { 0.25 } else { -0.25 },
            2 => 0.0005 * (rng.unit_f32() * 2.0 - 1.0),
            3 => 0.2 * (2.0 * std::f32::consts::PI * 1000.0 * index as f32 / 48_000.0).sin(),
            4 => nasty_f32(rng),
            5 => if rng.usize(40) == 0 { nasty_f32(rng) } else { rng.unit_range_f32(-0.05, 0.05) },
            6 => if rng.usize(200) == 0 { f32::NAN } else { rng.unit_range_f32(-0.5, 0.5) },
            7 => if rng.usize(250) == 0 { f32::INFINITY } else { rng.unit_range_f32(-0.5, 0.5) },
            8 => if rng.usize(100) == 0 { nasty_f32(rng) } else { 0.01 * (rng.unit_f32() * 2.0 - 1.0) },
            _ => rng.unit_range_f32(-0.8, 0.8),
        };
        out.push(value);
    }
    out
}

fn voice_loudness_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let mut rng = Rng::new(seed);
    let total = cfg.n(20_000, 800);
    let count = partition(total, cfg.threads, worker);
    let mut samples = 0u64;
    let mut checks = 0u64;
    let mut blocks = 0u64;
    let mut loudness = VoiceLoudness::new();
    let lengths = [0usize, 1, 2, 10, 100, 479, 480, 481, 960, 1_440, 2_400];

    if worker == 0 {
        // Targeted non-finite / extreme-input poisoning probes.
        let loud_sine: Vec<f32> = (0..9_600)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin())
            .collect();
        let mut nan_block = vec![0.0f32; 480];
        nan_block[0] = f32::NAN;

        let mut adaptive = VoiceLoudness::new();
        adaptive.push_f32(&nan_block);
        adaptive.push_f32(&loud_sine);
        let level = adaptive.level();
        if !(level > 0.25) || !level.is_finite() {
            findings.fail(|| {
                format!(
                    "VoiceLoudness NaN poisoning: after a 480-sample block containing NaN and a clean 0.2 s loud sine, \
                     level()={level} (expected > 0.25). A single NaN permanently poisons the biquad filter state."
                )
            });
        }

        let mut fixed = VoiceLoudness::new();
        fixed.set_fixed_range(Some(-60.0), Some(-10.0));
        fixed.push_f32(&nan_block);
        fixed.push_f32(&loud_sine);
        let level = fixed.level();
        if !(level > 0.25) || !level.is_finite() {
            findings.fail(|| {
                format!(
                    "VoiceLoudness fixed-range NaN poisoning: after NaN block + clean loud sine, level()={level} \
                     (expected > 0.25). NaN PCM must not poison persistent filter state."
                )
            });
        }

        // A large *finite* block overflows the f32 sum-of-squares to +inf while the filter
        // states stay finite, which records an infinite room-noise floor.
        let mut extreme = VoiceLoudness::new();
        extreme.push_f32(&vec![1.0e20f32; 480]);
        extreme.reset();
        // Give a legitimate adaptive floor time to decay: finite-but-extreme audio may raise
        // the tracked noise floor (which is then allowed to relax); what must never happen is
        // a non-finite floor that makes the meter permanently unresponsive.
        let quiet_room: Vec<f32> = (0..48_000)
            .map(|i| 0.0005 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin())
            .collect();
        extreme.push_f32(&quiet_room);
        extreme.push_f32(&loud_sine);
        let level = extreme.level();
        if !(level > 0.25) || !level.is_finite() {
            findings.fail(|| {
                format!(
                    "VoiceLoudness finite-extreme poisoning: after a finite 1e20 block, reset(), 1 s clean quiet room, \
                     then a clean loud sine, level()={level} (expected > 0.25). The adaptive noise floor became \
                     non-finite and survives reset."
                )
            });
        }

        let mut inf_then_reset = VoiceLoudness::new();
        inf_then_reset.push_f32(&[f32::INFINITY; 480]);
        inf_then_reset.reset();
        inf_then_reset.push_f32(&loud_sine);
        let level = inf_then_reset.level();
        if !(level > 0.25) || !level.is_finite() {
            findings.fail(|| {
                format!(
                    "VoiceLoudness Inf poisoning survived reset: level()={level} after Inf block, reset(), loud sine"
                )
            });
        }
        // Verify the explicit reset contract on ordinary silence.
        let mut clean = VoiceLoudness::new();
        clean.push_f32(&vec![0.0; 480]);
        clean.reset();
        if clean.level() != 0.0 {
            findings.fail(|| format!("VoiceLoudness reset did not zero level: {}", clean.level()));
        }
    }

    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        if rng.usize(4) == 0 {
            loudness = VoiceLoudness::new();
        }
        match rng.usize(10) {
            0 => loudness.set_gate_range(8.0, 20.0),
            1 => loudness.set_gate_range(0.0, 0.0),
            2 => loudness.set_gate_range(-5.0, 5.0),
            3 => loudness.set_gate_range(nasty_f32(&mut rng), nasty_f32(&mut rng)),
            4 => loudness.set_fixed_range(None, None),
            5 => loudness.set_fixed_range(Some(nasty_f32(&mut rng)), Some(nasty_f32(&mut rng))),
            6 => loudness.set_fixed_range(Some(-58.0), None),
            7 => loudness.set_fixed_range(None, Some(-26.0)),
            8 => loudness.set_fixed_range(
                Some(if rng.bool() { -60.0 } else { f32::NEG_INFINITY }),
                Some(if rng.bool() { -10.0 } else { f32::INFINITY }),
            ),
            _ => {
                loudness.reset();
                if loudness.level() != 0.0 {
                    findings.fail(|| format!("reset level {} != 0", loudness.level()));
                }
            }
        }
        if rng.usize(2) == 0 {
            loudness.reset();
        }
        let len = if rng.usize(20) == 0 {
            rng.usize(4_800)
        } else {
            lengths[rng.usize(lengths.len())]
        };
        let samples_vec = random_audio_block(&mut rng, len);
        samples += len as u64;
        let mut offset = 0usize;
        let mut chunks = 0usize;
        while offset < len {
            let remaining = len - offset;
            let chunk_len = if rng.usize(6) == 0 {
                1 + rng.usize(remaining)
            } else {
                (1 + rng.usize(remaining)).min(480)
            };
            loudness.push_f32(&samples_vec[offset..offset + chunk_len]);
            offset += chunk_len;
            chunks += 1;
            let level = loudness.level();
            checks += 1;
            if chunks % 3 == 0 || offset == len {
                check_voice_level(findings, level, || {
                    format!("worker {worker} voice iteration {iteration} seed {seed:#x} offset {offset}/{len}")
                });
            }
        }
        // Also call with an empty slice and with i16 samples.
        loudness.push_f32(&[]);
        if rng.usize(2) == 0 {
            let i16_len = rng.usize(481);
            let mut i16_samples = Vec::with_capacity(i16_len);
            for _ in 0..i16_len {
                i16_samples.push(match rng.usize(10) {
                    0 => i16::MIN,
                    1 => i16::MAX,
                    2 => 0,
                    3 => rng.next_u64() as i16,
                    _ => (rng.unit_f32() * 65535.0 - 32768.0) as i16,
                });
            }
            samples += i16_len as u64;
            loudness.push_i16(&i16_samples);
            blocks += (i16_len / 480) as u64;
        }
        let level = loudness.level();
        checks += 1;
        check_voice_level(findings, level, || {
            format!("worker {worker} voice iteration {iteration} seed {seed:#x} final")
        });
        if rng.usize(8) == 0 {
            loudness.reset();
            let level = loudness.level();
            checks += 1;
            check_voice_level(findings, level, || format!("worker {worker} post-reset iteration {iteration}"));
            if level != 0.0 {
                findings.fail(|| format!("worker {worker} reset: level {level} != 0.0"));
            }
        }
    }
    stats.bump("samples_pushed", samples);
    stats.bump("level_checks", checks);
    stats.bump("extra_blocks", blocks);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 4b: HapticSynth + HapticMixer robustness
// ---------------------------------------------------------------------------------------

fn check_mixer_output(findings: &Findings, left: &[f32], right: &[f32], context: impl FnOnce() -> String) {
    let bad = left
        .iter()
        .chain(right.iter())
        .enumerate()
        .find(|(_, value)| !value.is_finite() || value.abs() > 1.0);
    if let Some((index, value)) = bad {
        findings.fail(|| {
            format!(
                "{}: HapticMixer output not finite/bounded: sample[{index}]={value} (left_len={}, right_len={})",
                context(),
                left.len(),
                right.len()
            )
        });
    }
}

fn random_clip_samples(rng: &mut Rng, len: usize) -> Vec<f32> {
    if len == 0 {
        return Vec::new();
    }
    if len > 4096 {
        let pattern = [
            0.0f32,
            0.25,
            -0.25,
            1.0,
            -1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
        ];
        return (0..len).map(|i| pattern[(i * 7 + 3) % pattern.len()]).collect();
    }
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        out.push(match rng.usize(20) {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => f32::MAX,
            4 => f32::MIN,
            5 => f32::MIN_POSITIVE,
            6 => 0.0,
            7 => -0.0,
            8 => 1.0,
            9 => -1.0,
            10 => f32::from_bits(rng.next_u32()),
            11 => rng.unit_range_f32(-2.0, 2.0),
            _ => rng.unit_range_f32(-0.5, 0.5),
        });
    }
    out
}

fn random_clip_pair(rng: &mut Rng) -> (Vec<f32>, Vec<f32>) {
    let left_len = match rng.usize(20) {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 7,
        5 => 32,
        6 => 128,
        7 => 512,
        8 => 2_048,
        9 if rng.usize(64) == 0 => 48_000,
        10 => 1 + rng.usize(16),
        _ => rng.usize(300),
    };
    let right_len = match rng.usize(6) {
        0 => 0,
        1 if left_len > 0 => 1 + rng.usize(left_len),
        2 => left_len + rng.usize(8),
        3 => left_len.saturating_sub(rng.usize(4)),
        _ => left_len,
    };
    (
        random_clip_samples(rng, left_len),
        random_clip_samples(rng, right_len),
    )
}

fn check_synth_output(findings: &Findings, left: &[f32], right: &[f32], context: impl FnOnce() -> String) {
    if left.is_empty() || left.len() != right.len() {
        findings.fail(|| format!("{}: synth lengths left={} right={}", context(), left.len(), right.len()));
        return;
    }
    if let Some((index, value)) = left
        .iter()
        .chain(right.iter())
        .enumerate()
        .find(|(_, value)| !value.is_finite() || value.abs() > 1.0)
    {
        findings.fail(|| format!("{}: synth sample[{index}]={value} not finite/bounded", context()));
    }
}

fn haptic_mixer_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let mut rng = Rng::new(seed);
    let total = cfg.n(120_000, 1_200);
    let count = partition(total, cfg.threads, worker);
    let mut rendered_samples = 0u64;
    let mut clips_played = 0u64;
    let mut renders = 0u64;
    let mut clears = 0u64;
    let mut cues = 0u64;
    let mut synth_outputs = 0u64;
    let mut synth_frames = 0u64;

    if worker == 0 {
        // Explicit NaN / extreme-overlap mixer probes run first so their clear diagnostics
        // are not crowded out by random-loop failures from other workers.
        let mut nan_mixer = HapticMixer::default();
        if nan_mixer.play_owned(vec![f32::NAN, 0.2], vec![0.0, 0.2]) {
            let (left, right) = nan_mixer.render(2);
            check_mixer_output(findings, &left, &right, || {
                "HapticMixer explicit NaN clip probe".to_string()
            });
        }
        let mut saturate_mixer = HapticMixer::default();
        saturate_mixer.play(&[f32::MAX; 4], &[f32::MAX; 4]);
        saturate_mixer.play(&[f32::MAX; 4], &[f32::MAX; 4]);
        saturate_mixer.play(&[f32::MIN; 4], &[f32::MIN; 4]);
        saturate_mixer.play(&[f32::MIN; 4], &[f32::MIN; 4]);
        let (left, right) = saturate_mixer.render(4);
        check_mixer_output(findings, &left, &right, || {
            "HapticMixer extreme finite saturation (+MAX/+MAX/-MAX/-MAX) probe".to_string()
        });
        let mut inf_mixer = HapticMixer::default();
        inf_mixer.play(&[f32::INFINITY; 4], &[f32::INFINITY; 4]);
        inf_mixer.play(&[f32::NEG_INFINITY; 4], &[f32::NEG_INFINITY; 4]);
        let (left, right) = inf_mixer.render(4);
        check_mixer_output(findings, &left, &right, || {
            "HapticMixer +Inf/-Inf overlap probe".to_string()
        });

        // Exhaustive-ish numerical matrix over all built-in cues and extreme gains/rates.
        let rates = [0u32, 1, 8_000, 24_000, 48_000, 96_000, 192_000];
        let gains = [
            0.0f32,
            1.0,
            -1.0,
            0.5,
            2.0,
            10.0,
            f32::MAX,
            f32::MIN,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        for cue in HapticCue::ALL {
            for rate in rates {
                for gain in gains {
                    let (left, right) = synthesize_cue(cue, gain, rate);
                    synth_outputs += 1;
                    synth_frames += left.len() as u64;
                    check_synth_output(findings, &left, &right, || {
                        format!("synthesize_cue({cue:?}, gain={gain}, rate={rate})")
                    });
                    if !(gain.is_finite() && gain > 0.0)
                        && left.iter().chain(right.iter()).any(|value| *value != 0.0)
                    {
                        findings.fail(|| {
                            format!(
                                "synthesize_cue({cue:?}, non-positive/non-finite gain={gain}, rate={rate}) produced non-zero output"
                            )
                        });
                    }
                }
            }
            let zero_rate = synthesize_cue(cue, 1.0, 0);
            let fallback = synthesize_cue(cue, 1.0, 48_000);
            if zero_rate != fallback {
                findings.fail(|| format!("synthesize_cue({cue:?}) sample_rate 0 did not fall back to 48 kHz"));
            }
        }

        // Empty / zero-capacity behavior.
        let mut disabled = HapticMixer::with_max_clips(48_000, 0);
        if disabled.play(&[0.1], &[0.1]) || disabled.play_cue(HapticCue::ScrollTick, 1.0) || !disabled.is_empty() {
            findings.fail(|| "HapticMixer max_clips=0 accepted a clip".to_string());
        }
        let mut empty_mixer = HapticMixer::default();
        if empty_mixer.play(&[], &[]) || empty_mixer.play_owned(Vec::new(), Vec::new()) {
            findings.fail(|| "HapticMixer accepted a completely empty clip".to_string());
        }
        let (left, right) = empty_mixer.render(16);
        check_mixer_output(findings, &left, &right, || "empty mixer render".to_string());
    }

    let mut mixer = HapticMixer::new(48_000);
    let mut max_clips = 16usize;
    for operation in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        if rng.usize(500) == 0 {
            let rate = [0u32, 8_000, 24_000, 48_000, 96_000][rng.usize(5)];
            max_clips = [0usize, 1, 2, 8, 16, 32][rng.usize(6)];
            mixer = HapticMixer::with_max_clips(rate, max_clips);
        }
        let action = rng.usize(100);
        match action {
            0..=6 => {
                mixer.clear();
                clears += 1;
            }
            7..=10 => {
                mixer.stop_all();
                clears += 1;
            }
            11..=30 => {
                let (left, right) = random_clip_pair(&mut rng);
                let accepted = mixer.play(&left, &right);
                clips_played += 1;
                let both_empty = left.is_empty() && right.is_empty();
                if !both_empty && max_clips > 0 && !accepted {
                    findings.fail(|| format!("worker {worker} op {operation}: play rejected non-empty clip"));
                }
                if (both_empty || max_clips == 0) && accepted {
                    findings.fail(|| {
                        format!(
                            "worker {worker} op {operation}: play accepted empty/disabled clip (both_empty={both_empty}, max_clips={max_clips})"
                        )
                    });
                }
            }
            31..=46 => {
                let (left, right) = random_clip_pair(&mut rng);
                let accepted = mixer.play_owned(left.clone(), right.clone());
                clips_played += 1;
                if left.is_empty() && right.is_empty() && accepted {
                    findings.fail(|| format!("worker {worker} op {operation}: play_owned accepted empty clip"));
                }
                if max_clips == 0 && accepted {
                    findings.fail(|| format!("worker {worker} op {operation}: play_owned accepted with max_clips=0"));
                }
            }
            47..=54 => {
                let cue = HapticCue::ALL[rng.usize(HapticCue::ALL.len())];
                let gain = nasty_f32(&mut rng);
                let accepted = mixer.play_cue(cue, gain);
                cues += 1;
                if max_clips == 0 && accepted {
                    findings.fail(|| format!("worker {worker} op {operation}: play_cue accepted with max_clips=0"));
                }
            }
            55..=59 => {
                let (left, right) = random_clip_pair(&mut rng);
                clips_played += 1;
                mixer.apply(MixerCommand::Play { left, right });
            }
            60..=63 => {
                let cue = HapticCue::ALL[rng.usize(HapticCue::ALL.len())];
                let gain = nasty_f32(&mut rng);
                cues += 1;
                mixer.apply(MixerCommand::PlayCue { cue, gain });
            }
            64..=66 => {
                mixer.apply(MixerCommand::Stop);
                clears += 1;
            }
            67..=70 => {
                mixer.apply(MixerCommand::SetGain(nasty_f32(&mut rng)));
            }
            71..=77 => {
                mixer.set_gain(nasty_f32(&mut rng));
            }
            78..=93 => {
                let left_len = match rng.usize(10) {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => 17,
                    4 => 64,
                    5 => 512,
                    _ => rng.usize(600),
                };
                let right_len = match rng.usize(6) {
                    0 => 0,
                    1 => left_len.saturating_sub(1),
                    2 => left_len + 1,
                    _ => left_len,
                };
                let mut left = vec![9.5f32; left_len];
                let mut right = vec![-9.5f32; right_len];
                mixer.render_into(&mut left, &mut right);
                renders += 1;
                let frames = left_len.min(right_len);
                rendered_samples += (frames * 2) as u64;
                check_mixer_output(findings, &left[..frames], &right[..frames], || {
                    format!(
                        "worker {worker} mixer op {operation} render_into frames={frames} gains={} active={}",
                        mixer.gain(),
                        mixer.active_clips()
                    )
                });
                if left_len > frames && left[frames..].iter().any(|value| *value != 9.5) {
                    findings.fail(|| format!("render_into wrote beyond shorter right buffer (left tail) at op {operation}"));
                }
                if right_len > frames && right[frames..].iter().any(|value| *value != -9.5) {
                    findings.fail(|| format!("render_into wrote beyond shorter left buffer (right tail) at op {operation}"));
                }
            }
            _ => {
                let frames = match rng.usize(10) {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 7,
                    4 => 64,
                    5 => 512,
                    6 => 4_096,
                    _ => rng.usize(1_000),
                };
                let (left, right) = mixer.render(frames);
                renders += 1;
                rendered_samples += (frames * 2) as u64;
                check_mixer_output(findings, &left, &right, || {
                    format!(
                        "worker {worker} mixer op {operation} render frames={frames} gains={} active={}",
                        mixer.gain(),
                        mixer.active_clips()
                    )
                });
                if mixer.active_clips() > max_clips {
                    findings.fail(|| {
                        format!(
                            "worker {worker} op {operation}: active_clips {} > max_clips {max_clips}",
                            mixer.active_clips()
                        )
                    });
                }
            }
        }
    }
    stats.bump("synth_outputs_checked", synth_outputs);
    stats.bump("synth_frames_rendered", synth_frames);
    stats.bump("mixer_rendered_samples", rendered_samples);
    stats.bump("mixer_clips_played", clips_played);
    stats.bump("mixer_cues_played", cues);
    stats.bump("mixer_renders", renders);
    stats.bump("mixer_clears", clears);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 4c: compute_light robustness
// ---------------------------------------------------------------------------------------

fn light_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let mut rng = Rng::new(seed);
    let total = cfg.n(100_000, 1_500);
    let count = partition(total, cfg.threads, worker);
    let mut extreme_now = 0u64;
    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        let cfg_light = LightConfig {
            enabled: rng.bool(),
            idle_color: [rng.byte(), rng.byte(), rng.byte()],
            voice_color: [rng.byte(), rng.byte(), rng.byte()],
            paused_color: [rng.byte(), rng.byte(), rng.byte()],
            voice_reactive: rng.bool(),
            breathe: rng.bool(),
            player_leds: rng.bool(),
            mic_led_sync: rng.bool(),
            low_battery_percent: rng.byte(),
        };
        let voice_level = match rng.usize(8) {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => -rng.unit_range_f32(0.0, 100.0),
            4 => 1.0 + rng.unit_range_f32(0.0, 100.0),
            5 => f32::MAX,
            6 => f32::MIN,
            _ => rng.unit_range_f32(-0.5, 1.5),
        };
        let now_sec = match rng.usize(12) {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => f64::NEG_INFINITY,
            3 => -rng.unit_f64() * 1e6,
            4 => f64::MAX,
            5 => f64::MIN,
            6 => rng.unit_f64() * 1e12,
            7 => rng.unit_f64() * 1e-12,
            8 => f64::from_bits(rng.next_u64()),
            _ => {
                extreme_now += 1;
                rng.unit_f64() * 24.0
            }
        };
        let input = LightInput {
            desktop_enabled: rng.bool(),
            mic_open: rng.bool(),
            voice_level,
            battery_percent: rng.byte(),
            charging: rng.bool(),
            passthrough: rng.bool(),
            now_sec,
        };
        let frame = compute_light(&cfg_light, &input);
        let paused = !input.desktop_enabled || input.passthrough;
        let voice_active = cfg_light.enabled && cfg_light.voice_reactive && input.mic_open && !paused;
        let low_battery = cfg_light.is_low_battery(input.battery_percent, input.charging);
        let expected_player = if cfg_light.player_leds {
            Some(if !cfg_light.enabled || paused {
                0
            } else if low_battery {
                1
            } else {
                4
            })
        } else {
            None
        };
        let expected_mic = if cfg_light.mic_led_sync {
            Some(if cfg_light.enabled && input.mic_open { 1 } else { 0 })
        } else {
            None
        };
        if frame.player_leds != expected_player {
            findings.fail(|| {
                format!(
                    "worker {worker} light iter {iteration}: player_leds {:?} expected {:?}",
                    frame.player_leds, expected_player
                )
            });
        }
        if frame.mic_led != expected_mic {
            findings.fail(|| {
                format!(
                    "worker {worker} light iter {iteration}: mic_led {:?} expected {:?}",
                    frame.mic_led, expected_mic
                )
            });
        }
        if !cfg_light.enabled && frame.rgb != [0, 0, 0] {
            findings.fail(|| format!("worker {worker} light iter {iteration}: disabled light rgb {:?}", frame.rgb));
        }
        if cfg_light.enabled && paused && !voice_active && frame.rgb != cfg_light.paused_color {
            findings.fail(|| {
                format!(
                    "worker {worker} light iter {iteration}: paused rgb {:?} expected paused_color {:?}",
                    frame.rgb, cfg_light.paused_color
                )
            });
        }
        if cfg_light.enabled && !paused && !voice_active && !cfg_light.breathe && frame.rgb != cfg_light.idle_color {
            findings.fail(|| {
                format!(
                    "worker {worker} light iter {iteration}: non-breathing idle rgb {:?} expected {:?}",
                    frame.rgb, cfg_light.idle_color
                )
            });
        }
        if voice_active {
            let clamped = if voice_level.is_finite() {
                voice_level.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if clamped <= 0.0 && frame.rgb != cfg_light.idle_color {
                findings.fail(|| {
                    format!("worker {worker} light iter {iteration}: voice level 0 rgb {:?} != idle", frame.rgb)
                });
            }
            if clamped >= 1.0 && frame.rgb != cfg_light.voice_color {
                findings.fail(|| {
                    format!("worker {worker} light iter {iteration}: voice level 1 rgb {:?} != voice color", frame.rgb)
                });
            }
        }
    }
    stats.bump("moderate_now_cases", extreme_now);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 5: MicPolicyEngine state machine fuzz (1,000,000 steps in heavy mode)
// ---------------------------------------------------------------------------------------

fn ref_normalize_process(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn ref_is_process_excluded(client: &str, excluded: &[String]) -> bool {
    let normalized = ref_normalize_process(client);
    if normalized.is_empty() {
        return false;
    }
    excluded.iter().any(|entry| {
        let needle = ref_normalize_process(entry);
        !needle.is_empty() && (normalized == needle || normalized.contains(&needle))
    })
}

fn ref_external_demand(cfg: &MicPolicyConfig, input: &MicPolicyInput) -> bool {
    if !cfg.allow_external_apps {
        return false;
    }
    input
        .active_input_clients
        .iter()
        .filter(|client| !client.trim().is_empty())
        .filter(|client| !ref_normalize_process(client).is_empty())
        .any(|client| !ref_is_process_excluded(client, &cfg.excluded_processes))
}

fn ref_demand(cfg: &MicPolicyConfig, input: &MicPolicyInput) -> Option<MicReason> {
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
            } else if ref_external_demand(cfg, input) {
                Some(MicReason::ExternalApp)
            } else {
                None
            }
        }
    }
}

#[derive(Clone, Default)]
struct RefMicEngine {
    last_mode: Option<MicPolicyMode>,
    released_at_ms: Option<u64>,
    open: bool,
    reason: MicReason,
}

impl RefMicEngine {
    fn new() -> Self {
        Self {
            last_mode: None,
            released_at_ms: None,
            open: false,
            reason: MicReason::None,
        }
    }

    fn reset(&mut self) {
        self.last_mode = None;
        self.released_at_ms = None;
        self.open = false;
        self.reason = MicReason::None;
    }

    fn evaluate(&mut self, cfg: &MicPolicyConfig, input: &MicPolicyInput) -> MicDecision {
        if self.last_mode != Some(cfg.mode) {
            self.last_mode = Some(cfg.mode);
            self.released_at_ms = None;
            self.open = false;
            self.reason = MicReason::None;
        }
        let now = input.now_ms;
        if let Some(reason) = ref_demand(cfg, input) {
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

fn random_mic_mode(rng: &mut Rng) -> MicPolicyMode {
    match rng.usize(3) {
        0 => MicPolicyMode::BindingAndSmart,
        1 => MicPolicyMode::FollowHal,
        _ => MicPolicyMode::Manual,
    }
}

fn random_tail_ms(rng: &mut Rng) -> u32 {
    match rng.usize(14) {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 399,
        4 => 400,
        5 => 401,
        6 => 1_000,
        7 => 5_000,
        8 => u32::MAX,
        9 => u32::MAX - 1,
        10 => 0x8000_0000,
        11 => rng.next_u32(),
        12 => rng.usize(10_000) as u32,
        _ => 400,
    }
}

fn random_process_raw(rng: &mut Rng) -> String {
    const ALPHABET: [char; 31] = [
        'a', 'b', 'c', 'Z', 'Q', '0', '1', '9', ' ', ' ', '.', '-', '_', '/', ':', '!', '?', '(', ')', '[', ']',
        '\t', '\n', '微', '信', '控', '制', '中', '心', 'é', 'ß',
    ];
    let len = match rng.usize(10) {
        0 => 0,
        1 => 1,
        2 => rng.usize(5),
        3 => rng.usize(80),
        _ => rng.usize(25),
    };
    let mut out = String::new();
    for _ in 0..len {
        out.push(ALPHABET[rng.usize(ALPHABET.len())]);
    }
    out
}

fn make_process_pool(rng: &mut Rng) -> Vec<String> {
    let mut pool = vec![
        String::new(),
        "   ".to_string(),
        "!!!".to_string(),
        "System Settings".to_string(),
        "System Preferences".to_string(),
        "SystemPreferences".to_string(),
        "com.apple.systempreferences".to_string(),
        "Control Center".to_string(),
        "ControlCenter".to_string(),
        "controlcenter".to_string(),
        "com.apple.ControlCenter".to_string(),
        "Audacity".to_string(),
        "Zoom".to_string(),
        "com.example.Recorder".to_string(),
        "/Applications/Zoom.app/Contents/MacOS/Zoom".to_string(),
        "/System/Library/CoreServices/System Settings.app/Contents/MacOS/System Settings".to_string(),
        "微信".to_string(),
        "网易云音乐".to_string(),
        "微信WeChat".to_string(),
        "MixedCase.App".to_string(),
        "  control   center  ".to_string(),
        "A".repeat(40),
        "系统设置".to_string(),
    ];
    for _ in 0..24 {
        pool.push(random_process_raw(rng));
    }
    pool
}

fn random_clients(rng: &mut Rng, pool: &[String]) -> Vec<String> {
    let count = match rng.usize(10) {
        0 => 0,
        1..=3 => rng.usize(2),
        _ => rng.usize(4),
    };
    (0..count).map(|_| pool[rng.usize(pool.len())].clone()).collect()
}

fn random_excluded(rng: &mut Rng, pool: &[String]) -> Vec<String> {
    let count = rng.usize(6);
    (0..count).map(|_| pool[rng.usize(pool.len())].clone()).collect()
}

fn mutate_mic_config(rng: &mut Rng, pool: &[String], previous: Option<&MicPolicyConfig>) -> MicPolicyConfig {
    if let Some(previous) = previous {
        if rng.usize(100) < 68 {
            let mut cfg = previous.clone();
            if rng.usize(100) < 4 {
                cfg.mode = random_mic_mode(rng);
            }
            if rng.usize(100) < 8 {
                cfg.tail_ms = random_tail_ms(rng);
            }
            if rng.usize(100) < 4 {
                cfg.allow_external_apps = rng.bool();
            }
            if rng.usize(100) < 4 {
                cfg.auto_switch_default_input = rng.bool();
            }
            if rng.usize(100) < 6 {
                cfg.excluded_processes = random_excluded(rng, pool);
            }
            return cfg;
        }
    }
    MicPolicyConfig {
        mode: random_mic_mode(rng),
        tail_ms: random_tail_ms(rng),
        allow_external_apps: rng.bool(),
        auto_switch_default_input: rng.bool(),
        excluded_processes: random_excluded(rng, pool),
    }
}

fn generate_mic_now(rng: &mut Rng, last: &mut u64) -> u64 {
    let now = match rng.usize(20) {
        0..=8 => last.saturating_add(match rng.usize(8) {
            0 => 0,
            1 => 1,
            2 => 10,
            3 => 399,
            4 => 400,
            5 => 401,
            _ => rng.usize(2_000) as u64,
        }),
        9 => last.saturating_add(rng.usize(1_000_000) as u64),
        10..=12 => last.saturating_sub(rng.usize(2_000) as u64),
        13 => 0,
        14 => 1,
        15 => u64::MAX,
        16 => u64::MAX.saturating_sub(rng.usize(1_000) as u64),
        17 => u64::MAX / 2,
        18 => rng.next_u64(),
        _ => *last,
    };
    *last = now;
    now
}

fn mic_policy_probes(findings: &Findings) {
    // 1. Manual mode must ignore bindings, toggles, HAL leases and external apps.
    let manual_cfg = MicPolicyConfig {
        mode: MicPolicyMode::Manual,
        tail_ms: 0,
        ..MicPolicyConfig::default()
    };
    let mut engine = MicPolicyEngine::new();
    for now in [0u64, 100, 1_000, u64::MAX - 1, u64::MAX] {
        let decision = engine.evaluate(
            &manual_cfg,
            &MicPolicyInput {
                now_ms: now,
                binding_hold_active: true,
                binding_toggle_active: true,
                manual_open: false,
                hal_lease_active: true,
                active_input_clients: vec!["Audacity".into(), "Zoom".into()],
            },
        );
        if decision.open_bt_mic || decision.active_reason != MicReason::None {
            findings.fail(|| {
                format!(
                    "Manual mode opened/held by non-manual inputs at now={now}: {decision:?} (must be closed, reason None)"
                )
            });
        }
    }
    // Mode switch while open/binding-held must cancel any tail/open state.
    let smart = MicPolicyConfig::default();
    let mut engine = MicPolicyEngine::new();
    let _ = engine.evaluate(
        &smart,
        &MicPolicyInput {
            now_ms: 10,
            binding_hold_active: true,
            ..MicPolicyInput::default()
        },
    );
    let switched = engine.evaluate(
        &manual_cfg,
        &MicPolicyInput {
            now_ms: 11,
            binding_hold_active: true,
            binding_toggle_active: true,
            hal_lease_active: true,
            active_input_clients: vec!["Audacity".into()],
            ..MicPolicyInput::default()
        },
    );
    if switched.open_bt_mic || switched.active_reason != MicReason::None {
        findings.fail(|| {
            format!(
                "switching from BindingAndSmart to Manual left microphone open: {switched:?}"
            )
        });
    }
    // Manual open -> tail -> closed, with all non-manual demands true throughout.
    let tailed_manual = MicPolicyConfig {
        mode: MicPolicyMode::Manual,
        tail_ms: 400,
        ..MicPolicyConfig::default()
    };
    let mut engine = MicPolicyEngine::new();
    let open = engine.evaluate(
        &tailed_manual,
        &MicPolicyInput {
            now_ms: 10,
            manual_open: true,
            binding_hold_active: true,
            binding_toggle_active: true,
            hal_lease_active: true,
            active_input_clients: vec!["Audacity".into()],
        },
    );
    let tail = engine.evaluate(
        &tailed_manual,
        &MicPolicyInput {
            now_ms: 20,
            binding_hold_active: true,
            binding_toggle_active: true,
            hal_lease_active: true,
            active_input_clients: vec!["Audacity".into()],
            ..MicPolicyInput::default()
        },
    );
    let released = engine.evaluate(
        &tailed_manual,
        &MicPolicyInput {
            now_ms: 420,
            binding_hold_active: true,
            binding_toggle_active: true,
            hal_lease_active: true,
            active_input_clients: vec!["Audacity".into()],
            ..MicPolicyInput::default()
        },
    );
    if !open.open_bt_mic || open.active_reason != MicReason::Manual {
        findings.fail(|| format!("Manual explicit open wrong: {open:?}"));
    }
    if !tail.open_bt_mic || tail.active_reason != MicReason::Tail {
        findings.fail(|| format!("Manual release tail wrong: {tail:?}"));
    }
    if released.open_bt_mic || released.active_reason != MicReason::None {
        findings.fail(|| format!("Manual tail did not release: {released:?}"));
    }

    // 2. BindingAndSmart with only excluded processes must never open by itself.
    let smart_cfg = MicPolicyConfig::default();
    let excluded_only_sets: [&[&str]; 4] = [
        &["System Settings"],
        &["Control Center"],
        &["System Preferences", "SystemPreferences", "com.apple.systempreferences"],
        &[
            "/System/Library/CoreServices/System Settings.app/Contents/MacOS/System Settings",
            "ControlCenter",
        ],
    ];
    for clients in excluded_only_sets {
        let mut engine = MicPolicyEngine::new();
        for now in [0u64, 100, 500, 5_000, u64::MAX - 10, u64::MAX] {
            let decision = engine.evaluate(
                &smart_cfg,
                &MicPolicyInput {
                    now_ms: now,
                    hal_lease_active: true,
                    active_input_clients: clients.iter().map(|s| (*s).to_string()).collect(),
                    ..MicPolicyInput::default()
                },
            );
            if decision.open_bt_mic || decision.active_reason != MicReason::None {
                findings.fail(|| {
                    format!(
                        "BindingAndSmart opened mic with only excluded clients {clients:?} at now={now}: {decision:?}"
                    )
                });
            }
        }
    }

    // 3. Unicode-only process names currently normalize to the empty string, so an exact
    //    excluded_processes entry can never match them.
    let unicode_cfg = MicPolicyConfig {
        mode: MicPolicyMode::BindingAndSmart,
        tail_ms: 0,
        allow_external_apps: true,
        auto_switch_default_input: false,
        excluded_processes: vec!["微信".into(), "网易云音乐".into(), "系统设置".into()],
    };
    for name in ["微信", "网易云音乐", "系统设置"] {
        let mut engine = MicPolicyEngine::new();
        let decision = engine.evaluate(
            &unicode_cfg,
            &MicPolicyInput {
                now_ms: 0,
                active_input_clients: vec![name.to_string()],
                ..MicPolicyInput::default()
            },
        );
        if decision.open_bt_mic || decision.active_reason == MicReason::ExternalApp {
            findings.fail(|| {
                format!(
                    "Unicode-only process {name:?} is in excluded_processes verbatim but opened the mic as {:?}; \
                     normalize_process drops all non-ASCII characters",
                    decision.active_reason
                )
            });
        }
        if !MicPolicyEngine::is_process_excluded(name, &unicode_cfg.excluded_processes) {
            findings.fail(|| {
                format!("is_process_excluded({name:?}, exact exclusion list) returned false for a non-empty Unicode name")
            });
        }
    }

    // 4. Empty / whitespace-only client names are not an identified recording client.
    for blank in ["", "   ", "\t\n"] {
        let mut engine = MicPolicyEngine::new();
        let decision = engine.evaluate(
            &smart_cfg,
            &MicPolicyInput {
                now_ms: 0,
                active_input_clients: vec![blank.to_string()],
                ..MicPolicyInput::default()
            },
        );
        if decision.open_bt_mic {
            findings.fail(|| {
                format!(
                    "BindingAndSmart treated blank client name {blank:?} as an external recording app: {decision:?}"
                )
            });
        }
    }

    // 5. u64::MAX timestamp / u32::MAX tail overflow boundary sequence.
    let max_tail_cfg = MicPolicyConfig {
        mode: MicPolicyMode::BindingAndSmart,
        tail_ms: u32::MAX,
        ..MicPolicyConfig::default()
    };
    let mut engine = MicPolicyEngine::new();
    let d0 = engine.evaluate(
        &max_tail_cfg,
        &MicPolicyInput {
            now_ms: u64::MAX - 100,
            binding_hold_active: true,
            ..MicPolicyInput::default()
        },
    );
    let d1 = engine.evaluate(
        &max_tail_cfg,
        &MicPolicyInput {
            now_ms: u64::MAX - 90,
            ..MicPolicyInput::default()
        },
    );
    let d2 = engine.evaluate(
        &max_tail_cfg,
        &MicPolicyInput {
            now_ms: u64::MAX - 50,
            ..MicPolicyInput::default()
        },
    );
    let d3 = engine.evaluate(
        &max_tail_cfg,
        &MicPolicyInput {
            now_ms: u64::MAX,
            ..MicPolicyInput::default()
        },
    );
    if !d0.open_bt_mic || d0.active_reason != MicReason::BindingHold {
        findings.fail(|| format!("u64::MAX boundary open wrong: {d0:?}"));
    }
    if !d1.open_bt_mic || d1.active_reason != MicReason::Tail || !d2.open_bt_mic || d2.active_reason != MicReason::Tail {
        findings.fail(|| format!("u64::MAX boundary tail wrong: {d1:?} / {d2:?}"));
    }
    if d3.open_bt_mic || d3.active_reason != MicReason::None {
        findings.fail(|| format!("u64::MAX boundary tail did not close at saturation: {d3:?}"));
    }
}

fn mic_policy_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let mut rng = Rng::new(seed);
    let total = cfg.n(1_000_000, 5_000);
    let count = partition(total, cfg.threads, worker);
    let pool = make_process_pool(&mut rng);
    let mut engine = MicPolicyEngine::new();
    let mut oracle = RefMicEngine::new();
    let mut config: Option<MicPolicyConfig> = None;
    let mut input = MicPolicyInput::default();
    let mut last_now = 0u64;
    let mut mode_changes = 0u64;
    let mut tail_ticks = 0u64;
    let mut resets = 0u64;
    let mut max_now_ticks = 0u64;
    let mut process_checks = 0u64;
    let mut comparisons = 0u64;
    let mut max_steps = 0u64;
    let names_for_check = pool.clone();

    if worker == 0 {
        mic_policy_probes(findings);
    }

    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        // Evolve inputs mostly persistently so long demand blocks and tails happen.
        if rng.usize(100) < 15 || iteration == 0 {
            input.binding_hold_active = rng.bool();
            input.binding_toggle_active = rng.bool();
            input.manual_open = rng.bool();
            input.hal_lease_active = rng.bool();
            input.active_input_clients = random_clients(&mut rng, &pool);
        } else {
            if rng.usize(100) < 3 {
                input.binding_hold_active = !input.binding_hold_active;
            }
            if rng.usize(100) < 3 {
                input.binding_toggle_active = !input.binding_toggle_active;
            }
            if rng.usize(100) < 3 {
                input.manual_open = !input.manual_open;
            }
            if rng.usize(100) < 3 {
                input.hal_lease_active = !input.hal_lease_active;
            }
            if rng.usize(100) < 10 {
                input.active_input_clients = random_clients(&mut rng, &pool);
            }
        }
        let previous_cfg = config.take();
        config = Some(mutate_mic_config(&mut rng, &pool, previous_cfg.as_ref()));
        if let Some(previous) = previous_cfg {
            if previous.mode != config.as_ref().unwrap().mode {
                mode_changes += 1;
            }
        }
        // Frequently make the active client list exactly the exclusion list.
        if rng.usize(100) < 8 {
            if let Some(cfg) = config.as_mut() {
                cfg.excluded_processes = input.active_input_clients.clone();
            }
        }
        if rng.usize(100) < 4 {
            if let Some(cfg) = config.as_mut() {
                cfg.allow_external_apps = !cfg.allow_external_apps;
            }
        }
        input.now_ms = generate_mic_now(&mut rng, &mut last_now);
        if input.now_ms == u64::MAX || input.now_ms > u64::MAX - 1_000 {
            max_now_ticks += 1;
        }
        if rng.usize(10_000) == 0 {
            engine.reset();
            oracle.reset();
            resets += 1;
        }
        let cfg_ref = config.as_ref().unwrap();
        let actual = engine.evaluate(cfg_ref, &input);
        let expected = oracle.evaluate(cfg_ref, &input);
        comparisons += 1;
        if actual != expected {
            findings.fail(|| {
                format!(
                    "worker {worker} iteration {iteration} seed {seed:#x}: decision mismatch mode={:?} tail={} now={} input={{hold:{}, toggle:{}, manual:{}, hal:{}, clients:{:?}, excluded:{:?}, allow_ext:{}}} actual={actual:?} expected={expected:?}",
                    cfg_ref.mode,
                    cfg_ref.tail_ms,
                    input.now_ms,
                    input.binding_hold_active,
                    input.binding_toggle_active,
                    input.manual_open,
                    input.hal_lease_active,
                    input.active_input_clients,
                    cfg_ref.excluded_processes,
                    cfg_ref.allow_external_apps,
                )
            });
        }
        if engine.is_open() != actual.open_bt_mic || engine.active_reason() != actual.active_reason {
            findings.fail(|| {
                format!(
                    "worker {worker} iteration {iteration}: engine accessors disagree with decision: is_open={} reason={:?} decision={actual:?}",
                    engine.is_open(),
                    engine.active_reason()
                )
            });
        }
        if actual.pin_default_input != (cfg_ref.auto_switch_default_input && actual.open_bt_mic) {
            findings.fail(|| {
                format!(
                    "worker {worker} iteration {iteration}: pin_default_input={} violates auto_switch({}) && open({})",
                    actual.pin_default_input, cfg_ref.auto_switch_default_input, actual.open_bt_mic
                )
            });
        }
        match actual.active_reason {
            MicReason::None => {
                if actual.open_bt_mic {
                    findings.fail(|| format!("worker {worker} iteration {iteration}: open with reason None"));
                }
            }
            MicReason::Tail => {
                tail_ticks += 1;
                if !actual.open_bt_mic {
                    findings.fail(|| format!("worker {worker} iteration {iteration}: Tail reason while closed"));
                }
            }
            MicReason::BindingHold => {
                if !actual.open_bt_mic || !input.binding_hold_active || cfg_ref.mode == MicPolicyMode::Manual {
                    findings.fail(|| {
                        format!(
                            "worker {worker} iteration {iteration}: BindingHold reason not justified: mode={:?} hold={} decision={actual:?}",
                            cfg_ref.mode, input.binding_hold_active
                        )
                    });
                }
            }
            MicReason::BindingToggle => {
                if !actual.open_bt_mic
                    || !input.binding_toggle_active
                    || input.binding_hold_active
                    || cfg_ref.mode == MicPolicyMode::Manual
                {
                    findings.fail(|| {
                        format!(
                            "worker {worker} iteration {iteration}: BindingToggle reason not justified: mode={:?} toggle={} hold={} decision={actual:?}",
                            cfg_ref.mode, input.binding_toggle_active, input.binding_hold_active
                        )
                    });
                }
            }
            MicReason::Manual => {
                let higher_priority_demand = cfg_ref.mode != MicPolicyMode::Manual
                    && (input.binding_hold_active || input.binding_toggle_active);
                if !actual.open_bt_mic || !input.manual_open || higher_priority_demand {
                    findings.fail(|| {
                        format!(
                            "worker {worker} iteration {iteration}: Manual reason not justified: mode={:?} manual={} hold={} toggle={} decision={actual:?}",
                            cfg_ref.mode, input.manual_open, input.binding_hold_active, input.binding_toggle_active
                        )
                    });
                }
            }
            MicReason::HalLease => {
                if !actual.open_bt_mic
                    || cfg_ref.mode != MicPolicyMode::FollowHal
                    || !input.hal_lease_active
                    || input.binding_hold_active
                    || input.binding_toggle_active
                    || input.manual_open
                {
                    findings.fail(|| {
                        format!(
                            "worker {worker} iteration {iteration}: HalLease reason not justified: mode={:?} hal={} decision={actual:?}",
                            cfg_ref.mode, input.hal_lease_active
                        )
                    });
                }
            }
            MicReason::ExternalApp => {
                if !actual.open_bt_mic
                    || cfg_ref.mode != MicPolicyMode::BindingAndSmart
                    || !cfg_ref.allow_external_apps
                    || !ref_external_demand(cfg_ref, &input)
                    || input.binding_hold_active
                    || input.binding_toggle_active
                    || input.manual_open
                {
                    findings.fail(|| {
                        format!(
                            "worker {worker} iteration {iteration}: ExternalApp reason not justified: mode={:?} allow={} clients={:?} excluded={:?} decision={actual:?}",
                            cfg_ref.mode,
                            cfg_ref.allow_external_apps,
                            input.active_input_clients,
                            cfg_ref.excluded_processes
                        )
                    });
                }
            }
        }
        if cfg_ref.mode == MicPolicyMode::Manual
            && matches!(
                actual.active_reason,
                MicReason::BindingHold | MicReason::BindingToggle | MicReason::HalLease | MicReason::ExternalApp
            )
        {
            findings.fail(|| {
                format!("worker {worker} iteration {iteration}: Manual mode reported forbidden reason {:?}", actual.active_reason)
            });
        }
        if cfg_ref.mode == MicPolicyMode::BindingAndSmart && actual.active_reason == MicReason::HalLease {
            findings.fail(|| format!("worker {worker} iteration {iteration}: BindingAndSmart reported HalLease"));
        }

        // Process name helper fuzz (including Unicode/empty/case-mixed names).
        if iteration % 64 == 0 {
            process_checks += 1;
            let client = if rng.bool() {
                names_for_check[rng.usize(names_for_check.len())].clone()
            } else {
                random_process_raw(&mut rng)
            };
            let mut excluded = Vec::new();
            for _ in 0..rng.usize(5) {
                excluded.push(if rng.bool() {
                    names_for_check[rng.usize(names_for_check.len())].clone()
                } else {
                    random_process_raw(&mut rng)
                });
            }
            if rng.usize(10) == 0 {
                excluded.push(client.clone());
            }
            let actual_norm = MicPolicyEngine::normalize_process(&client);
            let expected_norm = ref_normalize_process(&client);
            if actual_norm != expected_norm {
                findings.fail(|| {
                    format!(
                        "worker {worker} iteration {iteration}: normalize_process({client:?})={actual_norm:?} expected {expected_norm:?}"
                    )
                });
            }
            let actual_excluded = MicPolicyEngine::is_process_excluded(&client, &excluded);
            let expected_excluded = ref_is_process_excluded(&client, &excluded);
            if actual_excluded != expected_excluded {
                findings.fail(|| {
                    format!(
                        "worker {worker} iteration {iteration}: is_process_excluded({client:?}, {excluded:?})={actual_excluded} expected {expected_excluded}"
                    )
                });
            }
        }
        if iteration % 100_000 == 0 {
            max_steps = max_steps.max(iteration as u64);
        }
    }
    max_steps = max_steps.max(count as u64);
    stats.bump("mode_changes", mode_changes);
    stats.bump("tail_ticks", tail_ticks);
    stats.bump("resets", resets);
    stats.bump("u64_max_timestamp_ticks", max_now_ticks);
    stats.bump("process_helper_checks", process_checks);
    stats.bump("oracle_comparisons", comparisons);
    stats.bump("max_steps_per_worker", max_steps);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 6: InputMapper long chaotic sequence fuzz (500,000 frames in heavy mode)
// ---------------------------------------------------------------------------------------

fn pick_key(rng: &mut Rng) -> String {
    match rng.usize(12) {
        0 => "A".to_string(),
        1 => "a".to_string(),
        2 => "B".to_string(),
        3 => "Fn".to_string(),
        4 => "return".to_string(),
        5 => "Space".to_string(),
        6 => "Escape".to_string(),
        7 => "".to_string(),
        8 => "   ".to_string(),
        9 => "f5".to_string(),
        10 => "CustomKey".to_string(),
        _ => format!("K{}", rng.usize(5)),
    }
}

fn pick_modifiers(rng: &mut Rng) -> Vec<String> {
    match rng.usize(10) {
        0 => Vec::new(),
        1 => vec!["cmd".into()],
        2 => vec!["shift".into()],
        3 => vec!["cmd".into(), "shift".into()],
        4 => vec!["CMD".into(), "Shift".into()],
        5 => vec!["option".into()],
        6 => vec!["ctrl".into(), "alt".into()],
        7 => vec!["meta".into(), "control".into(), "fn".into()],
        8 => vec!["".into(), " ".into()],
        _ => vec![format!("m{}", rng.usize(3))],
    }
}

fn pick_mouse_button(rng: &mut Rng) -> MouseButton {
    match rng.usize(5) {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        _ => MouseButton::Forward,
    }
}

fn pick_media_key(rng: &mut Rng) -> MediaKey {
    match rng.usize(6) {
        0 => MediaKey::PlayPause,
        1 => MediaKey::Next,
        2 => MediaKey::Prev,
        3 => MediaKey::VolumeUp,
        4 => MediaKey::VolumeDown,
        _ => MediaKey::Mute,
    }
}

fn random_mapper_action(rng: &mut Rng) -> Action {
    match rng.usize(13) {
        0 | 1 => Action::KeyTap {
            key: pick_key(rng),
            modifiers: pick_modifiers(rng),
        },
        2 | 3 | 4 => Action::KeyHold {
            key: pick_key(rng),
            modifiers: pick_modifiers(rng),
        },
        5 => Action::MouseClick {
            button: pick_mouse_button(rng),
        },
        6 | 7 => Action::MouseHold {
            button: pick_mouse_button(rng),
        },
        8 => Action::Media {
            key: pick_media_key(rng),
        },
        9 => Action::ToggleDesktop,
        10 => Action::ToggleMic,
        11 => Action::AppSwitcher,
        _ => Action::None,
    }
}

fn random_mapper_gesture(rng: &mut Rng) -> GestureKind {
    match rng.usize(10) {
        0..=3 => GestureKind::Tap,
        4..=6 => GestureKind::Hold,
        7..=8 => GestureKind::DoubleTap,
        _ => GestureKind::Chord,
    }
}

fn pick_trigger_threshold(rng: &mut Rng) -> f32 {
    match rng.usize(12) {
        0 => 0.0,
        1 => 0.1,
        2 => 0.35,
        3 => 0.5,
        4 => 0.82,
        5 => 0.9,
        6 => 1.0,
        7 => -0.5,
        8 => 1.5,
        9 => f32::NAN,
        10 => f32::INFINITY,
        _ => rng.unit_range_f32(0.0, 1.0),
    }
}

fn pick_config_f32(rng: &mut Rng) -> f32 {
    match rng.usize(16) {
        0 => 0.0,
        1 => 0.12,
        2 => 0.2,
        3 => 0.5,
        4 => 1.0,
        5 => 2.0,
        6 => 10.0,
        7 => 1200.0,
        8 => -1.0,
        9 => f32::NAN,
        10 => f32::INFINITY,
        11 => f32::NEG_INFINITY,
        12 => f32::MAX,
        13 => f32::MIN,
        14 => f32::MIN_POSITIVE,
        _ => rng.unit_range_f32(-5.0, 50.0),
    }
}

fn generate_mapper_profile(rng: &mut Rng) -> Profile {
    let mut bindings: Vec<Binding> = Vec::new();
    let mut binding_id = 0usize;
    let toggle_input = InputId::ALL[rng.usize(InputId::ALL.len())];
    for input in InputId::ALL {
        let mut gesture = random_mapper_gesture(rng);
        let mut action = random_mapper_action(rng);
        if input == toggle_input {
            // Guarantee at least one simple dedicated desktop toggle in every profile.
            gesture = GestureKind::Tap;
            action = Action::ToggleDesktop;
        }
        let mut binding = Binding::new(input, gesture, action)
            .with_id(format!("gen-{binding_id}-{}-{}", input.as_str(), gesture_name(gesture)));
        binding_id += 1;
        binding.open_mic = rng.usize(4) == 0;
        if rng.usize(4) == 0 {
            binding.haptic = Some(HapticCue::ALL[rng.usize(HapticCue::ALL.len())]);
        }
        if input.is_trigger() {
            binding.trigger_threshold = Some(pick_trigger_threshold(rng));
        } else if rng.usize(8) == 0 {
            // Non-trigger threshold should be ignored, but fuzz it anyway.
            binding.trigger_threshold = Some(pick_trigger_threshold(rng));
        }
        if gesture == GestureKind::Chord {
            let partner = InputId::ALL[rng.usize(InputId::ALL.len())];
            binding.chord_with = Some(partner);
        } else if rng.usize(12) == 0 {
            // Stray chord_with on a non-chord gesture should be ignored.
            binding.chord_with = Some(InputId::ALL[rng.usize(InputId::ALL.len())]);
        }
        bindings.push(binding);
    }
    // Multiple thresholds on L2/R2, competing gestures, and extra chords.
    let thresholds = [0.05f32, 0.1, 0.2, 0.35, 0.5, 0.65, 0.82, 0.9, 1.0];
    for threshold in thresholds {
        let input = if rng.bool() { InputId::L2 } else { InputId::R2 };
        let gesture = match rng.usize(3) {
            0 => GestureKind::Tap,
            1 => GestureKind::Hold,
            _ => GestureKind::DoubleTap,
        };
        let mut binding = Binding::new(input, gesture, random_mapper_action(rng))
            .with_id(format!("gen-multithreshold-{binding_id}"))
            .with_threshold(threshold)
            .with_open_mic(rng.usize(5) == 0);
        if rng.usize(3) == 0 {
            binding.haptic = Some(HapticCue::ALL[rng.usize(HapticCue::ALL.len())]);
        }
        binding_id += 1;
        bindings.push(binding);
    }
    for _ in 0..6 {
        let primary = InputId::ALL[rng.usize(InputId::ALL.len())];
        let partner = InputId::ALL[rng.usize(InputId::ALL.len())];
        let gesture = if rng.usize(4) == 0 { GestureKind::Chord } else { random_mapper_gesture(rng) };
        let mut binding = Binding::new(primary, gesture, random_mapper_action(rng))
            .with_id(format!("gen-extra-{binding_id}"))
            .with_open_mic(rng.usize(3) == 0);
        binding_id += 1;
        if gesture == GestureKind::Chord {
            binding.chord_with = if rng.usize(20) == 0 { None } else { Some(partner) };
            binding.trigger_threshold = if primary.is_trigger() { Some(pick_trigger_threshold(rng)) } else { None };
        }
        if rng.usize(2) == 0 {
            binding.haptic = Some(HapticCue::ALL[rng.usize(HapticCue::ALL.len())]);
        }
        bindings.push(binding);
    }
    // A few same-key conflicting holds to stress reference counts in held_keys.
    for _ in 0..4 {
        let input = InputId::ALL[rng.usize(InputId::ALL.len())];
        let binding = Binding::new(
            input,
            if rng.bool() { GestureKind::Hold } else { GestureKind::Tap },
            Action::KeyHold {
                key: ["A", "a", "B", "Fn"][rng.usize(4)].to_string(),
                modifiers: vec!["cmd".into()],
            },
        )
        .with_id(format!("gen-conflict-{binding_id}"))
        .with_open_mic(rng.usize(4) == 0);
        binding_id += 1;
        bindings.push(binding);
    }
    let stick = StickMouseConfig {
        enabled: rng.usize(6) != 0,
        sensitivity: pick_config_f32(rng),
        deadzone: pick_config_f32(rng),
        acceleration: pick_config_f32(rng),
        scroll_speed: pick_config_f32(rng),
        natural_scroll: rng.bool(),
    };
    let touchpad = TouchpadConfig {
        enabled: rng.usize(6) != 0,
        sensitivity: pick_config_f32(rng),
        split_click: rng.bool(),
    };
    Profile {
        left_trigger: random_trigger_effect(rng),
        right_trigger: random_trigger_effect(rng),
        stick_mouse: stick,
        touchpad,
        bindings,
    }
}

fn gesture_name(gesture: GestureKind) -> &'static str {
    match gesture {
        GestureKind::Tap => "tap",
        GestureKind::Hold => "hold",
        GestureKind::DoubleTap => "double_tap",
        GestureKind::Chord => "chord",
    }
}

fn make_mapper_profiles(rng: &mut Rng) -> Vec<Profile> {
    let mut profiles = vec![default_profile()];
    for _ in 0..6 {
        profiles.push(generate_mapper_profile(rng));
    }
    profiles
}

fn evolve_trigger_value(rng: &mut Rng, value: f32) -> f32 {
    match rng.usize(16) {
        0 => nasty_trigger_value(rng) as f32,
        1 => 0.0,
        2 => 1.0,
        3 => 0.34,
        4 => 0.35,
        5 => 0.36,
        6 => 0.82,
        7 => 0.89,
        8 => 0.9,
        9 => f32::NAN,
        10 => f32::INFINITY,
        _ => {
            if value.is_finite() {
                (value + rng.unit_range_f32(-0.12, 0.12)).clamp(0.0, 1.0)
            } else {
                rng.unit_f32()
            }
        }
    }
}

fn evolve_stick(rng: &mut Rng, value: f64) -> f64 {
    match rng.usize(24) {
        0 => nasty_stick_value(rng),
        1 => 0.0,
        2 => 1.0,
        3 => -1.0,
        4 => rng.unit_f64() * 2.0 - 1.0,
        _ => {
            if value.is_finite() {
                (value + rng.unit_f64() * 0.3 - 0.15).clamp(-1.5, 1.5)
            } else {
                rng.unit_f64() * 2.0 - 1.0
            }
        }
    }
}

fn evolve_input_state(rng: &mut Rng, input: &mut InputState) {
    if rng.usize(100) == 0 {
        *input = random_input_state_chaos(rng);
        return;
    }
    let mut bits = input.buttons.bits();
    for bit in 0..23u32 {
        if rng.usize(26) == 0 {
            bits ^= 1 << bit;
        }
    }
    if rng.usize(200) == 0 {
        bits = rng.next_u32();
    }
    input.buttons = Buttons::from_bits(bits);
    input.l2 = evolve_trigger_value(rng, input.l2 as f32) as f64;
    input.r2 = evolve_trigger_value(rng, input.r2 as f32) as f64;
    input.left_x = evolve_stick(rng, input.left_x);
    input.left_y = evolve_stick(rng, input.left_y);
    input.right_x = evolve_stick(rng, input.right_x);
    input.right_y = evolve_stick(rng, input.right_y);
    // Touchpad: generate taps, drags, second-finger cancels and contact-id changes.
    match rng.usize(100) {
        0 => {
            input.touch = random_input_state_chaos(rng).touch;
        }
        1..=10 => {
            if input.touch[0].active {
                if rng.usize(3) == 0 {
                    input.touch[0].x = (input.touch[0].x as i32 + rng.usize(60) as i32 - 30).clamp(0, 1919) as u16;
                    input.touch[0].y = (input.touch[0].y as i32 + rng.usize(60) as i32 - 30).clamp(0, 1079) as u16;
                } else {
                    input.touch[0].active = false;
                    input.touch[1].active = false;
                }
            } else {
                input.touch[0] = TouchPoint {
                    active: true,
                    id: rng.byte(),
                    x: rng.usize(1920) as u16,
                    y: rng.usize(1080) as u16,
                };
                input.touch[1].active = rng.usize(10) == 0;
            }
        }
        11 => {
            input.touch[1].active = !input.touch[1].active;
        }
        _ => {
            if input.touch[0].active && rng.usize(5) == 0 {
                input.touch[0].id = rng.byte();
            }
        }
    }
}

fn random_dt(rng: &mut Rng) -> f32 {
    match rng.usize(20) {
        0 => 0.0,
        1 => -0.0,
        2 => -0.016,
        3 => -1.0,
        4 => f32::NAN,
        5 => f32::INFINITY,
        6 => f32::NEG_INFINITY,
        7 => f32::MAX,
        8 => f32::MIN,
        9 => 1e-9,
        10 => 0.001,
        11 => 0.004,
        12 => 0.008,
        13 => 0.016,
        14 => 0.033,
        15 => 0.1,
        16 => 0.35,
        17 => 0.5,
        18 => 1.0,
        _ => rng.unit_range_f32(0.0, 0.08),
    }
}

#[derive(Default)]
struct BalanceTracker {
    keys: HashMap<(String, Vec<String>), i64>,
    mouse: HashMap<MouseButton, i64>,
}

impl BalanceTracker {
    fn apply(&mut self, events: &[MapperEvent]) -> Result<(), String> {
        for event in events {
            match event {
                MapperEvent::KeyDown { key, modifiers } => {
                    *self.keys.entry((key.clone(), modifiers.clone())).or_insert(0) += 1;
                }
                MapperEvent::KeyUp { key, modifiers } => {
                    let combo = (key.clone(), modifiers.clone());
                    match self.keys.get_mut(&combo) {
                        Some(count) if *count > 0 => {
                            *count -= 1;
                            if *count == 0 {
                                self.keys.remove(&combo);
                            }
                        }
                        _ => {
                            return Err(format!(
                                "KeyUp without outstanding KeyDown: key={key:?} modifiers={modifiers:?}"
                            ));
                        }
                    }
                }
                MapperEvent::MouseDown { button } => {
                    *self.mouse.entry(*button).or_insert(0) += 1;
                }
                MapperEvent::MouseUp { button } => match self.mouse.get_mut(button) {
                    Some(count) if *count > 0 => {
                        *count -= 1;
                        if *count == 0 {
                            self.mouse.remove(button);
                        }
                    }
                    _ => {
                        return Err(format!("MouseUp without outstanding MouseDown: {button:?}"));
                    }
                },
                _ => {}
            }
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.keys.is_empty() && self.mouse.is_empty()
    }

    fn outstanding(&self) -> usize {
        self.keys.values().filter(|count| **count > 0).count()
            + self.mouse.values().filter(|count| **count > 0).count()
    }
}

/// Count `Cmd` key events separately so the application switcher's `⌘` is explicitly proven
/// balanced (every `KeyDown("Cmd")` has a matching `KeyUp("Cmd")`) across all profiles.
fn count_cmd_events(events: &[MapperEvent], downs: &mut u64, ups: &mut u64) {
    for event in events {
        match event {
            MapperEvent::KeyDown { key, .. } if key == "Cmd" => *downs += 1,
            MapperEvent::KeyUp { key, .. } if key == "Cmd" => *ups += 1,
            _ => {}
        }
    }
}

fn mapper_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let total = cfg.n(500_000, 3_000);
    let count = partition(total, cfg.threads, worker);
    let mut rng = Rng::new(seed);
    let profiles = make_mapper_profiles(&mut rng);
    let mut mapper = InputMapper::new();
    let mut input = InputState::default();
    let mut tracker = BalanceTracker::default();
    let mut profile_index = 0usize;
    let mut frames = 0u64;
    let mut loop_frames = 0u64;
    let mut key_downs = 0u64;
    let mut key_ups = 0u64;
    let mut cmd_downs = 0u64;
    let mut cmd_ups = 0u64;
    let mut mouse_downs = 0u64;
    let mut mouse_ups = 0u64;
    let mut events_total = 0u64;
    let mut profile_switches = 0u64;
    let mut release_probes = 0u64;
    let mut disable_probes = 0u64;
    let mut desktop_toggles = 0u64;
    let mut rest_frames = 0u64;
    let mut disabled_ticks = 0u64;
    let mut max_disabled_streak = 0u64;
    let mut disabled_streak = 0u64;

    for frame_index in 0..count {
        if findings.panicked() {
            break;
        }
        // Random hot profile switch.
        if rng.usize(90) == 0 {
            let step = 1 + rng.usize(profiles.len().saturating_sub(1).max(1));
            profile_index = (profile_index + step) % profiles.len();
            profile_switches += 1;
        }
        let profile = &profiles[profile_index];
        let rest_frame = rng.usize(36) == 0;
        if rest_frame {
            input = InputState::default();
            rest_frames += 1;
        } else {
            evolve_input_state(&mut rng, &mut input);
        }
        let dt = random_dt(&mut rng);
        let output = mapper.update(&input, profile, dt);
        frames += 1;
        loop_frames += 1;
        events_total += output.events.len() as u64;
        count_cmd_events(&output.events, &mut cmd_downs, &mut cmd_ups);
        for event in &output.events {
            match event {
                MapperEvent::KeyDown { .. } => key_downs += 1,
                MapperEvent::KeyUp { .. } => key_ups += 1,
                MapperEvent::MouseDown { .. } => mouse_downs += 1,
                MapperEvent::MouseUp { .. } => mouse_ups += 1,
                MapperEvent::ToggleDesktop => desktop_toggles += 1,
                _ => {}
            }
        }
        if let Err(message) = tracker.apply(&output.events) {
            findings.fail(|| {
                format!(
                    "worker {worker} frame {frame_index} seed {seed:#x}: event balance error: {message}"
                )
            });
        }
        if !output.desktop_enabled && !tracker.is_empty() {
            findings.fail(|| {
                format!(
                    "worker {worker} frame {frame_index} seed {seed:#x}: desktop_disabled=false but {} held outputs outstanding",
                    tracker.outstanding()
                )
            });
        }
        if !output.desktop_enabled && (output.binding_mic_hold || output.binding_mic_toggle) {
            findings.fail(|| {
                format!(
                    "worker {worker} frame {frame_index} seed {seed:#x}: desktop disabled yet mic flags hold={} toggle={}",
                    output.binding_mic_hold, output.binding_mic_toggle
                )
            });
        }
        if rest_frame {
            if !tracker.is_empty() {
                findings.fail(|| {
                    format!(
                        "worker {worker} rest frame {frame_index} seed {seed:#x}: {} held outputs remain after all inputs released",
                        tracker.outstanding()
                    )
                });
            }
            if output.binding_mic_hold {
                findings.fail(|| {
                    format!("worker {worker} rest frame {frame_index}: binding_mic_hold still true after release frame")
                });
            }
        }
        if output.desktop_enabled {
            if disabled_streak > 0 {
                max_disabled_streak = max_disabled_streak.max(disabled_streak);
                disabled_streak = 0;
            }
        } else {
            disabled_streak += 1;
            disabled_ticks += 1;
            if rng.usize(80) == 0 {
                let events = mapper.set_desktop_enabled(true);
                if !events.is_empty() {
                    findings.fail(|| format!("worker {worker}: set_desktop_enabled(true) returned events"));
                }
                disabled_streak = 0;
            }
        }

        // release_all() checkpoint: all outs must balance, mic latches must clear immediately.
        if rng.usize(700) == 0 {
            release_probes += 1;
            let released = mapper.release_all();
            tracker.apply(&released).unwrap_or_else(|message| {
                findings.fail(|| format!("worker {worker} frame {frame_index}: release_all events invalid: {message}"));
            });
            for event in &released {
                match event {
                    MapperEvent::KeyUp { .. } => key_ups += 1,
                    MapperEvent::MouseUp { .. } => mouse_ups += 1,
                    _ => {}
                }
            }
            count_cmd_events(&released, &mut cmd_downs, &mut cmd_ups);
            events_total += released.len() as u64;
            if !tracker.is_empty() {
                findings.fail(|| {
                    format!(
                        "worker {worker} frame {frame_index} seed {seed:#x}: release_all left {} KeyDown/MouseDown unbalanced",
                        tracker.outstanding()
                    )
                });
            }
            let rest = InputState::default();
            let probe = mapper.update(&rest, profile, 0.0);
            frames += 1;
            events_total += probe.events.len() as u64;
            if let Err(message) = tracker.apply(&probe.events) {
                findings.fail(|| format!("worker {worker} release_all probe events invalid: {message}"));
            }
            if !probe.events.is_empty() {
                findings.fail(|| {
                    format!(
                        "worker {worker} frame {frame_index}: neutral frame after release_all emitted events {:?}",
                        probe.events
                    )
                });
            }
            if !tracker.is_empty() {
                findings.fail(|| {
                    format!(
                        "worker {worker} frame {frame_index}: neutral frame after release_all left {} outstanding",
                        tracker.outstanding()
                    )
                });
            }
            if probe.binding_mic_hold || probe.binding_mic_toggle {
                findings.fail(|| {
                    format!(
                        "worker {worker} frame {frame_index} seed {seed:#x}: after release_all + neutral tick mic flags hold={} toggle={} (must be false)",
                        probe.binding_mic_hold, probe.binding_mic_toggle
                    )
                });
            }
            input = InputState::default();
        }

        // set_desktop_enabled(false) checkpoint, then immediately restore for coverage.
        if rng.usize(900) == 0 && mapper.desktop_enabled() {
            disable_probes += 1;
            let released = mapper.set_desktop_enabled(false);
            for event in &released {
                match event {
                    MapperEvent::KeyUp { .. } => key_ups += 1,
                    MapperEvent::MouseUp { .. } => mouse_ups += 1,
                    _ => {}
                }
            }
            count_cmd_events(&released, &mut cmd_downs, &mut cmd_ups);
            events_total += released.len() as u64;
            if let Err(message) = tracker.apply(&released) {
                findings.fail(|| format!("worker {worker} frame {frame_index}: set_desktop_enabled(false) events invalid: {message}"));
            }
            if !tracker.is_empty() {
                findings.fail(|| {
                    format!(
                        "worker {worker} frame {frame_index} seed {seed:#x}: set_desktop_enabled(false) left {} KeyDown/MouseDown unbalanced",
                        tracker.outstanding()
                    )
                });
            }
            let rest = InputState::default();
            let probe = mapper.update(&rest, profile, 0.0);
            frames += 1;
            events_total += probe.events.len() as u64;
            if let Err(message) = tracker.apply(&probe.events) {
                findings.fail(|| format!("worker {worker} disable probe events invalid: {message}"));
            }
            if !probe.events.is_empty() || probe.desktop_enabled || probe.binding_mic_hold || probe.binding_mic_toggle {
                findings.fail(|| {
                    format!(
                        "worker {worker} frame {frame_index} seed {seed:#x}: paused neutral tick after set_desktop_enabled(false): events={:?} desktop={} hold={} toggle={}",
                        probe.events, probe.desktop_enabled, probe.binding_mic_hold, probe.binding_mic_toggle
                    )
                });
            }
            if !tracker.is_empty() {
                findings.fail(|| {
                    format!(
                        "worker {worker} frame {frame_index}: paused neutral tick left {} outstanding",
                        tracker.outstanding()
                    )
                });
            }
            let reenable = mapper.set_desktop_enabled(true);
            if !reenable.is_empty() {
                findings.fail(|| format!("worker {worker}: set_desktop_enabled(true) returned events"));
            }
            input = InputState::default();
        }
    }
    max_disabled_streak = max_disabled_streak.max(disabled_streak);

    // Final checkpoint: release_all must leave nothing outstanding and clear both mic flags.
    let released = mapper.release_all();
    count_cmd_events(&released, &mut cmd_downs, &mut cmd_ups);
    for event in &released {
        match event {
            MapperEvent::KeyUp { .. } => key_ups += 1,
            MapperEvent::MouseUp { .. } => mouse_ups += 1,
            _ => {}
        }
    }
    events_total += released.len() as u64;
    if let Err(message) = tracker.apply(&released) {
        findings.fail(|| format!("worker {worker} final release_all events invalid: {message}"));
    }
    if !tracker.is_empty() {
        findings.fail(|| {
            format!(
                "worker {worker} seed {seed:#x}: final release_all left {} outstanding (out of {} frames)",
                tracker.outstanding(),
                frames
            )
        });
    }
    let final_profile = &profiles[profile_index];
    let final_probe = mapper.update(&InputState::default(), final_profile, 0.0);
    frames += 1;
    if let Err(message) = tracker.apply(&final_probe.events) {
        findings.fail(|| format!("worker {worker} final neutral tick events invalid: {message}"));
    }
    if !final_probe.events.is_empty() || final_probe.binding_mic_hold || final_probe.binding_mic_toggle {
        findings.fail(|| {
            format!(
                "worker {worker} seed {seed:#x}: after final release_all neutral tick events={:?} hold={} toggle={}",
                final_probe.events, final_probe.binding_mic_hold, final_probe.binding_mic_toggle
            )
        });
    }
    if !tracker.is_empty() {
        findings.fail(|| {
            format!(
                "worker {worker} seed {seed:#x}: final neutral tick left {} outstanding",
                tracker.outstanding()
            )
        });
    }
    if key_downs != key_ups || mouse_downs != mouse_ups {
        findings.fail(|| {
            format!(
                "worker {worker} seed {seed:#x}: final event totals unbalanced: keys {key_downs} Down / {key_ups} Up, mouse {mouse_downs} Down / {mouse_ups} Up"
            )
        });
    }
    if cmd_downs != cmd_ups {
        findings.fail(|| {
            format!(
                "worker {worker} seed {seed:#x}: Cmd events unbalanced (app switcher leaked ⌘): {cmd_downs} Down / {cmd_ups} Up"
            )
        });
    }

    stats.iterations = frames;
    stats.bump("cmd_downs", cmd_downs);
    stats.bump("cmd_ups", cmd_ups);
    stats.bump("loop_frames", loop_frames);
    stats.bump("profile_switches", profile_switches);
    stats.bump("rest_frames", rest_frames);
    stats.bump("release_all_probes", release_probes);
    stats.bump("desktop_disable_probes", disable_probes);
    stats.bump("desktop_toggle_events", desktop_toggles);
    stats.bump("key_downs", key_downs);
    stats.bump("key_ups", key_ups);
    stats.bump("mouse_downs", mouse_downs);
    stats.bump("mouse_ups", mouse_ups);
    stats.bump("events_total", events_total);
    stats.bump("disabled_ticks", disabled_ticks);
    stats.bump("max_disabled_streak", max_disabled_streak);
    stats
}

// ---------------------------------------------------------------------------------------
// Category 7: config deserialization fuzz
// ---------------------------------------------------------------------------------------

fn json_snippet(text: &str) -> String {
    let mut out: String = text.chars().take(140).collect();
    if text.chars().count() > 140 {
        out.push_str("…");
    }
    let escaped = out
        .chars()
        .flat_map(|c| {
            if c.is_control() {
                c.escape_default().collect::<Vec<char>>()
            } else {
                vec![c]
            }
        })
        .collect();
    escaped
}

fn parse_prefs_caught(
    findings: &Findings,
    text: &str,
    context: &str,
) -> Option<Result<Preferences, ConfigError>> {
    match catch_unwind(AssertUnwindSafe(|| Preferences::from_json_str(text))) {
        Ok(result) => Some(result),
        Err(payload) => {
            findings.stop.store(true, Ordering::Relaxed);
            findings.fail(|| {
                format!(
                    "{context}: Preferences::from_json_str panicked on {:?}: {}",
                    json_snippet(text),
                    panic_payload(payload)
                )
            });
            None
        }
    }
}

fn parse_profiles_caught(
    findings: &Findings,
    text: &str,
    context: &str,
) -> Option<Result<ProfilesConfig, ConfigError>> {
    match catch_unwind(AssertUnwindSafe(|| ProfilesConfig::from_json_str(text))) {
        Ok(result) => Some(result),
        Err(payload) => {
            findings.stop.store(true, Ordering::Relaxed);
            findings.fail(|| {
                format!(
                    "{context}: ProfilesConfig::from_json_str panicked on {:?}: {}",
                    json_snippet(text),
                    panic_payload(payload)
                )
            });
            None
        }
    }
}

fn random_language_string(rng: &mut Rng) -> String {
    match rng.usize(12) {
        0 => "system".into(),
        1 => "en".into(),
        2 => "zh-Hans".into(),
        3 => "zh_CN".into(),
        4 => "EN-us".into(),
        5 => "fr-FR".into(),
        6 => "".into(),
        7 => "  ".into(),
        8 => "中文".into(),
        9 => "x".repeat(rng.usize(120)),
        10 => {
            let mut s = String::new();
            for _ in 0..rng.usize(20) {
                s.push(['a', 'Z', '-', '_', ' ', '中', '\t', '\0'][rng.usize(8)]);
            }
            s
        }
        _ => ["auto", "default", "chinese", "english", "zh", "zh-cn", "en-gb"][rng.usize(7)].to_string(),
    }
}

fn random_unicode_text(rng: &mut Rng, max_len: usize) -> String {
    const CHARS: [char; 38] = [
        'a', 'b', 'Z', '0', '9', ' ', '\t', '\n', '\r', '"', '\\', '/', '{', '}', '[', ']', ':', ',', '.', '-', '+',
        'e', 'E', 't', 'r', 'u', 'f', 'n', 'l', 's', '中', '文', '微', '信', 'é', 'ß', '\u{0}', '\u{1f}',
    ];
    let len = rng.usize(max_len + 1);
    (0..len).map(|_| CHARS[rng.usize(CHARS.len())]).collect()
}

fn mutate_json_text(rng: &mut Rng, base: &str) -> String {
    const INSERTIONS: [&str; 24] = [
        "{", "}", "[", "]", "\"", ":", ",", "null", "true", "false", "NaN", "Infinity", "-Infinity", "\\", "\\u",
        "\\ud800", "\"", "0", "-", "1e999", " ", "\n", "\u{0}", "中",
    ];
    let mut chars: Vec<char> = base.chars().collect();
    let rounds = 1 + rng.usize(4);
    for _ in 0..rounds {
        if chars.is_empty() {
            chars.extend("{}".chars());
        }
        match rng.usize(8) {
            0 => {
                let at = rng.usize(chars.len());
                chars.truncate(at);
            }
            1 => {
                let at = rng.usize(chars.len() + 1);
                let text = INSERTIONS[rng.usize(INSERTIONS.len())];
                for ch in text.chars().rev() {
                    chars.insert(at, ch);
                }
            }
            2 => {
                let at = rng.usize(chars.len());
                chars[at] = random_unicode_text(rng, 1).chars().next().unwrap_or('x');
            }
            3 => {
                let start = rng.usize(chars.len());
                let end = start + rng.usize(chars.len() - start + 1);
                chars.drain(start..end);
            }
            4 => {
                let start = rng.usize(chars.len());
                let end = start + rng.usize(chars.len() - start + 1);
                let copy: Vec<char> = chars[start..end].to_vec();
                let at = rng.usize(chars.len() + 1);
                for (offset, ch) in copy.into_iter().enumerate() {
                    chars.insert(at + offset, ch);
                }
            }
            5 => {
                let at = rng.usize(chars.len() + 1);
                let len = rng.usize(8);
                for (offset, ch) in random_unicode_text(rng, len).chars().enumerate() {
                    chars.insert(at + offset, ch);
                }
            }
            6 => {
                chars.truncate(chars.len() / 2);
            }
            _ => {
                let at = rng.usize(chars.len());
                chars[at] = ['{', '}', '[', ']', '"', ':', ',', '\\'][rng.usize(8)];
            }
        }
    }
    chars.into_iter().collect()
}

fn random_json_value(rng: &mut Rng, depth: usize) -> serde_json::Value {
    use serde_json::{Number, Value};
    if depth == 0 {
        return match rng.usize(8) {
            0 => Value::Null,
            1 => Value::Bool(rng.bool()),
            2 => Value::Number(Number::from(rng.next_u64() as i64)),
            3 => Value::Number(Number::from(rng.usize(100_000) as u64)),
            4 => Value::Number(Number::from_f64(rng.unit_range_f32(-1e6, 1e6) as f64).unwrap_or(Number::from(0))),
            5 => Value::String(random_unicode_text(rng, 24)),
            6 => Value::String(random_language_string(rng)),
            _ => Value::String(random_process_raw(rng)),
        };
    }
    match rng.usize(8) {
        0 | 1 | 2 => random_json_value(rng, 0),
        3..=5 => {
            let len = rng.usize(4);
            Value::Array((0..len).map(|_| random_json_value(rng, depth - 1)).collect())
        }
        _ => {
            let len = rng.usize(4);
            let mut map = serde_json::Map::new();
            for _ in 0..len {
                let key = [
                    "language".to_string(),
                    "mic_policy".to_string(),
                    "light".to_string(),
                    "haptic_gain".to_string(),
                    "global".to_string(),
                    "apps".to_string(),
                    "bindings".to_string(),
                    "input".to_string(),
                    "gesture".to_string(),
                    "action".to_string(),
                    "trigger_threshold".to_string(),
                    "excluded_processes".to_string(),
                    "tail_ms".to_string(),
                    random_unicode_text(rng, 8),
                ][rng.usize(14)]
                .clone();
                map.insert(key, random_json_value(rng, depth - 1));
            }
            Value::Object(map)
        }
    }
}

fn safe_profile(rng: &mut Rng) -> Profile {
    let mut profile = default_profile();
    profile.left_trigger = random_trigger_effect(rng);
    profile.right_trigger = random_trigger_effect(rng);
    profile.stick_mouse = StickMouseConfig {
        enabled: rng.bool(),
        sensitivity: [0.0f32, 0.5, 1.0, 12.0, 1200.0, 100_000.0, f32::MAX][rng.usize(7)],
        deadzone: [0.0f32, 0.12, 0.5, 0.95, f32::MIN_POSITIVE][rng.usize(5)],
        acceleration: [0.1f32, 1.0, 1.8, 8.0, 1e6][rng.usize(5)],
        scroll_speed: [0.0f32, 1.0, 12.0, 1e5][rng.usize(4)],
        natural_scroll: rng.bool(),
    };
    profile.touchpad = TouchpadConfig {
        enabled: rng.bool(),
        sensitivity: [0.0f32, 0.5, 1.0, 2.0, 1e4][rng.usize(5)],
        split_click: rng.bool(),
    };
    profile.bindings.clear();
    let binding_count = rng.usize(12);
    for index in 0..binding_count {
        let mut gesture = random_mapper_gesture(rng);
        let input = InputId::ALL[rng.usize(InputId::ALL.len())];
        let partner = InputId::ALL[rng.usize(InputId::ALL.len())];
        let mut action = random_mapper_action(rng);
        if let Action::KeyTap { key, .. } | Action::KeyHold { key, .. } = &mut action {
            *key = random_unicode_text(rng, 12);
        }
        let mut binding = Binding::new(input, gesture, action)
            .with_id(format!("cfg-{index}-{}", random_unicode_text(rng, 6)));
        binding.open_mic = rng.bool();
        binding.haptic = if rng.bool() { Some(HapticCue::ALL[rng.usize(HapticCue::ALL.len())]) } else { None };
        binding.trigger_threshold = Some(pick_safe_threshold(rng));
        binding.chord_with = if gesture == GestureKind::Chord {
            Some(partner)
        } else if rng.usize(8) == 0 {
            // Preserve the invariant: chord_with only on chord gestures for valid round-trips,
            // or keep a stray value; serde round-trips either way.
            Some(partner)
        } else {
            None
        };
        if gesture == GestureKind::Chord && binding.chord_with.is_none() {
            gesture = GestureKind::Tap;
            binding.gesture = gesture;
        }
        profile.bindings.push(binding);
    }
    profile
}

fn pick_safe_threshold(rng: &mut Rng) -> f32 {
    match rng.usize(10) {
        0 => 0.0,
        1 => 0.05,
        2 => 0.35,
        3 => 0.5,
        4 => 0.9,
        5 => 1.0,
        6 => -1.0,
        7 => 2.0,
        8 => f32::MAX,
        _ => rng.unit_range_f32(0.0, 1.0),
    }
}

fn safe_preferences(rng: &mut Rng) -> Preferences {
    Preferences {
        language: match rng.usize(5) {
            0 => Language::System,
            1 => Language::En,
            2 => Language::ZhHans,
            3 => Language::parse_lossy(&random_language_string(rng)),
            _ => Language::System,
        },
        launch_at_login: rng.bool(),
        minimize_to_tray: rng.bool(),
        mic_policy: MicPolicyConfig {
            mode: random_mic_mode(rng),
            tail_ms: random_tail_ms(rng),
            allow_external_apps: rng.bool(),
            auto_switch_default_input: rng.bool(),
            excluded_processes: (0..rng.usize(6))
                .map(|_| {
                    if rng.bool() {
                        random_process_raw(rng)
                    } else {
                        random_unicode_text(rng, 20)
                    }
                })
                .collect(),
        },
        haptic_enabled: rng.bool(),
        haptic_gain: [0.0f32, 0.25, 1.0, 2.0, 100.0, f32::MAX, f32::MIN, f32::MIN_POSITIVE]
            [rng.usize(8)],
        cursor_boost_enabled: rng.bool(),
        cursor_boost_scale: [0.0f32, 1.0, 1.5, 2.0, 3.0, 4.0, 10.0, f32::MAX][rng.usize(8)],
        bt_speaker_enabled: rng.bool(),
        idle_power_off_enabled: rng.bool(),
        idle_power_off_minutes: [0u32, 1, 10, 60, 240, 241, u32::MAX][rng.usize(7)],
        light: LightConfig {
            enabled: rng.bool(),
            idle_color: [rng.byte(), rng.byte(), rng.byte()],
            voice_color: [rng.byte(), rng.byte(), rng.byte()],
            paused_color: [rng.byte(), rng.byte(), rng.byte()],
            voice_reactive: rng.bool(),
            breathe: rng.bool(),
            player_leds: rng.bool(),
            mic_led_sync: rng.bool(),
            low_battery_percent: rng.byte(),
        },
    }
}

fn safe_profiles(rng: &mut Rng) -> ProfilesConfig {
    let mut profiles = ProfilesConfig {
        global: safe_profile(rng),
        apps: Vec::new(),
    };
    for _ in 0..rng.usize(4) {
        profiles.apps.push(AppProfile {
            bundle_id: random_unicode_text(rng, 24),
            name: random_unicode_text(rng, 24),
            passthrough: rng.bool(),
            override_profile: if rng.bool() { Some(safe_profile(rng)) } else { None },
        });
    }
    profiles
}

fn deep_json_text(rng: &mut Rng, depth: usize) -> String {
    let open = match rng.usize(5) {
        0 => "[",
        1 => "{\"x\":",
        2 => "{\"global\":{\"bindings\":[",
        3 => "{\"light\":{\"idle_color\":[",
        _ => "{\"a\":",
    };
    match open {
        "[" => format!("{}{}0{}", "[".repeat(depth), "", "]".repeat(depth)),
        "{\"x\":" => format!("{}{}0{}", "{\"x\":".repeat(depth), "", "}".repeat(depth)),
        "{\"a\":" => format!("{}{}0{}", "{\"a\":".repeat(depth), "", "}".repeat(depth)),
        "{\"global\":{\"bindings\":[" => {
            format!("{{\"global\":{{\"bindings\":[{}0{}]", "[".repeat(depth), "]".repeat(depth))
        }
        _ => format!(
            "{{\"light\":{{\"idle_color\":[{}0{}]}}}}",
            "[".repeat(depth),
            "]".repeat(depth)
        ),
    }
}

fn config_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> Stats {
    let mut stats = Stats::default();
    let mut rng = Rng::new(seed);
    let total = cfg.n(150_000, 2_000);
    let count = partition(total, cfg.threads, worker);
    let default_prefs_text = default_preferences().to_json_string().unwrap();
    let default_profiles_text = default_profiles().to_json_string().unwrap();
    let mut language_cases = 0u64;
    let mut deep_cases = 0u64;
    let mut roundtrips = 0u64;
    let mut type_cases = 0u64;
    let mut malformed_cases = 0u64;
    let mut non_string_language_cases = 0u64;
    let mut non_string_language_rejected = 0u64;

    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        stats.iterations += 1;
        let case_kind = rng.usize(100);
        if case_kind < 28 {
            // Language-only partial JSON must always be accepted (strings, unknown strings, null).
            language_cases += 1;
            let value = if rng.usize(10) == 0 {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(random_language_string(&mut rng))
            };
            let expected = match &value {
                serde_json::Value::String(text) => Language::parse_lossy(text),
                _ => Language::System,
            };
            let partial = if rng.usize(2) == 0 {
                serde_json::json!({"language": value})
            } else {
                serde_json::json!({
                    "language": value,
                    "unknown_future_field": {"nested": [1, 2, 3]},
                })
            };
            let text = partial.to_string();
            if let Some(result) = parse_prefs_caught(findings, &text, &format!("language-case {iteration} seed {seed:#x}")) {
                match result {
                    Ok(prefs) => {
                        if prefs.language != expected {
                            findings.fail(|| {
                                format!(
                                    "worker {worker} iter {iteration}: language-only JSON {text} parsed as {:?}, expected {expected:?}",
                                    prefs.language
                                )
                            });
                        }
                        let base = default_preferences();
                        if prefs.mic_policy != base.mic_policy
                            || prefs.light != base.light
                            || prefs.haptic_gain != base.haptic_gain
                            || prefs.launch_at_login != base.launch_at_login
                            || prefs.minimize_to_tray != base.minimize_to_tray
                            || prefs.haptic_enabled != base.haptic_enabled
                            || prefs.bt_speaker_enabled != base.bt_speaker_enabled
                        {
                            findings.fail(|| {
                                format!("worker {worker} iter {iteration}: language-only partial JSON did not default other fields")
                            });
                        }
                    }
                    Err(error) => {
                        findings.fail(|| {
                            format!(
                                "worker {worker} iter {iteration} seed {seed:#x}: language-only partial JSON {text:?} was rejected: {error}"
                            )
                        });
                    }
                }
            }
            // Also modify a full default preferences document's language only.
            if rng.usize(3) == 0 {
                let mut full = serde_json::to_value(default_preferences()).unwrap();
                full["language"] = serde_json::Value::String(random_language_string(&mut rng));
                let expected = Language::parse_lossy(full["language"].as_str().unwrap());
                let text = full.to_string();
                if let Some(Ok(parsed)) = parse_prefs_caught(findings, &text, "full-language-change") {
                    if parsed.language != expected {
                        findings.fail(|| {
                            format!("full preferences language change parsed as {:?}, expected {expected:?}", parsed.language)
                        });
                    }
                    let mut expected_full = default_preferences();
                    expected_full.language = expected;
                    if parsed != expected_full {
                        findings.fail(|| format!("full preferences with only language changed altered other fields"));
                    }
                }
                language_cases += 1;
            }
            continue;
        }
        if case_kind < 32 {
            // Diagnostic (non-failing): language field carrying a non-string JSON type. The
            // task's first clause only requires no panic for type mismatches; record whether
            // Preferences rejects the document so the report can distinguish tolerance gaps.
            non_string_language_cases += 1;
            let value = match rng.usize(5) {
                0 => serde_json::Value::Bool(rng.bool()),
                1 => serde_json::Value::Number(serde_json::Number::from(rng.usize(1000) as u64)),
                2 => serde_json::json!([1, 2, 3]),
                3 => serde_json::json!({"lang": "en"}),
                _ => serde_json::Value::Number(serde_json::Number::from_f64(1.5).unwrap()),
            };
            let text = serde_json::json!({"language": value}).to_string();
            if let Some(result) = parse_prefs_caught(findings, &text, &format!("non-string-language iter {iteration}")) {
                match result {
                    Ok(prefs) => {
                        if prefs.language != Language::System {
                            findings.fail(|| {
                                format!("non-string language {text} accepted as {:?}, expected fallback System", prefs.language)
                            });
                        }
                    }
                    Err(_) => non_string_language_rejected += 1,
                }
            }
            continue;
        }
        if case_kind < 45 {
            // Deep nesting inside known and unknown fields must never panic or overflow the stack.
            deep_cases += 1;
            let depth = match rng.usize(12) {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 8,
                4 => 64,
                5 => 127,
                6 => 128,
                7 => 129,
                8 => 256,
                9 => 1_000,
                10 => 5_000,
                _ => 20_000,
            };
            let text = deep_json_text(&mut rng, depth);
            let _ = parse_prefs_caught(findings, &text, &format!("deep-prefs depth={depth} iter {iteration}"));
            let _ = parse_profiles_caught(findings, &text, &format!("deep-profiles depth={depth} iter {iteration}"));
            continue;
        }
        if case_kind < 62 {
            // Random type-mismatched JSON value tree.
            type_cases += 1;
            let depth = rng.usize(4);
            let value = random_json_value(&mut rng, depth);
            let text = serde_json::to_string(&value).unwrap_or_else(|_| "null".to_string());
            let _ = parse_prefs_caught(findings, &text, &format!("type-prefs iter {iteration}"));
            let _ = parse_profiles_caught(findings, &text, &format!("type-profiles iter {iteration}"));
            continue;
        }
        if case_kind < 80 {
            // Random malformed / truncated / mutated JSON text fed to both parsers.
            malformed_cases += 1;
            let text = match rng.usize(5) {
                0 => mutate_json_text(&mut rng, &default_prefs_text),
                1 => mutate_json_text(&mut rng, &default_profiles_text),
                2 => random_unicode_text(&mut rng, 180),
                3 => {
                    let pos = rng.usize(default_prefs_text.chars().count() + 1);
                    default_prefs_text.chars().take(pos).collect()
                }
                _ => {
                    let pos = rng.usize(default_profiles_text.chars().count() + 1);
                    default_profiles_text.chars().take(pos).collect()
                }
            };
            let _ = parse_prefs_caught(findings, &text, &format!("malformed-prefs iter {iteration} seed {seed:#x}"));
            let _ = parse_profiles_caught(
                findings,
                &text,
                &format!("malformed-profiles iter {iteration} seed {seed:#x}"),
            );
            continue;
        }
        // Valid random Preferences / ProfilesConfig round-trip through JSON.
        roundtrips += 1;
        if rng.bool() {
            let prefs = safe_preferences(&mut rng);
            match prefs.to_json_string() {
                Ok(text) => match parse_prefs_caught(findings, &text, &format!("roundtrip-prefs iter {iteration}")) {
                    Some(Ok(back)) => {
                        if back != prefs {
                            findings.fail(|| {
                                format!("worker {worker} iter {iteration}: Preferences JSON round-trip diverged")
                            });
                        }
                        if let Some(Ok(again)) = parse_prefs_caught(findings, &text, "roundtrip-prefs-2") {
                            if again != prefs {
                                findings.fail(|| format!("Preferences second parse diverged"));
                            }
                        }
                    }
                    Some(Err(error)) => {
                        findings.fail(|| {
                            format!("worker {worker} iter {iteration}: valid Preferences JSON rejected: {error}")
                        });
                    }
                    None => {}
                },
                Err(error) => {
                    findings.fail(|| format!("worker {worker} iter {iteration}: Preferences serialization failed: {error}"));
                }
            }
        } else {
            let profiles = safe_profiles(&mut rng);
            match profiles.to_json_string() {
                Ok(text) => match parse_profiles_caught(findings, &text, &format!("roundtrip-profiles iter {iteration}")) {
                    Some(Ok(back)) => {
                        if back != profiles {
                            findings.fail(|| {
                                format!("worker {worker} iter {iteration}: ProfilesConfig JSON round-trip diverged")
                            });
                        }
                    }
                    Some(Err(error)) => {
                        findings.fail(|| {
                            format!("worker {worker} iter {iteration}: valid ProfilesConfig JSON rejected: {error}")
                        });
                    }
                    None => {}
                },
                Err(error) => {
                    findings.fail(|| {
                        format!("worker {worker} iter {iteration}: ProfilesConfig serialization failed: {error}")
                    });
                }
            }
        }
    }
    stats.bump("language_cases", language_cases);
    stats.bump("deep_nesting_cases", deep_cases);
    stats.bump("type_mismatch_cases", type_cases);
    stats.bump("malformed_cases", malformed_cases);
    stats.bump("valid_roundtrips", roundtrips);
    stats.bump("non_string_language_cases", non_string_language_cases);
    stats.bump("non_string_language_rejected", non_string_language_rejected);
    stats
}

// ---------------------------------------------------------------------------------------
// Suite entry point
// ---------------------------------------------------------------------------------------

fn salt_for(name: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for byte in name.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn print_outcome(outcome: &Outcome) {
    let extras: Vec<String> = outcome
        .extras
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    println!(
        "[FUZZ] {:<26} iters={:<10} workers={:<3} time={:>8.3}s violations={:<6} {}",
        outcome.name,
        outcome.iterations,
        outcome.workers,
        outcome.elapsed.as_secs_f64(),
        outcome.violations,
        extras.join(" ")
    );
    for failure in &outcome.failures {
        println!("[FUZZ][FAIL] {failure}");
    }
}

#[test]
fn fuzz_stress_suite() {
    let cfg = FuzzConfig::load();
    let available = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    println!(
        "[FUZZ] ds-core stress suite: heavy={} scale={} threads={} available_parallelism={} seed={:#018x}",
        cfg.heavy, cfg.scale, cfg.threads, available, cfg.seed
    );
    let suite_start = Instant::now();
    let mut outcomes = Vec::new();
    let categories: [(&'static str, fn(&FuzzConfig, usize, u64, &Findings) -> Stats); 9] = [
        ("protocol_bytes", protocol_bytes_worker),
        ("protocol_calibration", protocol_calibration_worker),
        ("protocol_composer", protocol_composer_worker),
        ("triggers_output", triggers_output_worker),
        ("voice_loudness", voice_loudness_worker),
        ("haptic_mixer", haptic_mixer_worker),
        ("light", light_worker),
        ("mic_policy", mic_policy_worker),
        ("config", config_worker),
    ];
    for (name, worker) in categories {
        let outcome = run_category(&cfg, name, salt_for(name), |worker_index, seed, findings| {
            worker(&cfg, worker_index, seed, findings)
        });
        print_outcome(&outcome);
        outcomes.push(outcome);
    }
    let mapper_outcome = run_category(&cfg, "mapper", salt_for("mapper"), |worker_index, seed, findings| {
        mapper_worker(&cfg, worker_index, seed, findings)
    });
    print_outcome(&mapper_outcome);
    outcomes.push(mapper_outcome);

    let total_iterations: u64 = outcomes.iter().map(|outcome| outcome.iterations).sum();
    let total_violations: usize = outcomes.iter().map(|outcome| outcome.violations).sum();
    let mut total_extras: BTreeMap<&'static str, u64> = BTreeMap::new();
    for outcome in &outcomes {
        for (key, value) in &outcome.extras {
            *total_extras.entry(*key).or_insert(0) += *value;
        }
    }
    let extras: Vec<String> = total_extras.iter().map(|(key, value)| format!("{key}={value}")).collect();
    println!(
        "[FUZZ] TOTAL categories={} iterations={} violations={} elapsed={:.3}s {}",
        outcomes.len(),
        total_iterations,
        total_violations,
        suite_start.elapsed().as_secs_f64(),
        extras.join(" ")
    );
    for outcome in &outcomes {
        for failure in &outcome.failures {
            println!("[FUZZ][FAIL] {failure}");
        }
    }
    assert_eq!(
        total_violations, 0,
        "ds-core fuzz stress found {total_violations} invariant violation(s); see [FUZZ][FAIL] lines above"
    );
}
