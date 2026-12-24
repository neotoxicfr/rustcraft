//! Trident in hand: held only when it may be used, then, for one that carries its holder instead of
//! flying off (riptide), the push of its release. The game's client moves its own player; the
//! server only learns it from the movement packets that follow.

use rc_proto_v777::item::ItemStack;

#[cfg(test)]
mod rain_tests; // which worlds let the rain carry a riptide trident

/// Ticks a trident is held at least before its release does something.
const READY_TICKS: i32 = 10;

/// What decides whether a trident is drawn, then whether its release carries the player.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TridentUse {
    /// Push of the release, 0 for a trident that flies off.
    pub strength: f32,
    /// The next point of damage breaks it.
    pub about_to_break: bool,
    /// The player is in water or under the rain.
    pub wet: bool,
}

impl TridentUse {
    /// The trident may be drawn: not about to break, and in water or rain for riptide.
    pub(crate) fn may_ready(self) -> bool {
        !self.about_to_break && (self.strength <= 0.0 || self.wet)
    }

    /// Push given to the player by a release after `held` ticks; `None` when it stays where it is.
    pub(crate) fn push(self, held: i32, riding: bool) -> Option<f32> {
        (held >= READY_TICKS && !self.about_to_break && self.strength > 0.0 && self.wet && !riding)
            .then_some(self.strength)
    }
}

impl crate::App {
    fn trident_use(&self, trident: &ItemStack) -> TridentUse {
        TridentUse {
            strength: self.spin_strength(trident),
            about_to_break: self.held_facts(Some(trident)).about_to_break(),
            wet: self.in_water_or_rain(),
        }
    }

    pub(super) fn may_ready_trident(&self, trident: &ItemStack) -> bool {
        self.trident_use(trident).may_ready()
    }

    fn spin_strength(&self, trident: &ItemStack) -> f32 {
        crate::item_regs::spin_attack_strength(
            self.component_ids.of("enchantments").and_then(|id| trident.component(id)),
        )
    }

    /// Release of the trident in `hand` after `held` ticks: riptide throws the player along its
    /// gaze, off the ground first. The sound and the pose come from the server.
    pub(super) fn release_trident(&mut self, hand: usize, held: i32) {
        let Some(trident) = self.hand_stack(hand) else { return };
        let Some(strength) = self.trident_use(trident).push(held, !self.moves_freely()) else { return };
        (self.player.yaw, self.player.pitch) = (self.yaw, self.pitch);
        let shift = self.sneak_key();
        let colliders = crate::entity_motion::colliders(&self.entities, None, Some(self.player.pos[1]));
        let world = crate::GridWorld {
            grid: &self.world.grid,
            min_y: self.world.min_y,
            height: self.world.height,
            t: &self.phys,
            border: &self.weather.border,
            colliders: &colliders,
            movers: Some(&self.block_entities),
            noclip: None,
            palette_prefilter: crate::grid_world::palette_prefilter(),
        };
        self.player.riptide(strength, shift, &world, &self.phys);
    }

    /// The player touches water, or rain falls on its feet or on the top of its box.
    fn in_water_or_rain(&self) -> bool {
        if self.player.water_height > 0.0 {
            return true;
        }
        let view =
            crate::environ::WorldView { grid: &self.world.grid, min_y: self.world.min_y, height: self.world.height };
        let top = self.player.bounding_box().max[1];
        rained_on(&self.env.env, self.player.pos, top, |p| self.weather.rain_reaches(&view, p))
    }
}

/// It rains in this world, and the rain `reaches` the block of the feet or that of the `top`.
fn rained_on(env: &rc_env::Env, [x, y, z]: [f64; 3], top: f64, reaches: impl Fn([i32; 3]) -> bool) -> bool {
    env.raining() && [y, top].iter().any(|&y| reaches([x, y, z].map(|v| v.floor() as i32)))
}
