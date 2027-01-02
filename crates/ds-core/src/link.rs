//! Keeps a Bluetooth controller on the 7.5 ms link, and checks that it really is.
//!
//! macOS puts a new controller on a 15 ms link. The helper can ask for 7.5 ms, but a request
//! that arrives while the system is still changing the link is refused and never retried, and
//! the system may move the link back later. At 15 ms the microphone stream arrives in gaps.
//!
//! The link interval cannot be read directly, so this watches how many reports the controller
//! sends per second: about 133 at 7.5 ms, about 67 at 15 ms. When the rate stays low the
//! request is released and made again.

use std::time::{Duration, Instant};

/// Wait this long after the controller appears before the first request. macOS changes the
/// link about 50 ms after the controller shows up; a request during that change is refused.
const SETTLE: Duration = Duration::from_millis(600);
/// The link passes through a transition after a request; do not measure during it.
const GRACE: Duration = Duration::from_millis(400);
const WINDOW: Duration = Duration::from_secs(1);
/// Between releasing a refused request and making it again.
const RETRY_GAP: Duration = Duration::from_millis(300);
/// Requests made again after the first, before waiting for [`COOLDOWN_MIN`].
const MAX_RETRIES: u32 = 3;
/// Slow windows in a row before a working link is judged to have dropped back.
const SLOW_WINDOWS: u32 = 2;
const COOLDOWN_MIN: Duration = Duration::from_secs(30);
const COOLDOWN_MAX: Duration = Duration::from_secs(600);
/// Reports per second at or above which the link is at 7.5 ms.
///
/// A 15 ms link carries at most 67 reports a second (58 to 65 measured), a 7.5 ms link about
/// 125. Radio interference can hold a 7.5 ms link near 95 for seconds; asking again does
/// not help that and costs a trip through 15 ms, so the line sits just above what 15 ms
/// can reach rather than halfway.
pub const FAST_LINK_MIN_RATE: f64 = 80.0;

/// What the engine must tell the helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkCommand {
    /// Ask for the 7.5 ms link.
    Hold,
    /// Withdraw the request.
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStatus {
    /// No Bluetooth controller, or no helper to ask.
    Released,
    /// Connected; waiting before the first request.
    Settling,
    /// Requested; measuring whether it took effect.
    Checking,
    /// Measured at 7.5 ms.
    Fast,
    /// Released after a failed request; about to ask again.
    Retrying,
    /// Still slow after every retry; the request stands and the next round is scheduled.
    Slow,
}

#[derive(Debug, Clone, Copy)]
pub struct LinkInput {
    /// A Bluetooth controller is connected and the helper is reachable.
    pub wanted: bool,
    /// Reports received from the controller over Bluetooth so far.
    pub reports: u64,
}

#[derive(Debug, Clone, Copy)]
enum State {
    Released,
    Settling { until: Instant },
    Checking { retries: u32 },
    Fast { slow_windows: u32 },
    Retrying { until: Instant, retries: u32 },
    Slow { retry_at: Instant },
}

#[derive(Debug, Clone)]
pub struct FastLinkGate {
    state: State,
    /// Start of the current measuring window and the report count then.
    baseline: Option<(Instant, u64)>,
    measure_after: Option<Instant>,
    last_rate: Option<f64>,
    cooldown: Duration,
}

impl Default for FastLinkGate {
    fn default() -> Self {
        Self::new()
    }
}

impl FastLinkGate {
    pub fn new() -> Self {
        Self { state: State::Released, baseline: None, measure_after: None, last_rate: None, cooldown: COOLDOWN_MIN }
    }

    pub fn status(&self) -> LinkStatus {
        match self.state {
            State::Released => LinkStatus::Released,
            State::Settling { .. } => LinkStatus::Settling,
            State::Checking { .. } => LinkStatus::Checking,
            State::Fast { .. } => LinkStatus::Fast,
            State::Retrying { .. } => LinkStatus::Retrying,
            State::Slow { .. } => LinkStatus::Slow,
        }
    }

