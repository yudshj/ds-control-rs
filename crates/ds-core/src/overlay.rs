//! L1 shortcut HUD: what to show and when. Pure logic; the window lives in the app crate.

use std::time::{Duration, Instant};

use serde::Serialize;

use crate::config::{Action, Binding, GestureKind, InputId, Language};

/// L1 must stay down this long before the HUD appears, so quick combos never flash it.
pub const REVEAL_DELAY: Duration = Duration::from_millis(140);
/// A combo fired before the reveal shows the user already knows the key: wait this much longer.
pub const PARTNER_GRACE: Duration = Duration::from_millis(320);
/// Fade-out length. The window is ordered out one frame later.
pub const FADE_OUT: Duration = Duration::from_millis(100);
const ORDER_OUT_SLACK: Duration = Duration::from_millis(20);
/// Extra bindings are laid out in rows of this many.
pub const EXTRA_COLUMNS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlaySlot {
    /// The partner's own place in one of the two diamonds.
    Diamond,
    /// The application-switcher badge in the header.
    Header,
    /// The rows below the diamonds.
    Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OverlayBinding {
    pub id: String,
    pub partner: InputId,
    pub slot: OverlaySlot,
    pub action: Action,
}

/// Payload of `ds://l1-overlay`. Always a complete snapshot, never a delta.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OverlaySnapshot {
    pub visible: bool,
    pub language: Language,
    pub active_partners: Vec<InputId>,
    pub extra_rows: usize,
    pub bindings: Vec<OverlayBinding>,
}

fn has_diamond_slot(input: InputId) -> bool {
    input.is_dpad()
        || matches!(
            input,
            InputId::Cross | InputId::Circle | InputId::Square | InputId::Triangle
        )
}

/// An L1 chord worth opening the HUD for. The application switcher alone is not.
pub fn is_overlay_shortcut(binding: &Binding) -> bool {
    binding.gesture == GestureKind::Chord
        && binding.input == InputId::L1
        && binding
            .chord_with
            .is_some_and(|partner| partner != InputId::L1)
        && !matches!(binding.action, Action::None | Action::AppSwitcher)
}

/// Classify every L1 chord of a profile, in profile order.
pub fn overlay_bindings(bindings: &[Binding]) -> Vec<OverlayBinding> {
    let mut out: Vec<OverlayBinding> = Vec::new();
    for binding in bindings {
        if binding.gesture != GestureKind::Chord || binding.input != InputId::L1 {
            continue;
        }
        let Some(partner) = binding.chord_with else {
            continue;
        };
        if partner == InputId::L1 || matches!(binding.action, Action::None) {
            continue;
        }
        let wanted = if binding.action.is_app_switcher() {
            OverlaySlot::Header
        } else if has_diamond_slot(partner) {
            OverlaySlot::Diamond
        } else {
            OverlaySlot::Extra
        };
        // A second binding for an occupied place still fires, so it is listed below.
        let taken = out.iter().any(|other| {
            other.slot == wanted && (wanted == OverlaySlot::Header || other.partner == partner)
        });
        out.push(OverlayBinding {
            id: binding.id.clone(),
            partner,
            slot: if taken { OverlaySlot::Extra } else { wanted },
            action: binding.action.clone(),
        });
    }
    out
}

pub fn extra_rows(bindings: &[OverlayBinding]) -> usize {
    bindings
        .iter()
        .filter(|binding| binding.slot == OverlaySlot::Extra)
        .count()
        .div_ceil(EXTRA_COLUMNS)
}

/// Window operations requested by [`OverlayGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayCommand {
    /// Place the window on the pointer's screen, fully transparent, and render the content.
    Arm,
    /// Animate in.
    Reveal,
    /// Only the highlighted partners changed.
    Update,
    /// Animate out.
    Conceal,
    /// Remove the window from the screen at once.
    OrderOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    Arming {
        reveal_at: Instant,
    },
    Shown,
    Fading {
        out_at: Instant,
    },
}

