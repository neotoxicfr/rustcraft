//! Chorus fruit: 16 attempts in a cube of `diameter`,
//! descent down to a block of the tag `entities_can_teleport_to`, free spot with no liquid,
//! no block of the tag `consumable_does_not_teleport_to`; sound and particles (2017, 46).

use rc_client::{EntityEvent, Event};

use crate::server::Server;

#[cfg(test)]
#[path = "chorus_tests.rs"]
mod tests;

impl Server {
    /// Vertical bounds of the attempts: from the world bottom to the dimension's logical height.
    fn chorus_bounds(&self) -> (f64, f64) {
        let h = self.dim.height;
        let logical = self
            .dim_type_field(&self.dim.name, "logical_height")
            .and_then(|v| v.as_i64())
            .map_or(h.sections as i32 * 16, |v| v as i32);
        (f64::from(h.min_y), f64::from(h.min_y + logical - 1))
    }

    /// Directed particles (event 2017): offset bounded to ±127 per axis, then shifted by 127 so
    /// that each axis fits 8 bits (the client takes the 127 back off).
    fn chorus_trail(&self, old: [f64; 3], new: [f64; 3]) {
        let o = old.map(|v| v.floor() as i32);
        let t = new.map(|v| v.floor() as i32);
        let d = |i: usize| (t[i] - o[i]).clamp(-127, 127) + 127;
        let packed = d(0) << 16 | d(1) << 8 | d(2);
        self.level_event(2017, o, packed);
    }

    /// Random teleportation of the player; true if successful. `trail`: directed particles
    /// (`directional_particles`, true by default).
    pub(crate) fn chorus_teleport(&mut self, diameter: f64, trail: bool) -> bool {
        let (min_y, max_y) = self.chorus_bounds();
        for _ in 0..16 {
            let r = &mut self.life.rng;
            let xx = self.pos[0] + (r.next_double() - 0.5) * diameter;
            let yy = (self.pos[1] + (r.next_double() - 0.5) * diameter).clamp(min_y, max_y);
            let zz = self.pos[2] + (r.next_double() - 0.5) * diameter;
            // Passenger (mount, cushion, minecart): it dismounts first, even if no attempt
            // succeeds.
            self.player_stop_riding();
            self.player_stop_riding_cart();
            self.cushion_stand_up();
            let old = self.pos;
            if self.random_teleport(xx, yy, zz) {
                self.game_event_at("minecraft:teleport", old, Some(crate::mobs::mob::Ent::Player));
                self.play_sound("minecraft:item.chorus_fruit.teleport", 7, self.pos, 1.0, 1.0);
                if trail {
                    self.chorus_trail(old, self.pos);
                }
                self.life.vit.fall = 0.0;
                self.life.vit.impulse_reset();
                return true;
            }
        }
        false
    }

    /// Same teleportation for a mob that eats (fox): draws on its own random,
    /// fox sound (neutral category) or fruit (players), particles 46 and directed.
    pub(crate) fn chorus_teleport_mob(&mut self, m: &mut crate::mobs::mob::Mob, diameter: f64, trail: bool) -> bool {
        let (min_y, max_y) = self.chorus_bounds();
        for _ in 0..16 {
            let xx = m.pos()[0] + (m.rng.next_double() - 0.5) * diameter;
            let yy = (m.pos()[1] + (m.rng.next_double() - 0.5) * diameter).clamp(min_y, max_y);
            let zz = m.pos()[2] + (m.rng.next_double() - 0.5) * diameter;
            let old = m.pos();
            if self.mob_random_teleport(m, [xx, yy, zz], "minecraft:consumable_does_not_teleport_to") {
                self.mob_event(m, 46);
                self.game_event_at("minecraft:teleport", old, Some(crate::mobs::mob::Ent::Mob(m.id)));
                let (snd, cat) = if m.kind == crate::mobs::species::Kind::Fox {
                    ("minecraft:entity.fox.teleport", 6)
                } else {
                    ("minecraft:item.chorus_fruit.teleport", 7)
                };
                if !m.x.silent {
                    self.play_sound(snd, cat, m.pos(), 1.0, 1.0);
                }
                if trail {
                    self.chorus_trail(old, m.pos());
                }
                m.fall_distance = 0.0;
                return true;
            }
        }
        false
    }