    /// The link was measured at 7.5 ms and has not been seen to drop since.
    pub fn is_fast(&self) -> bool {
        matches!(self.state, State::Fast { .. })
    }

    /// Reports per second over the latest complete window.
    pub fn last_rate(&self) -> Option<f64> {
        self.last_rate
    }

    /// When `tick` must run again even if nothing else wakes the caller.
    pub fn deadline(&self) -> Option<Instant> {
        match self.state {
            State::Settling { until } | State::Retrying { until, .. } => Some(until),
            _ => None,
        }
    }

    /// Forget everything. The caller withdraws the request itself.
    pub fn release(&mut self) {
        *self = Self::new();
    }

    pub fn tick(&mut self, now: Instant, input: LinkInput) -> Option<LinkCommand> {
        if !input.wanted {
            if matches!(self.state, State::Released) {
                return None;
            }
            self.release();
            return Some(LinkCommand::Release);
        }
        match self.state {
            State::Released => {
                self.state = State::Settling { until: now + SETTLE };
                self.baseline = Some((now, input.reports));
                self.measure_after = None;
                None
            }
            State::Settling { until } => {
                if now < until {
                    return None;
                }
                // The rate before the request, for the log: what 15 ms looks like.
                self.last_rate = self.baseline.and_then(|(from, count)| rate(from, count, now, input.reports));
                Some(self.request(now, 0))
            }
            State::Checking { retries } => {
                let rate = self.measure(now, input.reports)?;
                if rate >= FAST_LINK_MIN_RATE {
                    self.state = State::Fast { slow_windows: 0 };
                    self.cooldown = COOLDOWN_MIN;
                    None
                } else if retries < MAX_RETRIES {
                    Some(self.retry(now, retries + 1))
                } else {
                    self.state = State::Slow { retry_at: now + self.cooldown };
                    self.cooldown = (self.cooldown * 2).min(COOLDOWN_MAX);
                    None
                }
            }
            State::Fast { slow_windows } => {
                let rate = self.measure(now, input.reports)?;
                if rate >= FAST_LINK_MIN_RATE {
                    self.state = State::Fast { slow_windows: 0 };
                    None
                } else if slow_windows + 1 < SLOW_WINDOWS {
                    self.state = State::Fast { slow_windows: slow_windows + 1 };
                    None
                } else {
                    Some(self.retry(now, 1))
                }
            }
            State::Retrying { until, retries } => (now >= until).then(|| self.request(now, retries)),
            State::Slow { retry_at } => {
                if self.measure(now, input.reports).is_some_and(|rate| rate >= FAST_LINK_MIN_RATE) {
                    // The system moved the link by itself.
                    self.state = State::Fast { slow_windows: 0 };
                    self.cooldown = COOLDOWN_MIN;
                    return None;
                }
                (now >= retry_at).then(|| self.retry(now, 1))
            }
        }
    }

    fn request(&mut self, now: Instant, retries: u32) -> LinkCommand {
        self.state = State::Checking { retries };
        self.baseline = None;
        self.measure_after = Some(now + GRACE);
        LinkCommand::Hold
    }

    fn retry(&mut self, now: Instant, retries: u32) -> LinkCommand {
        self.state = State::Retrying { until: now + RETRY_GAP, retries };
        LinkCommand::Release
    }

    /// The rate over a window that has just ended, if one has.
    fn measure(&mut self, now: Instant, reports: u64) -> Option<f64> {
        if self.measure_after.is_some_and(|after| now < after) {
            return None;
        }
        let Some((from, count)) = self.baseline else {
            self.baseline = Some((now, reports));
            return None;
        };
        let elapsed = now.saturating_duration_since(from);
        if elapsed < WINDOW {
            return None;
        }
        self.baseline = Some((now, reports));
        // A window this long means the caller stalled or the Mac slept: not a measurement.
        if elapsed > WINDOW * 2 {
            return None;
        }
        let rate = rate(from, count, now, reports)?;
        self.last_rate = Some(rate);
        Some(rate)
    }
}

