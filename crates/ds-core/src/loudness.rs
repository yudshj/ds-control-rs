//! Voice loudness meter for the light bar that follows dictation.
//!
//! A faithful port of upstream `VoiceLoudness.swift`: 48 kHz mono input, 10 ms (480-sample)
//! analysis blocks, a 300 Hz high-pass cascaded with a 3400 Hz low-pass (RBJ biquads, Q
//! 0.7071), adaptive room-noise tracking, `gate_db` / `range_db` (or an optional fixed
//! floor/ceiling range in dBFS) and asymmetric smoothing — fast attack 0.9, slow release
//! 0.25 — so the light jumps with syllables and settles gently.

const SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_SAMPLES: usize = 480;
const HIGH_PASS_HZ: f32 = 300.0;
const LOW_PASS_HZ: f32 = 3_400.0;
const DEFAULT_GATE_DB: f32 = 8.0;
const DEFAULT_RANGE_DB: f32 = 20.0;
const DEFAULT_FLOOR_DB: f32 = -58.0;
const DEFAULT_CEIL_DB: f32 = -26.0;
/// Extreme but finite samples are clamped here so `y * y` can never overflow `f32`.
const MAX_SAMPLE: f32 = 1e6;

/// RBJ two-pole filter, either a high-pass ("above") or a low-pass.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn new(high_pass: bool, frequency: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * frequency / SAMPLE_RATE;
        let c = w.cos();
        let alpha = w.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let side = if high_pass {
            (1.0 + c) / 2.0 / a0
        } else {
            (1.0 - c) / 2.0 / a0
        };
        let b0 = side;
        let b1 = (if high_pass { -2.0 } else { 2.0 }) * side;
        let b2 = side;
        let a1 = -2.0 * c / a0;
        let a2 = (1.0 - alpha) / a0;
        Self {
            b0,
            b1,
            b2,
            a1,
            a2,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    fn pass(&mut self, x: f32) -> f32 {
        // Defensive against malformed input or a corrupted state: a non-finite sample is
        // treated as silence and any non-finite filter history is cleared before use.
        let x = if x.is_finite() { x } else { 0.0 };
        if !self.x1.is_finite() || !self.x2.is_finite() || !self.y1.is_finite() || !self.y2.is_finite() {
            self.reset();
        }
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        if !y.is_finite() {
            self.reset();
            return 0.0;
        }
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Voice loudness meter, 0..=1, for the reactive light bar.
///
/// Feed it 48 kHz mono samples with [`VoiceLoudness::push_f32`] (or [`VoiceLoudness::push_i16`])
/// and read [`VoiceLoudness::level`]. The state is plain data: it is `Send` and can live
/// behind a mutex or on the audio thread; no locks are taken inside.
#[derive(Debug, Clone)]
pub struct VoiceLoudness {
    high: Biquad,
    low: Biquad,
    sum: f32,
    count: usize,
    smoothed: f32,
    /// The room's own noise, kept from one dictation to the next (`reset` keeps it).
    noise: Option<f32>,
    gate: f32,
    range: f32,
    fixed: Option<(f32, f32)>,
}

impl Default for VoiceLoudness {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceLoudness {
    /// Analysis sample rate: 48 kHz.
    pub const SAMPLE_RATE: u32 = 48_000;
    /// Analysis block size: 10 ms = 480 samples.
    pub const BLOCK_SAMPLES: usize = 480;
    /// Default gate above the tracked noise floor (dB).
    pub const DEFAULT_GATE_DB: f32 = DEFAULT_GATE_DB;
    /// Default range above the gate (dB).
    pub const DEFAULT_RANGE_DB: f32 = DEFAULT_RANGE_DB;

    pub fn new() -> Self {
        Self {
            high: Biquad::new(true, HIGH_PASS_HZ),
            low: Biquad::new(false, LOW_PASS_HZ),
            sum: 0.0,
            count: 0,
            smoothed: 0.0,
            noise: None,
            gate: DEFAULT_GATE_DB,
            range: DEFAULT_RANGE_DB,
            fixed: None,
        }
    }

    /// Current loudness, 0..=1. Updated once per completed 10 ms block.
    pub fn level(&self) -> f32 {
        if self.smoothed.is_finite() {
            self.smoothed.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Gate above the room noise floor (dB), default 8.
    pub fn gate_db(&self) -> f32 {
        self.gate
    }

    /// Range above the gate over which the meter goes from 0 to 1 (dB), default 20.
    pub fn range_db(&self) -> f32 {
        self.range
    }

    /// Configure the adaptive noise-floor mode (`gate_db`, `range_db`).
    ///
    /// A fixed floor/ceiling range set with [`VoiceLoudness::set_fixed_range`] takes
    /// precedence until cleared.
    pub fn set_gate_range(&mut self, gate_db: f32, range_db: f32) {
        self.gate = gate_db;
        self.range = range_db;
    }

    /// Use a fixed dBFS window instead of the adaptive room-noise floor, as upstream's
    /// `floorDB` / `ceilDB` do: `None` for both returns to adaptive tracking. One missing
    /// bound falls back to -58 dBFS (floor) / -26 dBFS (ceiling).
    pub fn set_fixed_range(&mut self, floor_db: Option<f32>, ceil_db: Option<f32>) {
        self.fixed = if floor_db.is_none() && ceil_db.is_none() {
            None
        } else {
            Some((
                floor_db.unwrap_or(DEFAULT_FLOOR_DB),
                ceil_db.unwrap_or(DEFAULT_CEIL_DB),
            ))
        };
    }

    /// Whether a fixed floor/ceiling range is active.
    pub fn has_fixed_range(&self) -> bool {
        self.fixed.is_some()
    }

    /// A recording begins or ends: clear the filters, the partial block and the level.
    ///
    /// The learned room-noise floor, gate/range and fixed-range settings are kept, exactly
    /// like upstream, so the next dictation starts with the room already known.
    pub fn reset(&mut self) {
        self.high = Biquad::new(true, HIGH_PASS_HZ);
        self.low = Biquad::new(false, LOW_PASS_HZ);
        self.sum = 0.0;
        self.count = 0;
        self.smoothed = 0.0;
    }

    /// Feed 48 kHz mono float samples. Any length works; blocks are accumulated across calls.
    pub fn push_f32(&mut self, samples: &[f32]) {
        for &sample in samples {
            self.add(sample);
        }
    }

    /// Feed 48 kHz mono signed 16-bit samples (scaled by 1/32768, as upstream).
    pub fn push_i16(&mut self, samples: &[i16]) {
        for &sample in samples {
            self.add(f32::from(sample) / 32_768.0);
        }
    }

    fn add(&mut self, sample: f32) {
        // NaN / ±Inf are treated as silence; huge finite samples are clamped so squaring the
        // filtered sample cannot overflow to infinity and poison `sum`.
        let sample = if sample.is_finite() {
            sample.clamp(-MAX_SAMPLE, MAX_SAMPLE)
        } else {
            0.0
        };
        let filtered = self.low.pass(self.high.pass(sample));
        if filtered.is_finite() {
            let energy = filtered * filtered;
            if energy.is_finite() {
                self.sum += energy;
                if !self.sum.is_finite() {
                    self.sum = 0.0;
                }
            }
        }
        self.count += 1;
        if self.count == BLOCK_SAMPLES {
            self.finish_block();
        }
    }

    fn finish_block(&mut self) {
        let mean_square = self.sum / BLOCK_SAMPLES as f32;
        self.sum = 0.0;
        self.count = 0;
        if !mean_square.is_finite() || mean_square < 0.0 {
            return;
        }
        let rms = mean_square.sqrt();
        if !rms.is_finite() {
            return;
        }
        let db = 20.0 * rms.max(1e-7).log10();
        if !db.is_finite() {
            // Never let a bad block poison the adaptive noise floor or the output level.
            return;
        }

        let norm = if let Some((floor, ceiling)) = self.fixed {
            let span = ceiling - floor;
            if floor.is_finite() && ceiling.is_finite() && span.is_finite() && span > 0.0 {
                let value = (db - floor) / span;
                if value.is_finite() {
                    value
                } else {
                    0.0
                }
            } else {
                0.0
            }
        } else {
            // Down to the pauses quickly, up while somebody speaks only by about 0.2 dB a
            // second. Digital silence is no room: a floor learned from it would keep the
            // light full for minutes.
            let quiet = db.max(-75.0);
            let noise = match self.noise {
                Some(previous) if previous.is_finite() => {
                    let next = if quiet < previous {
                        previous + (quiet - previous) * 0.1
                    } else {
                        previous + 0.002
                    };
                    if next.is_finite() {
                        next
                    } else {
                        quiet
                    }
                }
                _ => quiet,
            };
            let noise = if noise.is_finite() { noise } else { quiet };
            self.noise = Some(noise);
            let gate = self.gate;
            let range = self.range;
            if range.is_finite() && range > 0.0 && gate.is_finite() {
                let value = (db - noise - gate) / range;
                if value.is_finite() {
                    value
                } else {
                    0.0
                }
            } else {
                0.0
            }
        };

        let bounded = if norm.is_finite() { norm.clamp(0.0, 1.0) } else { 0.0 };
        if !self.smoothed.is_finite() {
            self.smoothed = 0.0;
        }
        let alpha = if bounded > self.smoothed { 0.9 } else { 0.25 };
        let next = self.smoothed + (bounded - self.smoothed) * alpha;
        self.smoothed = if next.is_finite() {
            next.clamp(0.0, 1.0)
        } else {
            bounded
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(loudness: &mut VoiceLoudness, frequency: f32, amplitude: f32, seconds: f32) {
        let count = (seconds * VoiceLoudness::SAMPLE_RATE as f32) as usize;
        let samples: Vec<f32> = (0..count)
            .map(|i| amplitude * (2.0 * std::f32::consts::PI * frequency * i as f32 / VoiceLoudness::SAMPLE_RATE as f32).sin())
            .collect();
        loudness.push_f32(&samples);
    }

    #[test]
    fn only_a_voice_above_the_rooms_noise_counts() {
        // Upstream's acceptance test, verbatim: quiet stays dark, a voice lights up, a hum
        // below the band of speech does not.
        let mut loudness = VoiceLoudness::new();
        play(&mut loudness, 1000.0, 0.0005, 0.5);
        assert!(loudness.level() < 0.05, "quiet room: {}", loudness.level());
        play(&mut loudness, 1000.0, 0.1, 0.1);
        assert!(loudness.level() > 0.9, "voice: {}", loudness.level());
        loudness.reset();
        assert_eq!(loudness.level(), 0.0);
        play(&mut loudness, 20.0, 0.02, 0.3);
        assert!(loudness.level() < 0.2, "20 Hz hum: {}", loudness.level());
    }

    #[test]
    fn defaults_match_upstream() {
        let loudness = VoiceLoudness::new();
        assert_eq!(VoiceLoudness::SAMPLE_RATE, 48_000);
        assert_eq!(VoiceLoudness::BLOCK_SAMPLES, 480);
        assert_eq!(loudness.level(), 0.0);
        assert_eq!(loudness.gate_db(), 8.0);
        assert_eq!(loudness.range_db(), 20.0);
        assert!(!loudness.has_fixed_range());
        assert_eq!(VoiceLoudness::default().level(), 0.0);
    }

    #[test]
    fn output_updates_once_per_ten_ms_block_across_splits() {
        let mut loudness = VoiceLoudness::new();
        // Learn a quiet room first so the first loud block is judged against it.
        play(&mut loudness, 1000.0, 0.0005, 0.2);
        loudness.reset();
        assert_eq!(loudness.level(), 0.0);
        let count = 479;
        let samples: Vec<f32> = (0..count)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin())
            .collect();
        loudness.push_f32(&samples);
        assert_eq!(loudness.level(), 0.0, "479 samples is not a full block");
        loudness.push_f32(&samples[..1]);
        let after_block = loudness.level();
        assert!(after_block > 0.5, "first block should rise fast: {after_block}");
        // Another 480 samples split in two calls updates the level again.
        loudness.push_f32(&samples[..240]);
        assert_eq!(loudness.level(), after_block);
        loudness.push_f32(&samples[..240]);
        assert!(loudness.level() > after_block);
        // Reset clears the partial block and the level.
        loudness.push_f32(&samples[..100]);
        loudness.reset();
        assert_eq!(loudness.level(), 0.0);
        loudness.push_f32(&samples[..479]);
        assert_eq!(loudness.level(), 0.0, "the pre-reset partial block was dropped");
        loudness.push_f32(&samples[..1]);
        assert!(loudness.level() > 0.5);
    }

    #[test]
    fn silence_stays_dark_and_does_not_poison_the_noise_floor() {
        let mut loudness = VoiceLoudness::new();
        loudness.push_f32(&vec![0.0f32; 48_000 * 2]);
        assert_eq!(loudness.level(), 0.0);
        // Digital silence is clamped to -75 dB instead of becoming the floor itself, so a
        // voice afterwards still lights the bar fully.
        play(&mut loudness, 1000.0, 0.1, 0.2);
        assert!(loudness.level() > 0.9, "{}", loudness.level());
        // Going quiet drops quickly (slow release 0.25 per block over ~0.5 s).
        let before = loudness.level();
        loudness.push_f32(&vec![0.0f32; 48_000 / 2]);
        assert!(loudness.level() < before);
        assert!(loudness.level() < 0.1, "after 0.5 s silence: {}", loudness.level());
    }

    #[test]
    fn fixed_range_overrides_adaptive_noise_tracking() {
        let mut loudness = VoiceLoudness::new();
        loudness.set_fixed_range(Some(-60.0), Some(-10.0));
        assert!(loudness.has_fixed_range());
        // A 1 kHz tone at 0.1 amplitude is about -23 dBFS; in [-60, -10] that is 0.74.
        play(&mut loudness, 1000.0, 0.1, 0.15);
        assert!(loudness.level() > 0.65 && loudness.level() < 0.8, "{}", loudness.level());
        let expected = (-23.0f32 + 60.0) / 50.0;
        assert!((loudness.level() - expected).abs() < 0.08, "{} vs {expected}", loudness.level());
        // Quiet is zero in the fixed range as well.
        loudness.reset();
        play(&mut loudness, 1000.0, 0.0005, 0.2);
        assert!(loudness.level() < 0.05);
        // Clearing the fixed range returns to adaptive tracking.
        loudness.set_fixed_range(None, None);
        assert!(!loudness.has_fixed_range());
        loudness.reset();
        // Learn the quiet room first; adaptive tracking starts from the room it hears.
        play(&mut loudness, 1000.0, 0.0005, 0.3);
        play(&mut loudness, 1000.0, 0.1, 0.15);
        assert!(loudness.level() > 0.9, "{}", loudness.level());
        // Only one bound given uses the upstream defaults (-58 / -26).
        loudness.set_fixed_range(Some(-70.0), None);
        assert!(loudness.has_fixed_range());
        loudness.reset();
        play(&mut loudness, 1000.0, 0.1, 0.15);
        let expected_one_bound = (-23.0f32 + 70.0) / 44.0;
        assert!((loudness.level() - expected_one_bound.min(1.0)).abs() < 0.1);
    }

    #[test]
    fn gate_and_range_shape_the_response() {
        // Raising the gate delays the light; widening the range makes it softer.
        let mut narrow = VoiceLoudness::new();
        narrow.set_gate_range(2.0, 10.0);
        let mut wide = VoiceLoudness::new();
        wide.set_gate_range(8.0, 20.0);
        // Same quiet room first, then a moderately loud tone.
        play(&mut narrow, 1000.0, 0.0005, 0.3);
        play(&mut wide, 1000.0, 0.0005, 0.3);
        play(&mut narrow, 1000.0, 0.0015, 0.15);
        play(&mut wide, 1000.0, 0.0015, 0.15);
        assert_eq!(narrow.gate_db(), 2.0);
        assert_eq!(narrow.range_db(), 10.0);
        assert!(narrow.level() > wide.level(), "{} vs {}", narrow.level(), wide.level());
        assert!(narrow.level() <= 1.0 && wide.level() >= 0.0);
    }

    #[test]
    fn i16_input_is_scaled_like_float_input() {
        let sine = |amplitude: f32, seconds: f32| -> Vec<i16> {
            let count = (seconds * 48_000.0) as usize;
            (0..count)
                .map(|i| {
                    let value = amplitude * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin();
                    (value * 32_768.0) as i16
                })
                .collect()
        };
        // Quiet room first, then a loud voice: both input forms must agree.
        let samples: Vec<i16> = [sine(0.0005, 0.3), sine(0.1, 0.25)].concat();
        let mut from_i16 = VoiceLoudness::new();
        from_i16.push_i16(&samples);
        let float_samples: Vec<f32> = samples.iter().map(|s| f32::from(*s) / 32_768.0).collect();
        let mut from_f32 = VoiceLoudness::new();
        from_f32.push_f32(&float_samples);
        assert!((from_i16.level() - from_f32.level()).abs() < 1e-6);
        assert!(from_i16.level() > 0.9);
    }

    #[test]
    fn reset_keeps_the_learned_room_noise() {
        let mut loudness = VoiceLoudness::new();
        play(&mut loudness, 1000.0, 0.0005, 0.5); // learn the quiet room
        assert!(loudness.level() < 0.05);
        loudness.reset();
        assert_eq!(loudness.level(), 0.0);
        // The first quiet block after reset still recognises the room instead of needing to
        // learn it again.
        play(&mut loudness, 1000.0, 0.0005, 0.1);
        assert!(loudness.level() < 0.05);
        // A loud voice lights up immediately.
        play(&mut loudness, 1000.0, 0.1, 0.1);
        assert!(loudness.level() > 0.9);
    }

    #[test]
    fn voice_loudness_is_thread_friendly() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<VoiceLoudness>();
    }

    #[test]
    fn non_finite_and_extreme_samples_never_poison_filter_or_level() {
        let mut loudness = VoiceLoudness::new();
        play(&mut loudness, 1000.0, 0.0005, 0.3); // learn a quiet room
        for sample in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e20f32,
            -1e20f32,
            f32::MAX,
            f32::MIN,
        ] {
            for _ in 0..5 {
                loudness.push_f32(&vec![sample; VoiceLoudness::BLOCK_SAMPLES]);
                let level = loudness.level();
                assert!(level.is_finite(), "level became non-finite after {sample:?}: {level}");
                assert!((0.0..=1.0).contains(&level), "level out of range after {sample:?}: {level}");
            }
        }
        // Extreme finite samples are clamped, not overflowed: a block at 1e20 still yields a
        // bounded finite level.
        let mut extreme = VoiceLoudness::new();
        extreme.push_f32(&vec![1e20f32; VoiceLoudness::BLOCK_SAMPLES]);
        assert!(extreme.level().is_finite());
        assert!((0.0..=1.0).contains(&extreme.level()));
        // NaN / Infinity blocks count as silence and leave the meter finite.
        let mut malformed = VoiceLoudness::new();
        malformed.push_f32(&vec![f32::NAN; VoiceLoudness::BLOCK_SAMPLES * 4]);
        malformed.push_f32(&vec![f32::INFINITY; VoiceLoudness::BLOCK_SAMPLES * 4]);
        malformed.push_f32(&vec![f32::NEG_INFINITY; VoiceLoudness::BLOCK_SAMPLES * 4]);
        assert_eq!(malformed.level(), 0.0);

        // Recovery: after all that abuse, a normal quiet room + voice immediately works.
        loudness.reset();
        play(&mut loudness, 1000.0, 0.0005, 0.3);
        play(&mut loudness, 1000.0, 0.1, 0.15);
        assert!(loudness.level().is_finite());
        assert!(loudness.level() > 0.9, "recovery voice level: {}", loudness.level());
    }

    #[test]
    fn non_finite_gate_range_and_fixed_range_settings_stay_safe() {
        let mut loudness = VoiceLoudness::new();
        play(&mut loudness, 1000.0, 0.0005, 0.2);

        loudness.set_gate_range(f32::NAN, f32::INFINITY);
        play(&mut loudness, 1000.0, 0.1, 0.2);
        assert!(loudness.level().is_finite());
        assert!((0.0..=1.0).contains(&loudness.level()));

        loudness.set_gate_range(8.0, 0.0);
        play(&mut loudness, 1000.0, 0.1, 0.1);
        assert!(loudness.level().is_finite());
        assert!((0.0..=1.0).contains(&loudness.level()));

        for (floor, ceiling) in [
            (Some(f32::NAN), Some(f32::NAN)),
            (Some(f32::NEG_INFINITY), Some(f32::INFINITY)),
            (Some(10.0), Some(-10.0)),
            (Some(0.0), Some(0.0)),
            (Some(1e30), Some(1e30)),
        ] {
            loudness.set_fixed_range(floor, ceiling);
            play(&mut loudness, 1000.0, 0.1, 0.2);
            let level = loudness.level();
            assert!(level.is_finite(), "fixed range {floor:?}/{ceiling:?} produced {level}");
            assert!((0.0..=1.0).contains(&level));
        }

        // Returning to adaptive mode still works after malformed fixed-range settings.
        loudness.set_gate_range(8.0, 20.0);
        loudness.set_fixed_range(None, None);
        loudness.reset();
        play(&mut loudness, 1000.0, 0.0005, 0.3);
        play(&mut loudness, 1000.0, 0.1, 0.15);
        assert!(loudness.level() > 0.9);
    }
}
