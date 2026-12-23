//! Trident in hand: held only when it may be used, then, for one that carries its holder instead of
//! flying off (riptide), the push of its release. The game's client moves its own player; the
//! server only learns it from the movement packets that follow.

use rc_proto_v777::item::ItemStack;

/// Ticks a trident is held at least before its release does something.
const READY_TICKS: i32 = 10;

impl crate::App {
    /// The trident may be drawn: not about to break, and in water or rain for riptide.
    pub(super) fn may_ready_trident(&self, trident: &ItemStack) -> bool {
        !self.held_facts(Some(trident)).about_to_break()
            && (self.spin_strength(trident) <= 0.0 || self.in_water_or_rain())
    }

    fn spin_strength(&self, trident: &ItemStack) -> f32 {
        crate::item_regs::spin_attack_strength(
            self.component_ids.of("enchantments").and_then(|id| trident.component(id)),
        )
    }

    /// Release of the trident in `hand` after `held` ticks: riptide throws the player along its
    /// gaze, off the ground first. The sound and the pose come from the server.
    pub(super) fn release_trident(&mut self, hand: usize, held: i32) {
        let Some(trident) = self.hand_stack(hand).cloned() else { return };
        let strength = self.spin_strength(&trident);
        let ready = held >= READY_TICKS && !self.held_facts(Some(&trident)).about_to_break();
        if !ready || strength <= 0.0 || !self.in_water_or_rain() || !self.moves_freely() {
            return;
        }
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
        let raining = self.env.has_sky && !self.dimension.ends_with("the_end") && self.env.env.weather.rain > 0.2;
        let view =
            crate::environ::WorldView { grid: &self.world.grid, min_y: self.world.min_y, height: self.world.height };
        let [x, y, z] = self.player.pos;
        let top = self.player.bounding_box().max[1];
        raining && [y, top].iter().any(|&y| self.weather.rain_reaches(&view, [x, y, z].map(|v| v.floor() as i32)))
    }
}