fn rate(from: Instant, count: u64, now: Instant, reports: u64) -> Option<f64> {
    let seconds = now.saturating_duration_since(from).as_secs_f64();
    // A count that went down is a restarted counter.
    (seconds > 0.0 && reports >= count).then(|| (reports - count) as f64 / seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drives a gate in 10 ms steps with a controller reporting at a chosen rate.
    struct Bench {
        gate: FastLinkGate,
        now: Instant,
        start: Instant,
        reports: f64,
        wanted: bool,
        commands: Vec<(u64, LinkCommand)>,
    }

    impl Bench {
        fn new() -> Self {
            let now = Instant::now();
            Self { gate: FastLinkGate::new(), now, start: now, reports: 0.0, wanted: true, commands: Vec::new() }
        }

        /// Milliseconds since the start.
        fn at(&self) -> u64 {
            self.now.duration_since(self.start).as_millis() as u64
        }

        fn run(&mut self, millis: u64, rate: f64) {
            for _ in 0..millis / 10 {
                self.now += Duration::from_millis(10);
                self.reports += rate / 100.0;
                let input = LinkInput { wanted: self.wanted, reports: self.reports as u64 };
                if let Some(command) = self.gate.tick(self.now, input) {
                    self.commands.push((self.at(), command));
                }
            }
        }

        fn take(&mut self) -> Vec<(u64, LinkCommand)> {
            std::mem::take(&mut self.commands)
        }
    }

    use LinkCommand::{Hold, Release};

    #[test]
    fn asks_once_the_link_has_settled_and_confirms_the_rate() {
        let mut bench = Bench::new();
        bench.run(590, 67.0);
        assert_eq!(bench.gate.status(), LinkStatus::Settling);
        assert!(bench.take().is_empty(), "no request while macOS is still setting the link up");
        bench.run(30, 67.0);
        assert_eq!(bench.take(), vec![(610, Hold)]);
        assert!((50.0..80.0).contains(&bench.gate.last_rate().unwrap()), "the rate before the request");
        assert!(!bench.gate.is_fast(), "requested is not confirmed");
        bench.run(1500, 133.0);
        assert!(bench.gate.is_fast());
        assert!((125.0..140.0).contains(&bench.gate.last_rate().unwrap()));
        bench.run(60_000, 133.0);
        assert!(bench.take().is_empty());
        assert!(bench.gate.is_fast());
    }

    #[test]
    fn a_refused_request_is_released_and_made_again() {
        let mut bench = Bench::new();
        bench.run(610, 67.0);
        assert_eq!(bench.take(), vec![(610, Hold)]);
        // The first request was refused: the rate stays at 15 ms. The second one works.
        bench.run(1500, 67.0);
        let commands = bench.take();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].1, Release);
        bench.run(400, 67.0);
        let commands = bench.take();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].1, Hold);
        bench.run(1500, 133.0);
        assert!(bench.gate.is_fast());
        assert!(bench.take().is_empty());
    }

    #[test]
    fn gives_up_after_the_retries_and_tries_again_later_less_and_less_often() {
        let mut bench = Bench::new();
        let run_until_slow = |bench: &mut Bench| {
            // Leave the current cool-down first, if in one.
            while bench.gate.status() == LinkStatus::Slow {
                bench.run(10, 67.0);
            }
            while bench.gate.status() != LinkStatus::Slow {
                bench.run(10, 67.0);
                assert!(bench.at() < 600_000, "never gave up");
            }
            bench.take().into_iter().map(|(_, command)| command).collect::<Vec<_>>()
        };
        assert_eq!(run_until_slow(&mut bench), vec![Hold, Release, Hold, Release, Hold, Release, Hold]);
        assert!(!bench.gate.is_fast());

        // Nothing for the first cool-down, then one more round of three requests.
        bench.run(29_000, 67.0);
        assert!(bench.take().is_empty());
        assert_eq!(run_until_slow(&mut bench), vec![Release, Hold, Release, Hold, Release, Hold]);

        // The second cool-down is twice as long.
        bench.run(59_000, 67.0);
        assert!(bench.take().is_empty());
        bench.run(2000, 67.0);
        assert_eq!(bench.take().first().map(|(_, command)| *command), Some(Release));
    }

    #[test]
    fn a_link_that_drops_back_is_requested_again() {
        let mut bench = Bench::new();
        bench.run(3000, 133.0);
        assert!(bench.gate.is_fast());
        bench.take();
        // One bad second is radio trouble, not a changed link.
        bench.run(1000, 67.0);
        bench.run(3000, 133.0);
        assert!(bench.take().is_empty());
        assert!(bench.gate.is_fast());
        // Two in a row is the link at 15 ms.
        bench.run(2500, 67.0);
        assert!(!bench.gate.is_fast());
        bench.run(500, 67.0);
        let commands: Vec<_> = bench.take().into_iter().map(|(_, command)| command).collect();
        assert_eq!(commands, vec![Release, Hold]);
        bench.run(1500, 133.0);
        assert!(bench.gate.is_fast());
    }

    #[test]
    fn a_slow_link_that_recovers_by_itself_needs_no_request() {
        let mut bench = Bench::new();
        bench.run(12_000, 67.0);
        assert_eq!(bench.gate.status(), LinkStatus::Slow);
        bench.take();
        bench.run(2500, 133.0);
        assert!(bench.gate.is_fast());
        assert!(bench.take().is_empty());
    }

    #[test]
    fn a_fast_link_slowed_by_interference_is_left_alone() {
        let mut bench = Bench::new();
        bench.run(3000, 133.0);
        assert!(bench.gate.is_fast());
        bench.take();
        // Seen on the real controller: 94 reports a second while the link was still at 7.5 ms.
        bench.run(20_000, 94.0);
        assert!(bench.gate.is_fast());
        assert!(bench.take().is_empty());
    }

    #[test]
    fn disconnecting_releases_once_and_reconnecting_starts_over() {
        let mut bench = Bench::new();
        bench.run(3000, 133.0);
        bench.take();
        bench.wanted = false;
        bench.run(500, 0.0);
        assert_eq!(bench.take().into_iter().map(|(_, command)| command).collect::<Vec<_>>(), vec![Release]);
        assert_eq!(bench.gate.status(), LinkStatus::Released);
        assert_eq!(bench.gate.deadline(), None);

        bench.wanted = true;
        let reconnected = bench.at();
        bench.run(1000, 67.0);
        let commands = bench.take();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].1, Hold);
        assert!(commands[0].0 - reconnected >= 600, "settles again after every connection");
    }

    #[test]
    fn never_wanted_sends_nothing() {
        let mut bench = Bench::new();
        bench.wanted = false;
        bench.run(5000, 133.0);
        assert!(bench.take().is_empty());
    }

    #[test]
    fn a_stalled_caller_is_not_mistaken_for_a_slow_link() {
        let mut bench = Bench::new();
        bench.run(3000, 133.0);
        assert!(bench.gate.is_fast());
        bench.take();
        // The Mac sleeps for a minute, twice: no reports, and no ticks either.
        for _ in 0..2 {
            bench.now += Duration::from_secs(60);
            bench.run(3000, 133.0);
        }
        assert!(bench.take().is_empty());
        assert!(bench.gate.is_fast());
    }

    #[test]
    fn a_restarted_report_counter_is_not_a_measurement() {
        let mut bench = Bench::new();
        bench.run(3000, 133.0);
        bench.take();
        bench.reports = 0.0;
        bench.run(3000, 133.0);
        assert!(bench.take().is_empty());
        assert!(bench.gate.is_fast());
    }

    #[test]
    fn deadline_covers_the_waits_that_nothing_else_wakes() {
        let mut bench = Bench::new();
        bench.run(10, 67.0);
        assert_eq!(bench.gate.deadline(), Some(bench.start + Duration::from_millis(10) + SETTLE));
        bench.run(2200, 67.0);
        assert_eq!(bench.gate.status(), LinkStatus::Retrying);
        assert!(bench.gate.deadline().is_some());
        bench.run(400, 67.0);
        assert_eq!(bench.gate.status(), LinkStatus::Checking);
        assert_eq!(bench.gate.deadline(), None);
    }
}
