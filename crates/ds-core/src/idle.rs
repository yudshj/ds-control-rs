//! Idle detection for the automatic controller power-off.
//!
//! The controller counts as used while a button is down, a finger is on the touchpad, or a
//! stick or trigger is away from rest. The engine also counts any report the mapper turned
//! into an action, so a push just past the user's own deadzone is use as well. Motion sensors
//! are ignored: a controller lying on a desk still reports sensor noise, and being carried
//! around is not use.

use std::time::{Duration, Instant};

use crate::protocol::InputState;

/// Shortest and longest idle time accepted from `preferences.json`, in minutes.
pub const IDLE_POWER_OFF_MIN_MINUTES: u32 = 1;
pub const IDLE_POWER_OFF_MAX_MINUTES: u32 = 240;
pub const IDLE_POWER_OFF_DEFAULT_MINUTES: u32 = 10;

/// Per axis. A resting stick may sit a little off centre; this is past ordinary drift.
const STICK_MOVING: f64 = 0.18;
const TRIGGER_MOVING: f64 = 0.06;

/// Whether a stick or trigger is away from rest.
pub fn is_moving(state: &InputState) -> bool {
    state.left_x.abs() > STICK_MOVING
        || state.left_y.abs() > STICK_MOVING
        || state.right_x.abs() > STICK_MOVING
        || state.right_y.abs() > STICK_MOVING
        || state.l2 > TRIGGER_MOVING
        || state.r2 > TRIGGER_MOVING
}

/// Whether this input report shows the user operating the controller.
pub fn is_user_activity(state: &InputState) -> bool {
    !state.buttons.is_empty() || state.touch.iter().any(|point| point.active) || is_moving(state)
}

/// The idle time after which the controller powers off, or `None` when the feature is off.
/// Out-of-range minutes are clamped.
pub fn idle_power_off_timeout(enabled: bool, minutes: u32) -> Option<Duration> {
    enabled.then(|| {
        let minutes = minutes.clamp(IDLE_POWER_OFF_MIN_MINUTES, IDLE_POWER_OFF_MAX_MINUTES);
        Duration::from_secs(u64::from(minutes) * 60)
    })
}

/// What [`IdleWatch::tick`] needs to know about the moment.
#[derive(Debug, Clone, Copy)]
pub struct IdleInput {
    /// A power-off could be sent now: a Bluetooth controller is connected and none is under way.
    pub eligible: bool,
    /// The microphone or the speaker is in use.
    pub busy: bool,
    pub timeout: Option<Duration>,
}

/// Remembers when the controller was last used and decides when to power it off.
#[derive(Debug, Clone, Copy)]
pub struct IdleWatch {
    since: Instant,
}

impl IdleWatch {
    pub fn new(now: Instant) -> Self {
        Self { since: now }
    }

    /// Record use, or anything else that must restart the countdown.
    pub fn touch(&mut self, now: Instant) {
        self.since = now;
    }