/// Everything the gate needs to know about the current engine tick.
#[derive(Debug, Clone, Copy)]
pub struct OverlayInput<'a> {
    pub l1_down: bool,
    /// Connected, desktop control on, not in game passthrough, same bindings as when armed,
    /// and there is something to show.
    pub allowed: bool,
    /// The ⌘Tab application switcher is open.
    pub switching: bool,
    /// Partners whose chord is firing right now.
    pub active: &'a [InputId],
}

/// Decides when the HUD appears. One L1 press shows it at most once.
#[derive(Debug, Clone, Default)]
pub struct OverlayGate {
    phase: Phase,
    /// This L1 press may no longer show the HUD.
    spent: bool,
    l1_down: bool,
    active: Vec<InputId>,
}

impl OverlayGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// True while the content captured at `Arm` is in use.
    pub fn is_engaged(&self) -> bool {
        matches!(self.phase, Phase::Arming { .. } | Phase::Shown)
    }

    pub fn is_visible(&self) -> bool {
        self.phase == Phase::Shown
    }

    pub fn active(&self) -> &[InputId] {
        &self.active
    }

    /// When [`Self::tick`] must run again even without new input.
    pub fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Arming { reveal_at } => Some(reveal_at),
            Phase::Fading { out_at } => Some(out_at),
            Phase::Idle | Phase::Shown => None,
        }
    }

    pub fn tick(&mut self, now: Instant, input: OverlayInput<'_>) -> Option<OverlayCommand> {
        let pressed = input.l1_down && !self.l1_down;
        self.l1_down = input.l1_down;
        if !input.l1_down {
            self.spent = false;
        }
        let blocked = !input.allowed || input.switching;
        if input.l1_down && blocked {
            self.spent = true;
        }

        if pressed && !blocked {
            self.phase = Phase::Arming {
                reveal_at: now + REVEAL_DELAY,
            };
            self.active = input.active.to_vec();
            if !self.active.is_empty() {
                self.phase = Phase::Arming {
                    reveal_at: now + PARTNER_GRACE,
                };
            }
            return Some(OverlayCommand::Arm);
        }

        let keep = input.l1_down && !self.spent;
        match self.phase {
            Phase::Idle => None,
            Phase::Arming { .. } if !keep => {
                self.phase = Phase::Idle;
                self.active.clear();
                Some(OverlayCommand::OrderOut)
            }
            Phase::Arming { reveal_at } => {
                let fired = input.active.iter().any(|id| !self.active.contains(id));
                self.active = input.active.to_vec();
                if fired {
                    self.phase = Phase::Arming {
                        reveal_at: reveal_at.max(now + PARTNER_GRACE),
                    };
                    None
                } else if now >= reveal_at {
                    self.phase = Phase::Shown;
                    Some(OverlayCommand::Reveal)
                } else {
                    None
                }
            }
            Phase::Shown if !keep => {
                self.phase = Phase::Fading {
                    out_at: now + FADE_OUT + ORDER_OUT_SLACK,
                };
                self.active.clear();
                Some(OverlayCommand::Conceal)
            }
            Phase::Shown if self.active != input.active => {
                self.active = input.active.to_vec();
                Some(OverlayCommand::Update)
            }
            Phase::Shown => None,
            Phase::Fading { out_at } if now >= out_at => {
                self.phase = Phase::Idle;
                Some(OverlayCommand::OrderOut)
            }
            Phase::Fading { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_bindings;

    struct Rig {
        gate: OverlayGate,
        start: Instant,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                gate: OverlayGate::new(),
                start: Instant::now(),
            }
        }
        fn at(&mut self, ms: u64, l1: bool, active: &[InputId]) -> Option<OverlayCommand> {
            self.full(ms, l1, active, true, false)
        }
        fn full(
            &mut self,
            ms: u64,
            l1_down: bool,
            active: &[InputId],
            allowed: bool,
            switching: bool,
        ) -> Option<OverlayCommand> {
            self.gate.tick(
                self.start + Duration::from_millis(ms),
                OverlayInput {
                    l1_down,
                    allowed,
                    switching,
                    active,
                },
            )
        }
    }

    #[test]
    fn holding_reveals_and_releasing_fades() {
        let mut rig = Rig::new();
        assert_eq!(rig.at(0, true, &[]), Some(OverlayCommand::Arm));
        assert_eq!(rig.at(139, true, &[]), None);
        assert_eq!(rig.at(140, true, &[]), Some(OverlayCommand::Reveal));
        assert_eq!(rig.at(200, true, &[InputId::Cross]), Some(OverlayCommand::Update));
        assert_eq!(rig.at(210, true, &[InputId::Cross]), None);
        assert_eq!(rig.at(260, true, &[]), Some(OverlayCommand::Update));
        assert_eq!(rig.at(300, false, &[]), Some(OverlayCommand::Conceal));
        assert_eq!(rig.at(419, false, &[]), None);
        assert_eq!(rig.at(420, false, &[]), Some(OverlayCommand::OrderOut));
        assert_eq!(rig.gate.deadline(), None);
    }

    #[test]
    fn quick_combos_never_reveal() {
        let mut rig = Rig::new();
        rig.at(0, true, &[]);
        assert_eq!(rig.at(80, true, &[InputId::Cross]), None);
        // Past 140 ms with the combo already fired: still quiet.
        assert_eq!(rig.at(200, true, &[InputId::Cross]), None);
        assert_eq!(rig.at(230, false, &[]), Some(OverlayCommand::OrderOut));
        // Holding on after a quick combo does reveal eventually.
        rig.at(1000, true, &[]);
        rig.at(1080, true, &[InputId::Cross]);
        assert_eq!(rig.at(1399, true, &[]), None);
        assert_eq!(rig.at(1400, true, &[]), Some(OverlayCommand::Reveal));
    }

    #[test]
    fn switcher_and_blocks_spend_the_press() {
        let mut rig = Rig::new();
        rig.at(0, true, &[]);
        rig.at(140, true, &[]);
        assert_eq!(rig.full(200, true, &[], true, true), Some(OverlayCommand::Conceal));
        assert_eq!(rig.at(320, true, &[]), Some(OverlayCommand::OrderOut));
        // Switcher cancelled while L1 is still down: stay hidden until the next press.
        assert_eq!(rig.at(900, true, &[]), None);
        rig.at(1000, false, &[]);
        assert_eq!(rig.at(1100, true, &[]), Some(OverlayCommand::Arm));
        // Before the reveal, any block removes the invisible window at once.
        assert_eq!(rig.full(1150, true, &[], false, false), Some(OverlayCommand::OrderOut));
        // Unblocking with L1 still down does not arm.
        assert_eq!(rig.at(1200, true, &[]), None);
    }

    #[test]
    fn pressing_again_during_the_fade_rearms() {
        let mut rig = Rig::new();
        rig.at(0, true, &[]);
        rig.at(140, true, &[]);
        rig.at(200, false, &[]);
        assert_eq!(rig.at(240, true, &[]), Some(OverlayCommand::Arm));
        // The old order-out must not hide the new presentation.
        assert_eq!(rig.at(321, true, &[]), None);
        assert_eq!(rig.at(380, true, &[]), Some(OverlayCommand::Reveal));
    }

    #[test]
    fn default_profile_fills_both_diamonds_and_the_header() {
        let list = overlay_bindings(&default_bindings());
        let count = |slot| list.iter().filter(|b| b.slot == slot).count();
        assert_eq!(count(OverlaySlot::Diamond), 8);
        assert_eq!(count(OverlaySlot::Header), 1);
        assert_eq!(count(OverlaySlot::Extra), 0);
        assert_eq!(extra_rows(&list), 0);
    }

    #[test]
    fn custom_and_duplicate_bindings_are_never_dropped() {
        let mut bindings = default_bindings();
        for partner in [InputId::L3, InputId::R2, InputId::Cross] {
            bindings.push(Binding::chord(InputId::L1, partner, Action::key_tap("F5")));
        }
        bindings.push(Binding::chord(InputId::L1, InputId::Mute, Action::None));
        bindings.push(Binding::chord(InputId::R2, InputId::Cross, Action::ToggleMic));
        let list = overlay_bindings(&bindings);
        assert_eq!(list.len(), 12);
        assert_eq!(extra_rows(&list), 1);
    }
}
