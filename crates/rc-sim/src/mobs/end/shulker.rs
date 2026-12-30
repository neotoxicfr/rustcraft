//! Shulker (F15): attached to a block face, immobile (position snapped to the block center),
//! opening 0..100 that grows the box outward and pushes entities, armor + 20 when it closes,
//! homing bullet shooting, teleportation (5 tries at ±8), duplication when a bullet hits it
//! open, gaze computed in the plane of the attach face.

use super::super::goals::{Goal, TBase, Who};
use super::super::mob::{Ent, Mob};
use super::super::mth::{atan2, rotate_towards, sin};
use super::super::species::Kind;
use super::goals::EGoal;
use crate::blocks::rules::BlockReader;
use crate::blocks::Dir;
use crate::server::Server;

/// Step of a direction (game order: down, up, north, south, west, east).
pub fn step(d: i32) -> [i32; 3] {
    Dir::from_index(d as usize).step()
}

/// Opposite direction.
pub fn opposite(d: i32) -> i32 {
    d ^ 1
}

/// Physical opening: 0.5 − sin((0.5 + a)·π)·0.5.
pub fn physical_peek(a: f32) -> f32 {
    0.5 - sin((0.5 + a) * std::f32::consts::PI) * 0.5
}

/// Box between two openings of a shulker of side `size`.
pub fn progress_delta_box(size: f64, dir: i32, from: f32, to: f32, pos: [f64; 3]) -> rc_physics::Aabb {
    let b = rc_physics::lid::zone(dir as u8, from, to, [0.0; 3]);
    rc_physics::Aabb {
        min: std::array::from_fn(|k| b.min[k] * size + pos[k]),
        max: std::array::from_fn(|k| b.max[k] * size + pos[k]),
    }
}

/// Box for a given opening.
pub fn progress_box(size: f64, dir: i32, to: f32, pos: [f64; 3]) -> rc_physics::Aabb {
    progress_delta_box(size, dir, -1.0, to, pos)
}

/// Current box.
pub fn bbox(m: &Mob) -> rc_physics::Aabb {
    progress_box(m.scale, opposite(m.end.attach), physical_peek(m.end.peek_amount), m.pos())
}

/// Eye height: 0.5, stretched by the opening when it is placed on the ground.
pub fn eye_height(m: &Mob) -> f64 {
    let open = if m.end.attach == 0 { m.end.peek_amount.max(0.0) } else { 0.0 };
    f64::from(0.5 * (1.0 + open) * m.scale as f32)
}

/// Snapped position: block center, y rounded.
pub fn snap(p: [f64; 3]) -> [f64; 3] {
    [p[0].floor() + 0.5, (p[1] + 0.5).floor(), p[2].floor() + 0.5]
}

/// `m` is asked to ride something, accepted or not: a shulker lets go of its face (down again).
pub fn asked_to_ride(m: &mut Mob) {
    if m.kind == Kind::Shulker {
        m.end.attach = 0;
    }
}

/// `m` rides nothing any more: the body of a shulker, turned by its vehicle, faces south again.
pub fn got_off(m: &mut Mob) {
    if m.kind == Kind::Shulker {
        m.body_yaw = 0.0;
    }
}

pub fn register_goals(m: &mut Mob) {
    let g = &mut m.goals;
    let t = &mut m.targets;
    g.add(1, EGoal::LookAtPlayer { at: None, time: 0 }.wrap());
    g.add(4, EGoal::Attack { time: 0 }.wrap());
    g.add(7, EGoal::Peek { time: 0 }.wrap());
    g.add(8, super::super::surface::look_around());
    t.add(1, Goal::HurtBy { base: TBase::new(true, false), alert: true, stamp: 0 });
    t.add(2, super::super::surface::nearest(Who::Player, true, 10));
    t.add(3, super::super::surface::nearest(Who::Enemy, true, 10)); // only in a team (`defends`)
}