    /// Destination of a random teleport brought back inside the world border (1e-5 short of its
    /// high sides), height unchanged: one drawn outside is not refused.
    pub(crate) fn random_teleport_inside_border(&self, to: [f64; 3]) -> [f64; 3] {
        let [west, east, north, south] = self.border_bounds();
        let e = f64::from(1.0e-5f32);
        let bring = |v: f64, lo: f64, hi: f64| if v < lo { lo } else { v.min(hi) };
        [bring(to[0], west, east - e), to[1], bring(to[2], north, south - e)]
    }

    /// The random teleportation of a mob for the player.
    fn random_teleport(&mut self, xx: f64, yy: f64, zz: f64) -> bool {
        let [xx, yy, zz] = self.random_teleport_inside_border([xx, yy, zz]);
        let mut y = yy;
        let mut p = [xx.floor() as i32, yy.floor() as i32, zz.floor() as i32];
        let c = (p[0] >> 4, p[2] >> 4);
        if !matches!(self.chunks.get(&c), Some(Some(_))) {
            return false;
        }
        while p[1] > self.dim.height.min_y {
            p[1] -= 1;
            let s = self.st(p);
            if self.chorus_block_tag(s, "minecraft:entities_can_teleport_to") {
                if self.chorus_block_tag(s, "minecraft:consumable_does_not_teleport_to") {
                    return false;
                }
                let b = self.player_pose().bbox_at([xx, y, zz], self.life.attrs.scale());
                // Like any random teleport, a test made for no entity (no border).
                let room = crate::solid_entities::RoomFor::NoEntity;
                if !self.room_free(room, &b) || self.chorus_box_liquid(&b) {
                    return false;
                }
                if self.chorus_box_tag(&b, "minecraft:consumable_does_not_teleport_to") {
                    return false;
                }
                // Its view and its momentum are kept (unlike a pearl).
                let kept = crate::dims::rel::DELTA | crate::dims::rel::ROTATION;
                self.send_relative_teleport([xx, y, zz], 0.0, 0.0, kept);
                self.life.vit.moved_once_accepted = true;
                let _ = self.send(Event::Entity(EntityEvent::Event { id: self.player_id, event: 46 }));
                return true;
            }
            y -= 1.0;
        }
        false
    }

    /// The block of state `s` carries `tag`, under its full name or without its namespace.
    pub(super) fn chorus_block_tag(&self, s: u32, tag: &str) -> bool {
        let short = tag.trim_start_matches("minecraft:");
        if !super::ProjectilePaths::current().chorus_tag_bits {
            return self.chorus_block_tag_by_name(s, tag, short);
        }
        // The state's block index, instead of the block's name searched in the whole block list
        // (a thousand string compares per cell of the descent, 16 descents per fruit).
        let block = self.data.state(s).map_or(u32::MAX, |i| u32::from(i.block));
        let mode = crate::tag_bits::mode();
        self.tag_u32(tag, block, mode) || self.tag_u32(short, block, mode)
    }

    /// Old path of `chorus_block_tag`: the block's index found from its name.
    fn chorus_block_tag_by_name(&self, s: u32, tag: &str, short: &str) -> bool {
        let block = self.data.block_of(s).map(|b| b.name.as_str()).unwrap_or("");
        let Some(bid) = self.data.blocks.iter().position(|b| b.name == block) else { return false };
        [tag, short].iter().any(|t| self.block_tags.get(*t).is_some_and(|v| v.binary_search(&(bid as u32)).is_ok()))
    }

    fn chorus_cells(b: &rc_physics::Aabb) -> impl Iterator<Item = [i32; 3]> {
        let lo = b.min.map(|v| v.floor() as i32);
        let hi = b.max.map(|v| (v - 1.0e-7).floor() as i32);
        (lo[0]..=hi[0]).flat_map(move |x| (lo[1]..=hi[1]).flat_map(move |y| (lo[2]..=hi[2]).map(move |z| [x, y, z])))
    }

    fn chorus_box_liquid(&self, b: &rc_physics::Aabb) -> bool {
        Self::chorus_cells(b).any(|p| self.phys.fluids.fluid(self.st(p)) != rc_physics::Fluid::None)
    }

    fn chorus_box_tag(&self, b: &rc_physics::Aabb, tag: &str) -> bool {
        Self::chorus_cells(b).any(|p| self.chorus_block_tag(self.st(p), tag))
    }
}