    pub fn idle_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.since)
    }

    /// True once the controller has been idle for the whole timeout. Never true without one.
    pub fn expired(&self, now: Instant, timeout: Option<Duration>) -> bool {
        timeout.is_some_and(|limit| self.idle_for(now) >= limit)
    }

    /// True when the controller should be powered off now.
    ///
    /// The countdown runs only while a power-off is possible and nothing is using the
    /// controller. It restarts when this returns true, so a failed attempt waits a whole
    /// timeout before the next one.
    pub fn tick(&mut self, now: Instant, input: IdleInput) -> bool {
        if !input.eligible || input.busy {
            self.touch(now);
            return false;
        }
        if !self.expired(now, input.timeout) {
            return false;
        }
        self.touch(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_profile;
    use crate::mapper::InputMapper;
    use crate::protocol::Buttons;

    const TEN_MINUTES: Option<Duration> = Some(Duration::from_secs(600));

    fn idle(timeout: Option<Duration>) -> IdleInput {
        IdleInput { eligible: true, busy: false, timeout }
    }

    #[test]
    fn a_resting_controller_is_idle_even_with_drift_and_sensor_noise() {
        let mut state = InputState::default();
        assert!(!is_user_activity(&state));
        state.left_x = 0.1;
        state.right_y = -0.15;
        state.l2 = 0.05;
        state.gyro = [40.0, -12.0, 3.0];
        state.accel = [0.3, 0.8, 0.4];
        assert!(!is_user_activity(&state));
    }

    #[test]
    fn buttons_touch_sticks_and_triggers_count_as_use() {
        let with = |edit: fn(&mut InputState)| {
            let mut state = InputState::default();
            edit(&mut state);
            is_user_activity(&state)
        };
        assert!(with(|s| s.buttons = Buttons::CROSS));
        assert!(with(|s| s.buttons = Buttons::MUTE));
        assert!(with(|s| s.touch[1].active = true));
        assert!(with(|s| s.l2 = 0.1));
        assert!(with(|s| s.r2 = 1.0));
        assert!(with(|s| s.left_x = -0.2));
        assert!(with(|s| s.right_y = 0.25));
    }

    /// The engine counts mapper output as use. That is only safe if a resting controller
    /// produces none, and only useful if a light push the raw thresholds miss produces some.
    #[test]
    fn mapper_output_separates_a_resting_stick_from_a_light_push() {
        let profile = default_profile();
        let events = |edit: fn(&mut InputState)| {
            let mut mapper = InputMapper::new();
            let mut state = InputState::default();
            edit(&mut state);
            (0..2000).map(|_| mapper.process(&state, &profile, 0.0075).events.len()).sum::<usize>()
        };
        assert_eq!(events(|_| {}), 0);
        assert_eq!(events(|s| s.left_x = 0.05), 0, "drift inside the deadzone");
        let light_push = |s: &mut InputState| s.left_x = 0.16;
        let mut state = InputState::default();
        light_push(&mut state);
        assert!(!is_user_activity(&state), "below the raw threshold");
        assert!(events(light_push) > 0, "but the pointer is moving");
    }

    #[test]
    fn timeout_follows_the_switch_and_clamps_minutes() {
        assert_eq!(idle_power_off_timeout(false, 10), None);
        assert_eq!(idle_power_off_timeout(true, 10), TEN_MINUTES);
        assert_eq!(idle_power_off_timeout(true, 0), Some(Duration::from_secs(60)));
        assert_eq!(idle_power_off_timeout(true, u32::MAX), Some(Duration::from_secs(240 * 60)));
    }

    #[test]
    fn watch_expires_after_the_timeout_and_restarts_on_touch() {
        let start = Instant::now();
        let mut watch = IdleWatch::new(start);
        assert!(!watch.expired(start + Duration::from_secs(599), TEN_MINUTES));
        assert!(watch.expired(start + Duration::from_secs(600), TEN_MINUTES));
        assert!(!watch.expired(start + Duration::from_secs(100_000), None));
        watch.touch(start + Duration::from_secs(590));
        assert!(!watch.expired(start + Duration::from_secs(600), TEN_MINUTES));
        assert_eq!(watch.idle_for(start), Duration::ZERO, "a clock behind the last use is not idle");
    }

    #[test]
    fn tick_fires_once_per_timeout() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut watch = IdleWatch::new(start);
        assert!(!watch.tick(at(599), idle(TEN_MINUTES)));
        assert!(watch.tick(at(600), idle(TEN_MINUTES)));
        // The attempt may have failed: the next one is a whole timeout away.
        assert!(!watch.tick(at(601), idle(TEN_MINUTES)));
        assert!(!watch.tick(at(1199), idle(TEN_MINUTES)));
        assert!(watch.tick(at(1200), idle(TEN_MINUTES)));
        assert!(!watch.tick(at(100_000), idle(None)), "switched off");
    }

    #[test]
    fn tick_holds_the_countdown_at_zero_while_busy_or_ineligible() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut watch = IdleWatch::new(start);
        let busy = IdleInput { busy: true, ..idle(TEN_MINUTES) };
        let usb = IdleInput { eligible: false, ..idle(TEN_MINUTES) };
        // An hour with the microphone open, then an hour over USB: never fires.
        for secs in (0..3600).step_by(30) {
            assert!(!watch.tick(at(secs), busy));
        }
        for secs in (3600..7200).step_by(30) {
            assert!(!watch.tick(at(secs), usb));
        }
        // The full timeout starts only when that ends.
        assert!(!watch.tick(at(7170 + 599), idle(TEN_MINUTES)));
        assert!(watch.tick(at(7170 + 600), idle(TEN_MINUTES)));
    }
}