/// Its third target goal, the nearest enemy of any species, plays only for a shulker of a team.
pub fn defends(s: &Server, m: &Mob) -> bool {
    m.kind != Kind::Shulker || s.team_name_of(m.uuid).is_some()
}

/// How far around its box it looks for that enemy: `follow` along its face, 4 away from it.
pub fn defense_reach(m: &Mob, follow: f64) -> [f64; 3] {
    let axis = Dir::from_index(m.end.attach as usize).step().map(|s| s != 0);
    axis.map(|away| if away { 4.0 } else { follow })
}

/// "Forward" and "right" vectors of the attach face plane (rotation of the opposite face
/// applied to south, normal × forward).
fn frame(attach: i32) -> ([f64; 3], [f64; 3]) {
    match opposite(attach) {
        1 => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        0 => ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        3 => ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        2 => ([0.0, -1.0, 0.0], [-1.0, 0.0, 0.0]),
        4 => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
        _ => ([0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
    }
}

/// Shulker gaze control: yaw computed in the attach plane, pitch always 0, head never brought
/// back toward the body.
pub fn look_control(m: &mut Mob) {
    m.pitch = 0.0;
    if m.look.cooldown > 0 {
        m.look.cooldown -= 1;
        let w = m.look.wanted;
        let out = [w[0] - m.pos()[0], w[1] - m.eye_y(), w[2] - m.pos()[2]];
        let (fwd, right) = frame(m.end.attach);
        let dr = (right[0] * out[0] + right[1] * out[1] + right[2] * out[2]) as f32;
        let df = (fwd[0] * out[0] + fwd[1] * out[1] + fwd[2] * out[2]) as f32;
        if dr.abs() > 1.0e-5 || df.abs() > 1.0e-5 {
            let y =
                (atan2(f64::from(-dr), f64::from(df)) * f64::from(180.0f32) / f64::from(std::f32::consts::PI)) as f32;
            m.head_yaw = rotate_towards(m.head_yaw, y, m.look.y_max);
        }
        m.pitch = rotate_towards(m.pitch, 0.0, m.look.x_max);
    } else {
        m.head_yaw = rotate_towards(m.head_yaw, m.body_yaw, 10.0);
    }
}

/// A mob that passes through everything: the lids place it as is, or leave it alone. Not the vex:
/// it only does during its own tick.
fn without_physics(m: &Mob) -> bool {
    m.kind == Kind::EnderDragon
}

/// Push of a body by a lid; without physics, a shulker box (`boxed`) places it as is.
fn shove_body(
    b: &mut rc_physics::body::Body,
    d: [f64; 3],
    boxed: bool,
    w: &dyn rc_physics::World,
    t: &rc_physics::Tables,
    k: rc_physics::body::Heft,
) {
    if b.no_physics && boxed {
        b.pos = std::array::from_fn(|i| b.pos[i] + d[i]);
    } else {
        b.shove(d, w, t, k);
    }
}

impl Server {
    /// Full face of a state in a direction (collision shape).
    fn face_full(&self, s: u32, d: Dir) -> bool {
        let info = self.view().info(s);
        let m = self.bs.t.face_masks.get(info.collision as usize).map_or([0; 4], |m| m[d as usize]);
        m.iter().all(|&w| w == u64::MAX)
    }

    /// The shulker `m`'s free-room test of the box: blocks, border, the other solid entities
    /// (shulkers, still happy ghasts) touching it.
    fn shulker_free(&self, m: &Mob, b: &rc_physics::Aabb) -> bool {
        self.room_free(self.room_for_mob(m), b)
    }

    /// Free cell, full support face on the attach side, room to open
    /// completely.
    pub(crate) fn shulker_can_stay(&self, m: &Mob, target: [i32; 3], face: i32) -> bool {
        if !self.is_air(target) {
            let blocked = !(self.bname(target) == "minecraft:moving_piston" && target == m.block_pos());
            if blocked {
                return false;
            }
        }
        let s = step(face);
        let support = [target[0] + s[0], target[1] + s[1], target[2] + s[2]];
        if !self.chunks.get(&(support[0] >> 4, support[2] >> 4)).is_some_and(Option::is_some) {
            return false;
        }
        let toward = Dir::from_index(opposite(face) as usize);
        if !(self.face_full(self.get(support), toward) && self.lid_keeps_face(support, toward)) {
            return false;
        }
        let c = [f64::from(target[0]) + 0.5, f64::from(target[1]), f64::from(target[2]) + 0.5];
        let mut b = progress_box(m.scale, opposite(face), 1.0, c);
        b.min = b.min.map(|v| v + 1.0e-6);
        b.max = b.max.map(|v| v - 1.0e-6);
        self.shulker_free(m, &b)
    }

    /// First face (game order) where it can stay.
    fn shulker_attachable(&self, m: &Mob, target: [i32; 3]) -> Option<i32> {
        (0..6).find(|&d| self.shulker_can_stay(m, target, d))
    }

    /// Requested opening: "covered" armor (+20) when it closes,
    /// opening and closing sounds.
    pub(crate) fn shulker_set_peek(&mut self, m: &mut Mob, amount: i32) {
        m.attrs.armor.remove_mod("minecraft:covered");
        if amount == 0 {
            m.attrs.armor.set_perm_mod("minecraft:covered", 20.0, 0);
            self.mob_sound(m, "minecraft:entity.shulker.close", 1.0, 1.0);
            self.mob_game_event(m, "minecraft:container_close");
        } else {
            self.mob_sound(m, "minecraft:entity.shulker.open", 1.0, 1.0);
            self.mob_game_event(m, "minecraft:container_open");
        }
        m.end.peek = amount;
    }

    /// End of the tick (a shulker's tick after `super.tick`): new attach if needed,
    /// opening advancing by 0.05 toward the target, entities pushed.
    pub(crate) fn shulker_post_tick(&mut self, m: &mut Mob) {
        if m.mount.vehicle.is_none() && !self.shulker_can_stay(m, m.block_pos(), m.end.attach) {
            match self.shulker_attachable(m, m.block_pos()) {
                Some(d) => m.end.attach = d,
                None => {
                    self.shulker_teleport(m);
                }
            }
        }
        // Standing on brittle ice, it wears it like someone walking there.
        let below = [m.block_pos()[0], m.block_pos()[1] - 1, m.block_pos()[2]];
        if m.end.attach == 0 && self.bname(below) == "minecraft:brittle_ice" {
            self.step_on_block(below, false, Some(m.kind));
        }
        m.end.peek_o = m.end.peek_amount;
        let target = m.end.peek as f32 * 0.01;
        let cur = m.end.peek_amount;
        if cur == target {
            return;
        }
        m.end.peek_amount =
            if cur > target { (cur - 0.05).clamp(target, 1.0) } else { (cur + 0.05).clamp(0.0, target) };
        // Push of the entities in the zone the opening sweeps this tick.
        let (now, old) = (physical_peek(m.end.peek_amount), physical_peek(m.end.peek_o));
        let dir = opposite(m.end.attach);
        let push = (now - old) * m.scale as f32;
        if push <= 0.0 {
            return;
        }
        let area = progress_delta_box(m.scale, dir, old, now, m.pos());
        let s = step(dir).map(|v| f64::from(v as f32 * push));
        self.shulker_shove(Some(m), &area, s);
    }

    /// Entities whose box touches `area`, moved by `d` with their collisions (an ordinary
    /// movement, not a piston one), dying mobs included; what hangs on a block falls with its
    /// item. The players too, whose clients open the lid by themselves (`entity_motion.rs`).
    ///
    /// By the shulker `m`: not the other shulkers, nor what has no physics (dragon, shulker
    /// bullet, weightless stand…), nor what rides the same root vehicle as it. By a shulker box
    /// (`None`): everything but what ignores pistons; a shulker teleports instead of moving, what
    /// has no physics is placed as is.
    pub(crate) fn shulker_shove(&mut self, m: Option<&Mob>, area: &rc_physics::Aabb, d: [f64; 3]) {
        use rc_physics::body::Heft;
        for i in 0..self.mobs.list.len() {
            let hit = self.mobs.list.get(i).is_some_and(|o| {
                !o.removed
                    && o.touches(area)
                    && m.is_none_or(|m| {
                        o.id != m.id && o.kind != Kind::Shulker && !without_physics(o) && !self.same_root(m, o)
                    })
            });
            if !hit {
                continue;
            }
            let Some(mut o) = self.mobs.list.take(i) else { continue };
            if o.kind == Kind::Shulker {
                self.shulker_teleport(&mut o);
            } else if without_physics(&o) {
                o.add_pos(d);
            } else {
                let moved = self.mob_move(&mut o, d);
                o.track.replay(moved);
            }
            self.mobs.list.put(i, o);
        }
        if !self.carts.list.is_empty() {
            // A minecart never rides: it shares the shulker's root vehicle only when it is it.
            let root = m.map(|m| self.root_of(m.id, m.mount.vehicle));
            for i in 0..self.carts.list.len() {
                let hit = self.carts.list[i]
                    .as_ref()
                    .is_some_and(|c| !c.removed && Some(c.id) != root && c.bbox().intersects(area));
                if !hit {
                    continue;
                }
                let Some(mut c) = self.carts.list[i].take() else { continue };
                self.cart_move(&mut c, d);
                self.carts.list[i] = Some(c);
            }
        }
        let boxed = m.is_none();
        let lid = m.map(bbox);
        for i in 0..self.proj.list.len() {
            if self.proj.list[i].removed || !self.proj.list[i].bbox().intersects(area) {
                continue;
            }
            self.with_projectile_out_of_slot(i, |s, p| s.proj_shove(p, d, lid.as_ref()));
        }
        for i in 0..self.proj.hooks.len() {
            if !self.proj.hooks[i].as_ref().is_some_and(|h| !h.p.removed && h.p.bbox().intersects(area)) {
                continue;
            }
            let Some(mut h) = self.proj.hooks[i].take() else { continue };
            self.proj_shove(&mut h.p, d, lid.as_ref());
            self.proj.hooks[i] = Some(h);
        }
        for id in self.crystals_touching(area) {
            self.crystal_move(id, d, false);
        }
        let mut ents = std::mem::take(&mut self.bs.entities.list);
        let mut drops = std::mem::take(&mut self.life.drops);
        let mut orbs = std::mem::take(&mut self.life.orbs);
        // Each body moves with the collisions of its own free-room test, as when it moves by
        // itself: a neighbouring shulker's box stops it.
        for e in ents.iter_mut().filter(|e| !e.removed && Self::entity_box(e).intersects(area)) {
            let w = self.world_for_room(Self::room_for_object(e.id, e.pos));
            let mut b = self.body_of(e);
            shove_body(&mut b, d, boxed, &w, &self.phys, Heft::BLOCK);
            Self::put_body(e, b);
        }
        for x in drops.iter_mut().filter(|x| !x.is_removed() && x.body.bounding_box().intersects(area)) {
            let w = self.world_for_room(Self::room_for_object(x.id, x.pos));
            let b = &mut x.body;
            (b.pos, b.vel, b.on_ground) = (x.pos, x.vel, x.on_ground);
            shove_body(b, d, boxed, &w, &self.phys, Heft::ITEM);
            (x.pos, x.vel, x.on_ground) = (b.pos, b.vel, b.on_ground);
        }
        for x in orbs.iter_mut().filter(|x| !x.is_removed() && x.body.bounding_box().intersects(area)) {
            let w = self.world_for_room(Self::room_for_object(x.id, x.pos));
            let b = &mut x.body;
            (b.pos, b.vel, b.on_ground) = (x.pos, x.vel, x.on_ground);
            shove_body(b, d, boxed, &w, &self.phys, Heft::ORB);
            (x.pos, x.vel, x.on_ground) = (b.pos, b.vel, b.on_ground);
        }
        self.bs.entities.list = ents;
        self.life.drops = drops;
        self.life.orbs = orbs;
        self.deco_shove(area, d, boxed);
        self.shove_players(area, d);
    }

    /// 5 tries at ±8 on each axis (entity random); empty cell,
    /// above the bottom of the world, without collision, with an attachable face outside
    /// `shulker_does_not_teleport_to`. True if teleported.
    pub(crate) fn shulker_teleport(&mut self, m: &mut Mob) -> bool {
        if m.no_ai || !m.alive() {
            return false;
        }
        let old = m.block_pos();
        for _ in 0..5 {
            let dx = m.rng.next_int_bound(17) - 8;
            let dy = m.rng.next_int_bound(17) - 8;
            let dz = m.rng.next_int_bound(17) - 8;
            let t = [old[0] + dx, old[1] + dy, old[2] + dz];
            if t[1] <= self.dim.height.min_y || !Self::block_in_border(self.border_bounds(), t) || !self.is_air(t) {
                continue;
            }
            let b = rc_physics::Aabb {
                min: [f64::from(t[0]) + 1.0e-6, f64::from(t[1]) + 1.0e-6, f64::from(t[2]) + 1.0e-6],
                max: [f64::from(t[0] + 1) - 1.0e-6, f64::from(t[1] + 1) - 1.0e-6, f64::from(t[2] + 1) - 1.0e-6],
            };
            if !self.shulker_free(m, &b) {
                continue;
            }
            let Some(d) = self.shulker_attachable(m, t) else { continue };
            let s = step(d);
            let support = [t[0] + s[0], t[1] + s[1], t[2] + s[2]];
            if self.tag_id(crate::tag_bits::TagId::ShulkerDoesNotTeleportTo, self.view().block(self.get(support))) {
                continue;
            }
            // Off its vehicle, and its own riders off it, before it goes.
            self.eject_passengers(m);
            if !self.mob_leave_vehicle(m) && m.mount.vehicle.take().is_some() {
                got_off(m);
            }
            m.end.attach = d;
            self.mob_sound(m, "minecraft:entity.shulker.teleport", 1.0, 1.0);
            m.set_pos([f64::from(t[0]) + 0.5, f64::from(t[1]), f64::from(t[2]) + 0.5]);
            self.game_event_block("minecraft:teleport", old, Some(Ent::Mob(m.id)), None);
            let n = m.block_pos();
            let packed =
                (((n[0] - old[0] + 8) & 255) << 16) | (((n[1] - old[1] + 8) & 255) << 8) | ((n[2] - old[2] + 8) & 255);
            self.level_event(2016, old, packed);
            m.end.peek = 0;
            m.target = None;
            m.needs_sync = true;
            return true;
        }
        false
    }

    /// Before damage: closed, immune to arrows.
    pub(crate) fn shulker_before_hurt(&mut self, m: &Mob, ty: &str) -> Option<bool> {
        (m.end.peek == 0 && matches!(ty, "minecraft:arrow" | "minecraft:trident")).then_some(false)
    }

    /// After damage dealt: below half HP, 1 chance in 4 to teleport; otherwise
    /// hit by a shulker bullet: teleportation and duplication.
    pub(crate) fn shulker_after_hurt(&mut self, m: &mut Mob, ty: &str) {
        // Even dead, the "1 in 4" draw happens (the teleportation then fails).
        if m.health < m.max_health() * 0.5 && m.rng.next_int_bound(4) == 0 {
            self.shulker_teleport(m);
        } else if self.dmg_tag(ty, "minecraft:is_projectile")
            && self.mobs.end.direct == Some("minecraft:shulker_bullet")
        {
            self.shulker_hit_by_bullet(m);
        }
    }

    /// Open and teleported → n living shulkers within ±8 of the old
    /// box, failure with probability (n − 1)/5 (world random), otherwise a new shulker of
    /// the same color at the old position.
    fn shulker_hit_by_bullet(&mut self, m: &mut Mob) {
        let old_pos = m.pos();
        let old_box = bbox(m);
        if m.end.peek == 0 || !self.shulker_teleport(m) {
            return;
        }
        let area = rc_physics::Aabb { min: old_box.min.map(|v| v - 8.0), max: old_box.max.map(|v| v + 8.0) };
        let mut count = self.mobs.of_kind(Kind::Shulker).filter(|o| o.alive() && o.touches(&area)).count();
        if bbox(m).intersects(&area) {
            count += 1;
        }
        let failure = (count as f32 - 1.0) / 5.0;
        if self.mobs.rng.next_float() < failure {
            return;
        }
        let mut baby = self.new_mob(Kind::Shulker, old_pos, 0.0);
        // Placed without a yaw: it keeps the small one it was built with.
        baby.yaw = baby.head_yaw;
        baby.end.color = m.end.color;
        self.add_mob(baby);
    }

    /// Tick of the shulker attack goal: shoots every 20..110 ticks if the target is within 20
    /// blocks (otherwise lost).
    pub(crate) fn shulker_attack_tick(&mut self, m: &mut Mob, time: &mut i32) {
        if self.level.difficulty_id() == 0 {
            return;
        }
        *time -= 1;
        let Some(t) = m.target else { return };
        let (Some(p), Some(eye)) = (self.ent_pos(t), self.ent_eye(t)) else { return };
        self.look_at(m, [p[0], eye, p[2]], 180.0, 180.0);
        if super::super::mth::dist2(m.pos(), p) < 400.0 {
            if *time <= 0 {
                *time = 20 + m.rng.next_int_bound(10) * 20 / 2;
                let axis = m.end.attach / 2;
                self.shoot_bullet(m, t, axis);
                let pitch = (m.rng.next_float() - m.rng.next_float()) * 0.2 + 1.0;
                self.mob_sound(m, "minecraft:entity.shulker.shoot", 2.0, pitch);
            }
        } else {
            m.target = None;
        }
    }
}

/// The shulker ignores damage from another shulker for its retaliation.
pub fn ignores_attacker(s: &Server, m: &Mob, by: Ent) -> bool {
    m.kind == Kind::Shulker && matches!(by, Ent::Mob(id) if s.mob_ref(id).is_some_and(|o| o.kind == Kind::Shulker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_g3f13::{finish, open};

    /// What a lid pushes meets the other shulkers on its way, as it does when it moves by itself:
    /// an item swept up toward a second shulker (hung from a ceiling just above the opening zone)
    /// stops against its box instead of ending inside it.
    #[test]
    fn pushed_item_stops_against_the_next_shulker() {
        let (mut p, dir) = open("shulker-shove-room");
        for c in [
            "setblock 40 -57 0 minecraft:stone",
            "summon minecraft:item 40.5 -59 0.5 {Item:{id:\"minecraft:stone\",count:1}}",
        ] {
            let src = p.s.server_source();
            assert!(p.s.perform(src, c).0, "command refused: {c}");
        }
        let mut above = p.s.new_mob(Kind::Shulker, [40.5, -58.0, 0.5], 0.0);
        above.end.attach = 1;
        let top = bbox(&above);
        assert!((top.min[1] + 58.0).abs() < 1.0e-9, "second shulker box: {top:?}");
        p.s.add_mob(above);
        // The lid below sweeps the block under the second shulker (not taken from the list: it is
        // the one whose tick is running).
        let lid = p.s.new_mob(Kind::Shulker, [40.5, -60.0, 0.5], 0.0);
        let area = progress_delta_box(1.0, 1, 0.0, 1.0, lid.pos());
        p.s.shulker_shove(Some(&lid), &area, [0.0, 1.0, 0.0]);
        // The item is 0.25 high: it stops with its top at the box's floor.
        let y = p.s.life.drops[0].pos[1];
        assert!((y + 58.25).abs() < 1.0e-4, "item at {y}, not stopped under the second shulker");
        finish(p, dir);
    }
}
