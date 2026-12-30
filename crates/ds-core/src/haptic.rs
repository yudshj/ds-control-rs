//! Haptic cue synthesis and a lightweight stereo PCM mixer for the DualSense voice coils.
//!
//! The synthesizer builds crisp, envelope-shaped stereo waveforms at 48 kHz. The same
//! waveforms can be sent straight to the USB coils (bytes 3/4, voice-coil mode) or converted
//! to the 3 kHz interleaved int8 Bluetooth format with
//! [`crate::protocol::coil_pcm_from_48k`] / [`crate::protocol::BluetoothComposer::coil_pcm_from_48k`].
//!
//! Synthesis follows the upstream DSP building blocks (Jellybit/DualSense-Haptic-Designer,
//! MIT): short exponentially decaying sine grains, optional exponential pitch glide, a
//! low-passed noise transient, a second partial, equal-power panning and `tanh` soft
//! clipping. Every cue ends with a 2 ms fade so there is no click.

use serde::{Deserialize, Serialize};

/// Soft limiter matching the upstream USB mixer output stage (`tanh`).
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    if !x.is_finite() {
        if x.is_nan() {
            return 0.0;
        }
        return if x.is_sign_positive() { 1.0 } else { -1.0 };
    }
    x.tanh()
}

/// Built-in haptic cues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HapticCue {
    /// Firm, friendly confirmation tap (Cross / circle buttons).
    TapConfirm,
    /// Very short, crisp scroll tick that fits in a single Bluetooth coil report.
    ScrollTick,
    /// Rising two-note chime as the microphone opens.
    MicOpen,
    /// Falling two-note chime as the microphone closes.
    MicClose,
    /// Quick double tick when the active profile changes.
    ProfileSwitch,
    /// Solid wall thump/click at the R2 resistance threshold.
    WallClick,
    /// Longer pure pulse for trying out haptics.
    TestPulse,
}

impl HapticCue {
    /// All built-in cues, in a stable order.
    pub const ALL: [HapticCue; 7] = [
        Self::TapConfirm,
        Self::ScrollTick,
        Self::MicOpen,
        Self::MicClose,
        Self::ProfileSwitch,
        Self::WallClick,
        Self::TestPulse,
    ];

    /// Stable snake_case identifier (the same string used in configuration JSON).
    pub fn name(self) -> &'static str {
        match self {
            Self::TapConfirm => "tap_confirm",
            Self::ScrollTick => "scroll_tick",
            Self::MicOpen => "mic_open",
            Self::MicClose => "mic_close",
            Self::ProfileSwitch => "profile_switch",
            Self::WallClick => "wall_click",
            Self::TestPulse => "test_pulse",
        }
    }
}

/// Deterministic mulberry32 PRNG (same family as upstream's RNG): offline renders are
/// reproducible down to the noise transient.
struct Rng {
    state: u32,
}

impl Rng {
    fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    /// Next value in `[0, 1)`.
    fn next_f64(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x6D2B_79F5);
        let mut t = self.state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// Equal-power pan gains: `-1` = left coil, `+1` = right coil.
fn pan_gains(pan: f64) -> (f64, f64) {
    let p = pan.clamp(-1.0, 1.0);
    let a = (p + 1.0) * std::f64::consts::FRAC_PI_4;
    (a.cos(), a.sin())
}

#[derive(Debug, Clone, Copy)]
struct Grain {
    freq: f64,
    freq_end: Option<f64>,
    duration: f64,
    attack: f64,
    decay: f64,
    amp: f64,
    pan: f64,
    noise: f64,
    partial: Option<f64>,
    delay: f64,
}

impl Grain {
    fn new(freq: f64, duration: f64, attack: f64, decay: f64, amp: f64, pan: f64) -> Self {
        Self {
            freq,
            freq_end: None,
            duration,
            attack,
            decay,
            amp,
            pan,
            noise: 0.0,
            partial: None,
            delay: 0.0,
        }
    }

    fn glide(mut self, freq_end: f64) -> Self {
        self.freq_end = Some(freq_end);
        self
    }

    fn noise(mut self, noise: f64) -> Self {
        self.noise = noise;
        self
    }

    fn partial(mut self, partial: f64) -> Self {
        self.partial = Some(partial);
        self
    }

    fn delay(mut self, delay: f64) -> Self {
        self.delay = delay;
        self
    }

