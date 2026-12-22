//! The arm swing of a player or a mob as the server keeps it: when a swing may start (left clicks, uses,
//! items thrown) and who is shown it.

use rc_client::{EntityEvent, Event};

use crate::mobs::brains::InteractSwing;
use crate::mobs::mob::Mob;
use crate::player::Stack;
use crate::server::Server;

/// Swing of an item thrown by hand: a whack of 6 ticks, whatever the item.
const THROW: [u8; 2] = [1, 6];

/// The swing running on an arm: ticks since its start, and the ticks it lasts with the effects its
/// owner had then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmSwing {
    ticks: i32,
    duration: i32,
}

impl ArmSwing {
    /// The first half of a swing keeps another from starting, except in its very first tick.
    fn busy(self) -> bool {
        self.ticks > 0 && self.ticks <= self.duration / 2
    }

    /// Starts a swing of `duration` ticks on `arm`, unless a swing keeps it busy; true if started.
    fn start(arm: &mut Option<ArmSwing>, duration: i32) -> bool {
        if arm.is_some_and(ArmSwing::busy) {
            return false;
        }
        *arm = Some(ArmSwing { ticks: 0, duration });
        true
    }

    /// One tick later; `None` once the swing is over.
    fn a_tick_later(self) -> Option<ArmSwing> {
        (self.ticks <= self.duration).then_some(ArmSwing { ticks: self.ticks + 1, ..self })
    }
}

impl Mob {
    /// One tick of the swing of this mob's arm.
    pub(crate) fn arm_swing_tick(&mut self) {
        if let Some(arm) = self.arm.as_deref_mut() {
            match arm.a_tick_later() {
                Some(later) => *arm = later,
                None => self.arm = None,
            }
        }
    }
}

impl Server {
    /// One tick of the current player's swing.
    pub(crate) fn arm_swing_tick(&mut self) {
        self.mobs.arm = self.mobs.arm.and_then(ArmSwing::a_tick_later);
    }

    /// The current player swings the arm of `hand` (0 main, 1 off hand) with `animation` (kind,
    /// ticks), unless a swing keeps it busy; true if the swing started. Shown to the players who
    /// see the current player, and to that player too with `to_self` (their client did not foresee
    /// it).
    pub(crate) fn swing_arm(&mut self, hand: i32, animation: [impl Into<i32>; 2], to_self: bool) -> bool {
        let [kind, duration] = animation.map(Into::into);
        let lasts = swing_duration(duration, |effect| self.life.fx.amp(effect));
        if !ArmSwing::start(&mut self.mobs.arm, lasts) {
            return false;
        }
        let swing = EntityEvent::Swing { id: self.player_id, hand: i32::from(hand != 0), kind, duration };
        if to_self {
            self.send_to_current(Event::Entity(swing.clone()));
        }
        if self.lan.is_some() {
            self.send_to_observers_of_current_player(Event::Entity(swing));
        }
        true
    }

    /// [`Self::swing_arm`], which restarts the attack charge when the swing started.
    pub(crate) fn swing_and_restart_charge(&mut self, hand: i32, animation: [u8; 2], to_self: bool) {
        if self.swing_arm(hand, animation, to_self) {
            self.mobs.attack_ticker = 0;
        }
    }

    /// A left click: the main hand swings with the held item's attack animation, and the attack
    /// charge restarts even when the arm was busy.
    pub(crate) fn punch(&mut self) {
        let animation = self.attack_animation(self.slots[36 + self.held as usize].as_ref());
        self.swing_arm(0, animation, false);
        self.mobs.attack_ticker = 0;
    }

    /// The swing after a successful right click or use of `hand`, as [`InteractSwing`] says, with
    /// the interact animation of the stack `used` (as it was before the use).
    pub(crate) fn swing_after_use(&mut self, hand: i32, used: Option<&Stack>) {
        let to_self = match self.mobs.interaction_swing {
            InteractSwing::Predicted => false,
            InteractSwing::ServerOnly => true,
            InteractSwing::None => return,
        };
        self.swing_and_restart_charge(hand, self.interact_animation(used), to_self);
    }

    /// The swing after a successful use of `hand` on a block. The game tries it twice for one
    /// click, and a swing in its first tick does not keep another from starting: one that starts is
    /// shown twice.
    pub(crate) fn swing_after_block_use(&mut self, hand: i32, used: Option<&Stack>) {
        self.swing_after_use(hand, used);
        self.swing_after_use(hand, used);
    }

    /// Item leaving the player's hand or menus in front of them, with the arm swing of a throw.
    /// `predicted`: the player's client threw it too and already swung.
    pub(crate) fn drop_from_player(&mut self, stack: Stack, predicted: bool) {
        self.swing_arm(0, THROW, !predicted);
        self.drop_from_player_with(stack, false);
    }

    /// Mob `m` swings the arm of `hand` (0 main, 1 off hand) with `animation` (kind, ticks), by the
    /// same rule as a player's, and those who see it are shown the swing if it started.
    pub(crate) fn mob_swing_arm(&self, m: &mut Mob, hand: i32, [kind, duration]: [i32; 2]) {
        let effects = &m.x.effects;
        let lasts = swing_duration(duration, |id| effects.iter().find(|e| e.id == id).map(|e| e.amp));
        let mut arm = m.arm.as_deref().copied();
        if ArmSwing::start(&mut arm, lasts) {
            m.arm = arm.map(Box::new);
            let _ = self.send(Event::Entity(EntityEvent::Swing { id: m.id, hand, kind, duration }));
        }
    }
}

/// Ticks a swing of `duration` ticks lasts for an owner whose effects have the levels `amp`:
/// shorter with Haste or Conduit Power (the stronger of the two), otherwise longer with Mining
/// Fatigue.
fn swing_duration(duration: i32, amp: impl Fn(&str) -> Option<i32>) -> i32 {
    match (amp("minecraft:haste").max(amp("minecraft:conduit_power")), amp("minecraft:mining_fatigue")) {
        (Some(faster), _) => duration - (1 + faster),
        (None, Some(slower)) => duration + (1 + slower) * 2,
        (None, None) => duration,
    }
}
