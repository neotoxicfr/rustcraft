//! The arm swing of a player as the server keeps it: when a swing may start (left clicks, uses,
//! items thrown) and who is shown it.

use rc_client::{EntityEvent, Event};

use crate::mobs::brains::InteractSwing;
use crate::player::Stack;
use crate::server::Server;

/// Swing of an item thrown by hand: a whack of 6 ticks, whatever the item.
const THROW: [u8; 2] = [1, 6];

/// The swing running on a player's arm: ticks since its start, and the ticks it lasts with the
/// effects the player had then.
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

    /// One tick later; `None` once the swing is over.
    fn a_tick_later(self) -> Option<ArmSwing> {
        (self.ticks <= self.duration).then_some(ArmSwing { ticks: self.ticks + 1, ..self })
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
        if self.mobs.arm.is_some_and(ArmSwing::busy) {
            return false;
        }
        let [kind, duration] = animation.map(Into::into);
        self.mobs.arm = Some(ArmSwing { ticks: 0, duration: self.swing_duration(duration) });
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

    /// Ticks a swing of `duration` ticks lasts for the current player: shorter with Haste or
    /// Conduit Power (the stronger of the two), otherwise longer with Mining Fatigue.
    fn swing_duration(&self, duration: i32) -> i32 {
        let fx = &self.life.fx;
        match (fx.amp("minecraft:haste").max(fx.amp("minecraft:conduit_power")), fx.amp("minecraft:mining_fatigue")) {
            (Some(faster), _) => duration - (1 + faster),
            (None, Some(slower)) => duration + (1 + slower) * 2,
            (None, None) => duration,
        }
    }
}