    fn end_time(self) -> f64 {
        self.delay + self.duration
    }
}

/// Render one grain into the stereo buffers (f64 accumulation, matching upstream DSP).
fn render_grain(grain: &Grain, sr: f64, left: &mut [f64], right: &mut [f64], rng: &mut Rng) {
    let delay_samples = (grain.delay.max(0.0) * sr).round() as usize;
    let total = ((grain.duration.max(0.001) * sr).round() as usize).max(1);
    let (gl, gr) = pan_gains(grain.pan);
    let attack = (grain.attack.max(0.0001) * sr).max(1.0);
    let decay_k = 1.0 / (grain.decay.max(1e-4) * sr);
    let freq = grain.freq.max(1.0);
    let freq_end = grain.freq_end.unwrap_or(freq).max(1.0);
    let glide_k = (freq_end / freq).ln() / total as f64;
    let noise_cutoff = (freq * 3.0).max(200.0).min(sr * 0.45);
    let noise_coef = 1.0 - (-2.0 * std::f64::consts::PI * noise_cutoff / sr).exp();
    let tail_len = (0.002 * sr).max(1.0);

    let mut phase = 0.0f64;
    let mut phase2 = 0.0f64;
    let mut noise_lp = 0.0f64;

    for t_index in 0..total {
        let out_index = delay_samples + t_index;
        if out_index >= left.len() {
            break;
        }
        let t = t_index as f64;
        let f = freq * (glide_k * t).exp();
        phase += 2.0 * std::f64::consts::PI * f / sr;
        let mut s = phase.sin();
        if let Some(partial) = grain.partial {
            phase2 += 2.0 * std::f64::consts::PI * f * partial / sr;
            s = s * 0.75 + phase2.sin() * 0.25 * (-t * decay_k * 1.6).exp();
        }
        if grain.noise > 0.0 {
            // Noise transient decays three times faster than the body.
            let white = rng.next_f64() * 2.0 - 1.0;
            noise_lp += (white - noise_lp) * noise_coef;
            let nz = noise_lp * (-t * decay_k * 3.0).exp();
            s = s * (1.0 - grain.noise) + nz * grain.noise * 2.0;
        }
        let env = (t / attack).min(1.0) * (-t * decay_k).exp();
        let tail = ((total as f64 - t) / tail_len).min(1.0);
        let value = s * env * tail * grain.amp;
        left[out_index] += value * gl;
        right[out_index] += value * gr;
    }
}

fn cue_grains(cue: HapticCue) -> Vec<Grain> {
    match cue {
        HapticCue::TapConfirm => vec![
            Grain::new(190.0, 0.070, 0.0015, 0.018, 0.82, 0.0)
                .glide(150.0)
                .noise(0.30),
            Grain::new(250.0, 0.035, 0.0010, 0.009, 0.35, 0.0)
                .glide(210.0)
                .noise(0.10)
                .delay(0.040),
        ],
        // Matches hardware-verified upstream ratchet click: 170 Hz, 9 ms clean pulse (<= 480 frames,
        // fits in a single Bluetooth coil report with zero pre-buffer delay and never blurs at 20 Hz).
        HapticCue::ScrollTick => vec![Grain::new(170.0, 0.009, 0.0004, 0.004, 0.85, 0.0)],
        HapticCue::MicOpen => vec![
            Grain::new(280.0, 0.085, 0.0020, 0.028, 0.65, -0.15).glide(360.0),
            Grain::new(440.0, 0.100, 0.0020, 0.032, 0.72, 0.15)
                .glide(620.0)
                .delay(0.050),
        ],
        HapticCue::MicClose => vec![
            Grain::new(520.0, 0.080, 0.0020, 0.026, 0.65, 0.15).glide(390.0),
            Grain::new(330.0, 0.100, 0.0020, 0.032, 0.72, -0.15)
                .glide(230.0)
                .delay(0.050),
        ],
        HapticCue::ProfileSwitch => vec![
            Grain::new(310.0, 0.050, 0.0010, 0.012, 0.72, 0.0)
                .glide(250.0)
                .noise(0.18),
            Grain::new(390.0, 0.055, 0.0010, 0.013, 0.82, 0.10)
                .glide(330.0)
                .noise(0.18)
                .delay(0.050),
        ],
        HapticCue::WallClick => vec![
            Grain::new(150.0, 0.110, 0.0010, 0.028, 0.88, 0.0)
                .glide(95.0)
                .noise(0.35),
            Grain::new(360.0, 0.045, 0.0008, 0.009, 0.48, 0.0)
                .glide(260.0)
                .noise(0.30)
                .delay(0.001),
        ],
        HapticCue::TestPulse => vec![Grain::new(120.0, 0.120, 0.0060, 0.050, 0.85, 0.0)
            .glide(105.0)
            .partial(2.0)],
    }
}

/// Peak the raw sum is normalized to before soft clipping; `tanh(1.15) ≈ 0.82`, giving every
/// cue a consistent, clearly felt strength at `gain = 1.0`.
const SYNTH_PEAK: f64 = 1.15;

/// Synthesize a built-in haptic cue as 48 kHz stereo PCM.
///
/// Returns `(left, right)` with equal lengths and samples bounded to `[-1, 1]`. `gain`
/// scales the cue before the final `tanh` soft clip (0 = silence, values above 1 saturate
/// smoothly). `sample_rate` defaults to 48 kHz when zero; other rates are honoured.
/// Each cue starts and ends near zero thanks to the short attack and 2 ms tail fade.
pub fn synthesize_cue(cue: HapticCue, gain: f32, sample_rate: u32) -> (Vec<f32>, Vec<f32>) {
    let sr = if sample_rate == 0 { 48_000 } else { sample_rate } as f64;
    let gain = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
    let grains = cue_grains(cue);
    let max_duration = grains
        .iter()
        .map(|g| g.end_time())
        .fold(0.0f64, f64::max)
        .max(0.001);
    let frames = ((max_duration * sr).ceil() as usize).max(1);
    let mut left = vec![0.0f64; frames];
    let mut right = vec![0.0f64; frames];
    let mut rng = Rng::new(0x1234_5678 ^ (cue as u32).wrapping_mul(0x9E37_79B9));
    for grain in &grains {
        render_grain(grain, sr, &mut left, &mut right, &mut rng);
    }
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0f64, |acc, v| acc.max(v.abs()));
    let normalize = if peak > 1e-9 { SYNTH_PEAK / peak } else { 0.0 };
    let mut out_left = Vec::with_capacity(frames);
    let mut out_right = Vec::with_capacity(frames);
    for (l, r) in left.into_iter().zip(right.into_iter()) {
        out_left.push(soft_clip(((l * normalize) as f32) * gain));
        out_right.push(soft_clip(((r * normalize) as f32) * gain));
    }
    (out_left, out_right)
}

/// A queued stereo clip.
#[derive(Debug, Clone)]
struct ActiveClip {
    left: Vec<f32>,
    right: Vec<f32>,
    pos: usize,
    gain: f32,
}

/// Commands accepted by [`HapticMixer::apply`], convenient for feeding an audio thread from
/// an IPC channel without exposing the mixer's internals.
#[derive(Debug, Clone)]
pub enum MixerCommand {
    Play { left: Vec<f32>, right: Vec<f32> },
    PlayCue { cue: HapticCue, gain: f32 },
    Stop,
    SetGain(f32),
}

/// Lightweight, allocation-borrow-free-at-render stereo PCM mixer for the haptic coils.
///
/// The mixer is a plain value (`Send + Sync`, no locks or threads): the audio thread owns it
/// and calls [`HapticMixer::render_into`] every callback, while other threads hand it clips
/// through a channel or [`MixerCommand`]s. Multiple clips mix additively and are soft
/// clipped at the output. Finished clips are dropped automatically; when more than
/// `max_clips` are queued the oldest is evicted.
#[derive(Debug, Clone)]
pub struct HapticMixer {
    sample_rate: u32,
    gain: f32,
    clips: Vec<ActiveClip>,
    max_clips: usize,
}

impl Default for HapticMixer {
    fn default() -> Self {
        Self::new(48_000)
    }
}

impl HapticMixer {
    /// Mixer at `sample_rate` Hz (0 falls back to 48 kHz).
    pub fn new(sample_rate: u32) -> Self {
        Self::with_max_clips(sample_rate, 16)
    }

    /// Mixer at `sample_rate` Hz allowing up to `max_clips` simultaneous clips.
    pub fn with_max_clips(sample_rate: u32, max_clips: usize) -> Self {
        Self {
            sample_rate: if sample_rate == 0 { 48_000 } else { sample_rate },
            gain: 1.0,
            clips: Vec::new(),
            max_clips,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Master gain for the mixed output (clamped to finite, non-negative values).
    pub fn set_gain(&mut self, gain: f32) {
        self.gain = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    fn push_clip(&mut self, left: Vec<f32>, right: Vec<f32>, gain: f32) -> bool {
        if left.is_empty() || self.max_clips == 0 {
            return false;
        }
        if self.clips.len() >= self.max_clips {
            self.clips.remove(0);
        }
        let gain = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
        self.clips.push(ActiveClip {
            left,
            right,
            pos: 0,
            gain,
        });
        true
    }

    /// Copy a stereo PCM clip into the mixer's queue. Channels must be equal length (or one
    /// may be longer; the shorter is padded with silence). An empty clip returns `false`.
    pub fn play(&mut self, left: &[f32], right: &[f32]) -> bool {
        self.play_owned(left.to_vec(), right.to_vec())
    }

    /// Take ownership of a stereo PCM clip, avoiding a copy. Mismatched lengths are padded
    /// to the longer side; empty clips return `false`.
    pub fn play_owned(&mut self, mut left: Vec<f32>, mut right: Vec<f32>) -> bool {
        if left.len() != right.len() {
            let len = left.len().max(right.len());
            left.resize(len, 0.0);
            right.resize(len, 0.0);
        }
        self.push_clip(left, right, 1.0)
    }

    /// Synthesize a built-in cue at the mixer's sample rate and queue it with `gain`.
    /// Returns `false` only when the cue could not be queued (zero clip capacity).
    pub fn play_cue(&mut self, cue: HapticCue, gain: f32) -> bool {
        if self.max_clips == 0 {
            return false;
        }
        let (left, right) = synthesize_cue(cue, 1.0, self.sample_rate);
        self.push_clip(left, right, gain)
    }

    /// Render the next `out_left.len().min(out_right.len())` frames at 48 kHz into the
    /// caller's buffers. Both buffers are zeroed over the rendered range, active clips are
    /// summed and soft clipped, and finished clips are removed.
    pub fn render_into(&mut self, out_left: &mut [f32], out_right: &mut [f32]) {
        let frames = out_left.len().min(out_right.len());
        if frames == 0 {
            return;
        }
        out_left[..frames].fill(0.0);
        out_right[..frames].fill(0.0);
        for clip in &mut self.clips {
            let available = clip.left.len().saturating_sub(clip.pos);
            let take = available.min(frames);
            for i in 0..take {
                // Malformed clip samples (NaN / ±Inf) are treated as silence; a non-finite
                // product or accumulation is safely reset so it can never leak into output.
                for (out, sample) in [
                    (&mut out_left[i], clip.left[clip.pos + i]),
                    (&mut out_right[i], clip.right[clip.pos + i]),
                ] {
                    if !sample.is_finite() {
                        continue;
                    }
                    let add = sample * clip.gain;
                    if !add.is_finite() {
                        continue;
                    }
                    *out += add;
                    if !out.is_finite() {
                        *out = 0.0;
                    }
                }
            }
            clip.pos += take;
        }
        self.clips.retain(|clip| clip.pos < clip.left.len());
        let gain = if self.gain.is_finite() { self.gain.max(0.0) } else { 0.0 };
        for i in 0..frames {
            let left = out_left[i] * gain;
            let right = out_right[i] * gain;
            out_left[i] = soft_clip(if left.is_finite() { left } else { 0.0 });
            out_right[i] = soft_clip(if right.is_finite() { right } else { 0.0 });
        }
    }

    /// Rendering convenience that allocates two buffers of `frames` samples.
    pub fn render(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut left = vec![0.0f32; frames];
        let mut right = vec![0.0f32; frames];
        self.render_into(&mut left, &mut right);
        (left, right)
    }

    /// Stop everything immediately.
    pub fn clear(&mut self) {
        self.clips.clear();
    }

    /// Alias for [`HapticMixer::clear`].
    pub fn stop_all(&mut self) {
        self.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    pub fn active_clips(&self) -> usize {
        self.clips.len()
    }

    /// Frames left until the longest queued clip finishes.
    pub fn remaining_frames(&self) -> usize {
        self.clips
            .iter()
            .map(|clip| clip.left.len().saturating_sub(clip.pos))
            .max()
            .unwrap_or(0)
    }

    /// Apply a [`MixerCommand`]; handy for draining an IPC channel on the audio thread.
    pub fn apply(&mut self, command: MixerCommand) {
        match command {
            MixerCommand::Play { left, right } => {
                let _ = self.play_owned(left, right);
            }
            MixerCommand::PlayCue { cue, gain } => {
                let _ = self.play_cue(cue, gain);
            }
            MixerCommand::Stop => self.clear(),
            MixerCommand::SetGain(gain) => self.set_gain(gain),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::coil_pcm_from_48k;

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0f32, |acc, v| acc.max(v.abs()))
    }

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn duration_seconds(samples: &[f32], sample_rate: u32) -> f32 {
        samples.len() as f32 / sample_rate as f32
    }

    #[test]
    fn soft_clip_is_tanh_and_bounded() {
        assert_eq!(soft_clip(0.0), 0.0);
        assert_eq!(soft_clip(f32::NAN), 0.0);
        assert_eq!(soft_clip(f32::INFINITY), 1.0);
        assert_eq!(soft_clip(f32::NEG_INFINITY), -1.0);
        assert!(soft_clip(f32::MAX).is_finite() && soft_clip(f32::MAX) <= 1.0);
        assert!(soft_clip(f32::MIN).is_finite() && soft_clip(f32::MIN) >= -1.0);
        assert!((soft_clip(1.0) - 1.0f32.tanh()).abs() < 1e-7);
        assert!((soft_clip(-2.5) - (-2.5f32).tanh()).abs() < 1e-7);
        assert!(soft_clip(100.0) <= 1.0);
        assert!(soft_clip(-100.0) >= -1.0);
        let mut last = -1.0;
        for step in -20..=20 {
            let x = step as f32 * 0.1;
            let y = soft_clip(x);
            assert!(y >= last);
            last = y;
        }
    }

    #[test]
    fn every_cue_is_stereo_finite_enveloped_and_distinct() {
        let mut fingerprints = Vec::new();
        for cue in HapticCue::ALL {
            let (left, right) = synthesize_cue(cue, 1.0, 48_000);
            assert!(!left.is_empty(), "{cue:?}");
            assert_eq!(left.len(), right.len(), "{cue:?}");
            assert!(left.iter().chain(right.iter()).all(|v| v.is_finite()), "{cue:?}");
            let p = peak(&left).max(peak(&right));
            assert!(p > 0.3 && p <= 1.0, "{cue:?} peak {p}");
            assert!(rms(&left) > 0.005, "{cue:?} silent");
            // Envelope shaped: fades in from zero and fades out at the tail.
            assert!(left[0].abs() < 0.05, "{cue:?} starts at {}", left[0]);
            assert!(
                left[left.len() - 1].abs() < 0.02 && right[right.len() - 1].abs() < 0.02,
                "{cue:?} tail must fade to zero: {} / {}",
                left[left.len() - 1],
                right[right.len() - 1]
            );
            // Distinct cues hash to distinct shapes.
            let fingerprint: f32 = left
                .iter()
                .zip(right.iter())
                .enumerate()
                .map(|(i, (l, r))| (l * 1.3 + r * 0.7) * ((i % 17) as f32 + 1.0))
                .sum();
            fingerprints.push((cue, fingerprint, duration_seconds(&left, 48_000)));
        }
        for (i, (cue_a, fp_a, dur_a)) in fingerprints.iter().enumerate() {
            for (cue_b, fp_b, dur_b) in fingerprints.iter().skip(i + 1) {
                assert!(
                    (fp_a - fp_b).abs() > 1e-3 || (dur_a - dur_b).abs() > 1e-3,
                    "{cue_a:?} and {cue_b:?} should not be identical"
                );
            }
        }
    }

    #[test]
    fn scroll_tick_is_short_enough_for_one_bluetooth_coil_report() {
        let (left, right) = synthesize_cue(HapticCue::ScrollTick, 1.0, 48_000);
        assert!(left.len() <= 480, "must fit in 10.67 ms: {} frames", left.len());
        let pcm = coil_pcm_from_48k(&left, &right);
        assert!(!pcm.is_empty());
        assert!(pcm.len() <= 64, "one Bluetooth coil report carries 64 bytes, got {}", pcm.len());
        assert!(pcm.iter().any(|&b| b != 0), "tick must survive the 3 kHz conversion");
    }

    #[test]
    fn cues_are_stereo_and_rate_aware() {
        let (left, right) = synthesize_cue(HapticCue::MicOpen, 1.0, 48_000);
        assert_ne!(left, right, "panned chime has distinct left and right channels");
        let (slow_l, slow_r) = synthesize_cue(HapticCue::TestPulse, 1.0, 24_000);
        let (fast_l, _) = synthesize_cue(HapticCue::TestPulse, 1.0, 48_000);
        assert_eq!(slow_l.len(), slow_r.len());
        assert!(slow_l.len() < fast_l.len());
        assert!((duration_seconds(&fast_l, 48_000) - duration_seconds(&slow_l, 24_000)).abs() < 0.002);
        // Zero sample rate falls back to 48 kHz instead of producing NaN or empty output.
        let (fallback, _) = synthesize_cue(HapticCue::TapConfirm, 0.5, 0);
        assert!(!fallback.is_empty());
    }

    #[test]
    fn gain_scales_and_zero_gain_is_silent() {
        let (loud_l, loud_r) = synthesize_cue(HapticCue::WallClick, 1.0, 48_000);
        let (half_l, _) = synthesize_cue(HapticCue::WallClick, 0.5, 48_000);
        let (sat_l, _) = synthesize_cue(HapticCue::WallClick, 10.0, 48_000);
        let (zero_l, zero_r) = synthesize_cue(HapticCue::WallClick, 0.0, 48_000);
        let (neg_l, _) = synthesize_cue(HapticCue::WallClick, -1.0, 48_000);
        assert!(peak(&half_l) < peak(&loud_l) && peak(&half_l) > 0.1);
        assert!(peak(&sat_l) <= 1.0 && peak(&sat_l) > peak(&loud_l));
        assert!(zero_l.iter().all(|&v| v == 0.0) && zero_r.iter().all(|&v| v == 0.0));
        assert!(neg_l.iter().all(|&v| v == 0.0));
        assert_eq!(loud_l.len(), loud_r.len());
        let (nan_l, _) = synthesize_cue(HapticCue::TapConfirm, f32::NAN, 48_000);
        assert!(nan_l.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn mixer_plays_renders_and_drains_a_clip() {
        let mut mixer = HapticMixer::default();
        assert_eq!(mixer.sample_rate(), 48_000);
        assert_eq!(mixer.gain(), 1.0);
        assert!(mixer.is_empty());
        assert_eq!(mixer.remaining_frames(), 0);
        assert!(!mixer.play(&[], &[]));
        assert!(!mixer.play_owned(Vec::new(), Vec::new()));

        assert!(mixer.play(&[0.1, -0.2, 0.3], &[0.0, 0.1, -0.1]));
        assert_eq!(mixer.active_clips(), 1);
        assert_eq!(mixer.remaining_frames(), 3);
        let (left, right) = mixer.render(5);
        assert_eq!(left.len(), 5);
        assert_eq!(right.len(), 5);
        assert!((left[0] - soft_clip(0.1)).abs() < 1e-6);
        assert!((left[1] - soft_clip(-0.2)).abs() < 1e-6);
        assert!((left[2] - soft_clip(0.3)).abs() < 1e-6);
        assert_eq!(left[3], 0.0);
        assert_eq!(left[4], 0.0);
        assert!((right[1] - soft_clip(0.1)).abs() < 1e-6);
        assert!((right[2] - soft_clip(-0.1)).abs() < 1e-6);
        assert!(mixer.is_empty());
        assert_eq!(mixer.remaining_frames(), 0);
        let (tail, _) = mixer.render(4);
        assert!(tail.iter().all(|&v| v == 0.0));
        assert!(mixer.render(0).0.is_empty());
    }

    #[test]
    fn mixer_sums_overlapping_clips_and_soft_clips() {
        let mut mixer = HapticMixer::default();
        assert!(mixer.play(&[0.2; 4], &[0.2; 4]));
        assert!(mixer.play_owned(vec![0.1; 4], vec![0.1; 4]));
        assert_eq!(mixer.active_clips(), 2);
        assert_eq!(mixer.remaining_frames(), 4);
        let (left, right) = mixer.render(4);
        for i in 0..4 {
            assert!((left[i] - soft_clip(0.3)).abs() < 1e-6);
            assert!((right[i] - soft_clip(0.3)).abs() < 1e-6);
        }
        assert!(mixer.is_empty());
        // Strong overlap saturates smoothly instead of clipping hard.
        assert!(mixer.play(&[2.0; 2], &[2.0; 2]));
        assert!(mixer.play(&[2.0; 2], &[2.0; 2]));
        let (left, _) = mixer.render(2);
        assert!(left.iter().all(|&v| v <= 1.0 && v > 0.9));
    }

    #[test]
    fn mixer_render_into_respects_buffer_lengths_and_keeps_remainder() {
        let mut mixer = HapticMixer::default();
        assert!(mixer.play(&[0.1; 4], &[0.1; 4]));
        let mut left = [9.0f32; 3];
        let mut right = [9.0f32; 5];
        mixer.render_into(&mut left, &mut right);
        assert!((left[0] - soft_clip(0.1)).abs() < 1e-6);
        assert_eq!(right[3], 9.0, "frames beyond the shorter buffer are untouched");
        assert_eq!(right[4], 9.0);
        assert_eq!(mixer.remaining_frames(), 1);
        let mut left = [0.0f32; 2];
        let mut right = [0.0f32; 2];
        mixer.render_into(&mut left, &mut right);
        assert!((left[0] - soft_clip(0.1)).abs() < 1e-6);
        assert_eq!(left[1], 0.0);
        assert!(mixer.is_empty());

        // Mismatched channel lengths are padded with silence to the longer one.
        assert!(mixer.play_owned(vec![0.25, 0.25, 0.25], vec![0.5]));
        assert_eq!(mixer.remaining_frames(), 3);
        let (left, right) = mixer.render(3);
        assert!((left[2] - soft_clip(0.25)).abs() < 1e-6);
        assert_eq!(right[1], 0.0);
        assert_eq!(right[2], 0.0);
    }

    #[test]
    fn mixer_evicts_the_oldest_clip_when_full() {
        let mut mixer = HapticMixer::with_max_clips(48_000, 1);
        assert!(mixer.play(&[0.5, 0.5], &[0.5, 0.5]));
        assert!(mixer.play(&[0.1, 0.1], &[0.1, 0.1]));
        assert_eq!(mixer.active_clips(), 1);
        let (left, _) = mixer.render(2);
        assert!((left[0] - soft_clip(0.1)).abs() < 1e-6, "oldest clip was evicted");
        let mut disabled = HapticMixer::with_max_clips(48_000, 0);
        assert!(!disabled.play(&[0.1], &[0.1]));
        assert!(!disabled.play_cue(HapticCue::ScrollTick, 1.0));
        assert!(disabled.is_empty());
    }

    #[test]
    fn mixer_synthesizes_cues_at_its_own_rate_and_drains_them() {
        let mut mixer = HapticMixer::new(48_000);
        assert!(mixer.play_cue(HapticCue::MicOpen, 0.8));
        assert_eq!(mixer.active_clips(), 1);
        let remaining = mixer.remaining_frames();
        assert!(remaining > 1_000, "MicOpen is about 150 ms");
        let (left, right) = mixer.render(remaining);
        assert!(rms(&left) > 0.02);
        assert!(peak(&left).max(peak(&right)) <= 1.0);
        assert!(mixer.is_empty());
        // A different sample rate produces a proportionally shorter cue.
        let mut low_rate = HapticMixer::new(24_000);
        assert!(low_rate.play_cue(HapticCue::MicOpen, 0.8));
        assert!(low_rate.remaining_frames() < remaining);
        let low_frames = low_rate.remaining_frames();
        let (low_left, _) = low_rate.render(low_frames);
        assert!(peak(&low_left) > 0.1);
    }

    #[test]
    fn mixer_gain_commands_and_clear_work() {
        let mut mixer = HapticMixer::default();
        mixer.apply(MixerCommand::SetGain(0.5));
        assert_eq!(mixer.gain(), 0.5);
        mixer.apply(MixerCommand::Play {
            left: vec![0.4, 0.4],
            right: vec![0.4, 0.4],
        });
        let (left, _) = mixer.render(2);
        assert!((left[0] - soft_clip(0.2)).abs() < 1e-6, "master gain scales the clip");
        mixer.apply(MixerCommand::SetGain(-4.0));
        assert_eq!(mixer.gain(), 0.0);
        mixer.apply(MixerCommand::SetGain(f32::INFINITY));
        assert_eq!(mixer.gain(), 0.0);
        mixer.set_gain(1.0);
        mixer.apply(MixerCommand::PlayCue {
            cue: HapticCue::TestPulse,
            gain: 1.0,
        });
        assert_eq!(mixer.active_clips(), 1);
        mixer.apply(MixerCommand::Stop);
        assert!(mixer.is_empty());
        mixer.play(&[0.1; 4], &[0.1; 4]);
        mixer.stop_all();
        assert!(mixer.is_empty());
    }

    #[test]
    fn haptic_types_are_thread_friendly() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<HapticMixer>();
        assert_send_sync::<HapticCue>();
        assert_send_sync::<MixerCommand>();
    }

    #[test]
    fn mixer_render_into_sanitizes_malformed_clips_and_gains() {
        fn check(left: &[f32], right: &[f32]) {
            for &sample in left.iter().chain(right.iter()) {
                assert!(sample.is_finite(), "non-finite output sample {sample:?}");
                assert!(
                    (-1.0..=1.0).contains(&sample),
                    "output sample outside [-1, 1]: {sample:?}"
                );
            }
        }

        // Non-finite clip samples are treated as silence (0.0), not as ±1 or NaN.
        let mut mixer = HapticMixer::default();
        assert!(mixer.play(
            &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN],
            &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN],
        ));
        let (left, right) = mixer.render(4);
        check(&left, &right);
        assert!(left.iter().all(|&v| v == 0.0), "malformed samples must be silent: {left:?}");
        assert!(right.iter().all(|&v| v == 0.0), "{right:?}");

        // Extreme finite samples stay finite and bounded.
        assert!(mixer.play(
            &[f32::MAX, f32::MIN, f32::MAX, f32::NAN],
            &[f32::MIN, f32::MAX, f32::NAN, f32::MAX],
        ));
        let (left, right) = mixer.render(4);
        check(&left, &right);
        assert_eq!(left[3], 0.0, "the NaN sample is silent");
        assert_eq!(right[2], 0.0);

        // Accumulation overflow (two huge finite clips on the same frame) is reset to 0.
        let mut mixer = HapticMixer::new(48_000);
        assert!(mixer.play(&[f32::MAX; 2], &[f32::MAX; 2]));
        assert!(mixer.play(&[f32::MAX; 2], &[f32::MAX; 2]));
        let (left, right) = mixer.render(2);
        check(&left, &right);
        assert_eq!(left, vec![0.0, 0.0]);
        assert_eq!(right, vec![0.0, 0.0]);

        // A huge but finite master gain overflowing the final product is reset safely too.
        let mut mixer = HapticMixer::new(48_000);
        mixer.set_gain(f32::MAX);
        assert!(mixer.play(
            &[2.0, -2.0, 2.0, f32::NAN],
            &[2.0, -2.0, f32::INFINITY, 2.0],
        ));
        let (left, right) = mixer.render(4);
        check(&left, &right);
        assert!(left.iter().all(|&v| v == 0.0), "overflowing final product is zeroed: {left:?}");
        assert!(right.iter().all(|&v| v == 0.0), "{right:?}");

        // Caller buffers containing garbage are zeroed before mixing, and synthesized cues
        // remain bounded even with an extreme gain.
        let mut mixer = HapticMixer::new(48_000);
        assert!(mixer.play(&[0.5; 4], &[0.5; 4]));
        let mut left = [f32::NAN; 4];
        let mut right = [f32::INFINITY; 4];
        mixer.render_into(&mut left, &mut right);
        check(&left, &right);
        let mut mixer = HapticMixer::new(48_000);
        mixer.set_gain(f32::MAX);
        assert!(mixer.play_cue(HapticCue::WallClick, f32::MAX));
        let frames = mixer.remaining_frames();
        let (left, right) = mixer.render(frames);
        check(&left, &right);
        assert!(mixer.is_empty());
    }

    #[test]
    fn cue_names_and_serde_use_snake_case() {
        for cue in HapticCue::ALL {
            let json = serde_json::to_string(&cue).unwrap();
            assert_eq!(json, format!("\"{}\"", cue.name()));
            assert_eq!(serde_json::from_str::<HapticCue>(&json).unwrap(), cue);
        }
        assert_eq!(HapticCue::ALL.len(), 7);
        let all = serde_json::to_value(HapticCue::ALL).unwrap();
        assert!(all.as_array().unwrap().iter().any(|v| v == "mic_open"));
        assert!(all.as_array().unwrap().iter().any(|v| v == "wall_click"));
    }
}
