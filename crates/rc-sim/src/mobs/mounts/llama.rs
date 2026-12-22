//! Llama: spit (`llama_spit` projectile, gravity 0.06, friction 0.99, 1 damage, does not
//! disappear when hitting an entity), caravan behind a leashed llama, trader llama
//! countdown.

use rc_client::{EntityEvent, Event};
use rc_proto_v777::entity::{AddEntity, PositionPath, PositionSync};

use super::super::jrand::JRand;
use super::super::mob::{Ent, Mob, Passenger};
use super::super::mth::{DEG, atan2, cos, dist2, sin};
use super::super::species::Kind;
use super::is_llama;
use crate::server::Server;

#[derive(Debug, Clone)]
pub struct Spit {
    pub id: i32,
    pub owner: i32,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub rng: JRand,
    pub removed: bool,
    pub left_owner: bool,
    pub tick: i32,
    /// Rank in the entity walk (`walk::next_rank`).
    pub rank: u64,
    pub(crate) kept: crate::common_fields::Kept,
}

impl Spit {
    /// Made from its identifier: a spit is never saved.
    pub(crate) fn uuid(&self) -> u128 {
        (self.id as u128) << 64 | 0x4C00_0000_0000_0000
    }
}

/// Mounts world: mounted player, spits in flight, visual lightning.
#[derive(Debug, Clone, Default)]
pub struct World {
    pub riding: super::riding::PlayerRide,
    pub spits: Vec<Spit>,
    pub bolts: Vec<super::trap::Bolt>,
}

fn rot_of(v: [f64; 3]) -> (f32, f32) {
    let k = f64::from(180.0f32 / std::f32::consts::PI);
    let yaw = (atan2(v[0], v[2]) * k) as f32;
    let pitch = (atan2(v[1], (v[0] * v[0] + v[2] * v[2]).sqrt()) * k) as f32;
    (yaw, pitch)
}

/// Box of a llama spit (0.25 × 0.25) at `p`.
pub(crate) fn spit_box(p: [f64; 3]) -> rc_physics::Aabb {
    rc_physics::Aabb { min: [p[0] - 0.125, p[1], p[2] - 0.125], max: [p[0] + 0.125, p[1] + 0.25, p[2] + 0.125] }
}

fn grow(b: &rc_physics::Aabb, m: f64) -> rc_physics::Aabb {
    rc_physics::Aabb { min: b.min.map(|v| v - m), max: b.max.map(|v| v + m) }
}

impl Server {
    /// The shooting llama, the root vehicle carrying it and all passengers of that vehicle (what
    /// the spit ignores until it has left them); empty if the llama no longer exists.
    fn spit_owner_family(&self, owner: i32) -> Vec<Passenger> {
        let Some(mut root) = self.mob_ref(owner) else { return Vec::new() };
        for _ in 0..16 {
            match root.mount.vehicle.and_then(|v| self.mob_ref(v)) {
                Some(v) => root = v,
                None => break,
            }
        }
        let mut out = vec![Passenger::Mob(root.id)];
        let mut i = 0;
        while i < out.len() && out.len() < 64 {
            if let Passenger::Mob(id) = out[i]
                && let Some(m) = self.mob_ref(id)
            {
                out.extend_from_slice(&m.mount.passengers);
            }
            i += 1;
        }
        out
    }

    /// Box of a member of the family; `None` when the spit does not meet it (gone, spectator).
    fn spit_family_box(&self, e: Passenger) -> Option<rc_physics::Aabb> {
        match e {
            Passenger::Mob(id) => self.mob_ref(id).map(Mob::bbox),
            Passenger::Player(id) if id == self.player_id => (self.game_mode != 3).then(|| self.player_aabb()),
            Passenger::Player(id) => {
                self.lan_player(id).and_then(|(_, _, bbox, _, game_mode)| (game_mode != 3).then_some(bbox))
            }
        }
    }

    /// Start in front of the mouth, aim at a third of the target's height,
    /// speed 1.5, inaccuracy 10; spit sound (llama's random).
    pub(crate) fn llama_spit(&mut self, m: &mut Mob, target: Ent) {
        let (Some(tp), Some(tb)) = (self.ent_pos(target), self.ent_bbox(target)) else { return };
        self.next_entity += 1;
        let id = self.next_entity;
        let mut rng = JRand::from_time(i64::from(id));
        let reach = f64::from(m.width() + 1.0) * 0.5;
        let start = [
            m.pos()[0] - reach * f64::from(sin(m.body_yaw * DEG)),
            m.eye_y() - f64::from(0.1f32),
            m.pos()[2] + reach * f64::from(cos(m.body_yaw * DEG)),
        ];
        let xd = tp[0] - m.pos()[0];
        let yd = tb.min[1] + (tb.max[1] - tb.min[1]) * 0.333_333_333_333_333_3 - start[1];
        let zd = tp[2] - m.pos()[2];
        let yo = (xd * xd + zd * zd).sqrt() * f64::from(0.2f32);
        let mut v = crate::mobs::mth::normalize([xd, yd + yo, zd]);
        for c in &mut v {
            *c += rng.triangle(0.0, 0.017_227_5 * 10.0);
        }
        let v = v.map(|c| c * f64::from(1.5f32));
        let (yaw, pitch) = rot_of(v);
        let s = Spit {
            id,
            owner: m.id,
            pos: start,
            vel: v,
            yaw,
            pitch,
            rng,
            removed: false,
            left_owner: false,
            tick: 0,
            rank: crate::walk::next_rank(),
            kept: Default::default(),
        };
        let add = AddEntity {
            id,
            uuid: s.uuid(),
            kind: self.entity_kind_id("minecraft:llama_spit"),
            pos: start,
            velocity: super::super::track::lp_quantize(v),
            pitch,
            yaw,
            head_yaw: 0.0,
            data: m.id,
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        self.mobs.mounts.spits.push(s);
        let p = 1.0 + (m.rng.next_float() - m.rng.next_float()) * 0.2;
        self.mount_sound(m, "minecraft:entity.llama.spit", 1.0, p);
        m.mount.did_spit = true;
    }

    /// The spits as their own walk (tests): those born during it wait for the next one.
    #[cfg(test)]
    pub(crate) fn spits_tick(&mut self) {
        self.walk_alone(crate::walk::bit(crate::walk::Fam::Spit), |_| {}, Self::spits_post);
    }

    /// Spit of slot `i`, at its rank in the entity walk; position sent back every 10 ticks.
    /// The list is taken out during its tick (newcomers appended after).
    pub(crate) fn spit_visit(&mut self, i: usize) {
        let mut spits = std::mem::take(&mut self.mobs.mounts.spits);
        if let Some(s) = spits.get_mut(i).filter(|s| !s.removed) {
            self.spit_step(s);
        }
        spits.append(&mut self.mobs.mounts.spits);
        self.mobs.mounts.spits = spits;
    }

    fn spit_step(&mut self, s: &mut Spit) {
        {
            // G3-F13: outside a "ticking entities" chunk, it waits.
            let ticking = self.entity_ticks_at(s.pos);
            if self.meet(&mut s.rank, ticking, crate::walk::Fam::Spit) != crate::walk::Meet::Tick {
                return;
            }
            s.tick += 1;
            // Left the llama (shared projectile rule): the spit's box stretched by its speed and
            // inflated by 1 touches neither the llama nor its passengers any more.
            // (List built only until the spit has left: no allocation afterwards.)
            let family = if s.left_owner { Vec::new() } else { self.spit_owner_family(s.owner) };
            if !s.left_owner {
                let area = grow(&spit_box(s.pos).expand_towards(s.vel), 1.0);
                s.left_owner = family.iter().all(|&e| self.spit_family_box(e).is_none_or(|b| !b.intersects(&area)));
            }
            let mv = s.vel;
            let from = s.pos;
            let to = [from[0] + mv[0], from[1] + mv[1], from[2] + mv[2]];
            let block_t = self.clip_t(from, to);
            let mut end = match block_t {
                Some(t) => [from[0] + mv[0] * t, from[1] + mv[1] * t, from[2] + mv[2] * t],
                None => to,
            };
            // Starting from the inside, a path that would end outside the
            // border touches it at the point brought back inside (block hit, spit removed).
            let b = self.border_bounds();
            let inside = |p: [f64; 3]| p[0] >= b[0] && p[0] < b[1] && p[2] >= b[2] && p[2] < b[3];
            let mut block_hit = block_t.is_some();
            if inside(from) && !inside(end) {
                let e = f64::from(1.0e-5f32);
                end = [end[0].clamp(b[0], b[1] - e), end[1], end[2].clamp(b[2], b[3] - e)];
                block_hit = true;
            }
            // Shared projectile margin (0, then +0.05 per tick up to 0.3), the nearest at the
            // entry point; before leaving, neither the llama nor its passengers.
            let m = crate::projectiles::physics::margin(s.tick);
            let area = grow(&spit_box(s.pos).expand_towards(mv), 1.0);
            let skip = |e: Passenger| !s.left_owner && family.contains(&e);
            let mut hit: Option<(f64, Passenger)> = None;
            let mut try_hit = |e: Passenger, bb: rc_physics::Aabb| {
                if skip(e) || !bb.intersects(&area) {
                    return;
                }
                if let Some((t, _)) = crate::projectiles::physics::aabb_clip(&grow(&bb, m), from, end) {
                    let loc: [f64; 3] = std::array::from_fn(|i| from[i] + t * (end[i] - from[i]));
                    let d = dist2(from, loc);
                    if hit.is_none_or(|h| d < h.0) {
                        hit = Some((d, e));
                    }
                }
            };
            for o in self.mobs.list.iter() {
                if o.alive() && !o.removed {
                    try_hit(Passenger::Mob(o.id), o.bbox());
                }
            }
            if self.game_mode != 3 && self.ent_alive(Ent::Player) {
                try_hit(self.player_passenger(), self.player_aabb());
            }
            // The other players of this world (local network), whoever is installed for the walk.
            for (id, _, bbox) in self.other_players_in(&area) {
                try_hit(Passenger::Player(id), bbox);
            }
            if let Some((_, e)) = hit {
                self.spit_hit(s, e);
            } else if block_hit {
                s.removed = true;
                return;
            }
            let next = to;
            // Smoothed rotation (a fifth of the difference) from the previous tick's.
            let (yaw, pitch) = rot_of(mv);
            s.pitch = crate::projectiles::lerp_rotation(s.pitch, pitch);
            s.yaw = crate::projectiles::lerp_rotation(s.yaw, yaw);
            let air_only = {
                let b = spit_box(s.pos);
                let lo = b.min.map(|v| v.floor() as i32);
                let hi = b.max.map(|v| v.floor() as i32);
                let mut ok = false;
                for x in lo[0]..=hi[0] {
                    for y in lo[1]..=hi[1] {
                        for z in lo[2]..=hi[2] {
                            if self.is_air([x, y, z]) {
                                ok = true;
                            }
                        }
                    }
                }
                ok
            };
            if !air_only || self.mob_fluid(super::super::mth::block_of(s.pos)) == super::super::env::Fluid::Water {
                s.removed = true;
                return;
            }
            s.vel = s.vel.map(|v| v * f64::from(0.99f32));
            if !s.kept.no_gravity {
                s.vel[1] -= 0.06;
            }
            s.pos = next;
            if s.tick % 10 == 0 {
                let p = PositionSync {
                    id: s.id,
                    path: PositionPath { linear: true, steps: vec![(s.pos, 0)] },
                    yaw: s.yaw,
                    pitch: s.pitch,
                    on_ground: false,
                };
                let _ = self.send(Event::Entity(EntityEvent::Sync(p)));
            }
            if s.tick > 1200 {
                s.removed = true;
            }
        }
    }

    /// Removed spits, after the entity walk.
    pub(crate) fn spits_post(&mut self) {
        if !self.mobs.mounts.spits.iter().any(|s| s.removed) {
            return;
        }
        let gone: Vec<Spit> = self.mobs.mounts.spits.extract_if(.., |s| s.removed).collect();
        gone.iter().for_each(|s| self.entity_scores_removed(s.uuid()));
        let _ = self.send(Event::Entity(EntityEvent::Remove(gone.iter().map(|s| s.id).collect())));
    }

    /// Spit on an entity: 1 damage (`spit`), the spit continues on its way. A player takes it in
    /// its own state.
    fn spit_hit(&mut self, s: &Spit, e: Passenger) {
        let owner = self.mob_index(s.owner).and_then(|i| self.mobs.list.get(i).cloned());
        let Some(owner) = owner else { return };
        // Projectile: the knockback follows its velocity (opposite, `xd`, `zd` of the game), not its position.
        let kb = (-s.vel[0], -s.vel[2]);
        match e {
            Passenger::Player(id) => {
                let _ = self.on_player_by_id(id, |sv| {
                    if sv.player_hurt_by_mob(&owner, "minecraft:spit", 1.0, Some(kb)) {
                        sv.player_thorns_by(Some(Ent::Mob(owner.id)), "minecraft:spit"); // G5-F02d
                    }
                });
            }
            Passenger::Mob(id) => {
                let Some(i) = self.mob_index(id) else { return };
                let Some(mut o) = self.mobs.list.take(i) else { return };
                let hurt =
                    self.mob_hurt_dir(&mut o, "minecraft:spit", 1.0, Some(Ent::Mob(s.owner)), Some(s.pos), Some(kb));
                self.mobs.list.put(i, o);
                // G5-F04: thorns of the struck mob on the llama.
                if hurt {
                    self.post_attack_by(Ent::Mob(id), Some(Ent::Mob(s.owner)), "minecraft:spit");
                }
            }
        }
    }

    // ---------- Caravan ----------

    fn llama_leashed(m: &Mob) -> bool {
        super::super::leash::is_leashed(m)
    }

    /// First of the caravan held on a leash, at most 8 links away.
    fn first_is_leashed(&self, m: &Mob, mut counter: i32) -> bool {
        let mut cur = m.mount.caravan_head;
        loop {
            if counter > 8 {
                return false;
            }
            let Some(h) = cur.and_then(|id| self.mob_ref(id)) else { return false };
            if Self::llama_leashed(h) {
                return true;
            }
            counter += 1;
            cur = h.mount.caravan_head;
        }
    }

    pub(crate) fn caravan_can_use(&mut self, m: &mut Mob) -> bool {
        if Self::llama_leashed(m) || m.mount.caravan_head.is_some() {
            return false;
        }
        let bb = m.bbox();
        let area = rc_physics::Aabb {
            min: [bb.min[0] - 9.0, bb.min[1] - 4.0, bb.min[2] - 9.0],
            max: [bb.max[0] + 9.0, bb.max[1] + 4.0, bb.max[2] + 9.0],
        };
        // Nearest llama followed by none: the last of a caravan first, failing that a leashed one;
        // at equal distance the last one met.
        let (mut last_of_caravan, mut leashed) = (None::<(i32, f64)>, None::<(i32, f64)>);
        for o in self.mobs.list.iter() {
            if o.id == m.id || !is_llama(o.kind) || o.mount.caravan_tail.is_some() || !o.touches(&area) {
                continue;
            }
            let d = dist2(m.pos(), o.pos());
            if o.mount.caravan_head.is_some() && last_of_caravan.is_none_or(|b| d <= b.1) {
                last_of_caravan = Some((o.id, d));
            }
            if Self::llama_leashed(o) && leashed.is_none_or(|b| d <= b.1) {
                leashed = Some((o.id, d));
            }
        }
        let Some((id, d)) = last_of_caravan.or(leashed) else { return false };
        if d < 4.0 {
            return false;
        }
        let Some(c) = self.mob_ref(id) else { return false };
        if !Self::llama_leashed(c) && !self.first_is_leashed(c, 1) {
            return false;
        }
        m.mount.caravan_head = Some(id);
        if let Some(i) = self.mob_index(id)
            && let Some(o) = self.mobs.list.get_mut(i)
        {
            o.mount.caravan_tail = Some(m.id);
        }
        true
    }

    pub(crate) fn caravan_can_continue(&mut self, m: &mut Mob, speed: &mut f64, dist_check: &mut i32) -> bool {
        let Some(head) = m.mount.caravan_head.and_then(|id| self.mob_ref(id)).map(|h| (h.alive(), h.pos())) else {
            return false;
        };
        if !head.0 || !self.first_is_leashed(m, 0) {
            return false;
        }
        if dist2(m.pos(), head.1) > 676.0 {
            if *speed <= 3.0 {
                *speed *= 1.2;
                *dist_check = super::super::mth::reduced(40);
                return true;
            }
            if *dist_check == 0 {
                return false;
            }
        }
        if *dist_check > 0 {
            *dist_check -= 1;
        }
        true
    }

    pub(crate) fn caravan_tick(&mut self, m: &mut Mob, speed: f64) {
        // Tied to a knot: it does not follow the caravan.
        if matches!(super::super::leash::holder(m), Some(super::super::leash::Holder::Knot(_))) {
            return;
        }
        let Some(h) = m.mount.caravan_head.and_then(|id| self.mob_ref(id)).map(|h| h.pos()) else { return };
        let d = [h[0] - m.pos()[0], h[1] - m.pos()[1], h[2] - m.pos()[2]];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let n = crate::mobs::mth::normalize(d);
        let k = (dist - 2.0).max(0.0);
        let to = [m.pos()[0] + n[0] * k, m.pos()[1] + n[1] * k, m.pos()[2] + n[2] * k];
        self.move_to_pos(m, to, speed);
    }

    /// The caravan's exit.
    pub(crate) fn leave_caravan(&mut self, m: &mut Mob) {
        if let Some(h) = m.mount.caravan_head.take()
            && let Some(i) = self.mob_index(h)
            && let Some(o) = self.mobs.list.get_mut(i)
        {
            o.mount.caravan_tail = None;
        }
    }
}

/// Wandering trader holding this llama on a lead: its despawn delay.
pub fn trader_delay(s: &Server, m: &Mob) -> Option<i32> {
    let super::super::leash::Holder::Mob(id) = super::super::leash::holder(m)? else { return None };
    let t = s.mobs.get(id).filter(|t| t.kind == Kind::WanderingTrader)?;
    Some(t.npc.as_ref().map_or(0, |n| n.despawn_delay))
}

/// Trader llama: despawn countdown (suspended if tamed, held by something other than its
/// trader, ridden by a player, age-locked or persistent); held by the trader, it leaves one
/// tick before it.
pub fn maybe_despawn(s: &mut Server, m: &mut Mob) {
    if m.kind != Kind::TraderLlama {
        return;
    }
    let trader = trader_delay(s, m);
    let other_holder = super::super::leash::is_leashed(m) && trader.is_none();
    let one_player = m.mount.passengers.len() == 1 && m.mount.passengers[0].is_player();
    let can = !super::is_tamed(m) && !other_holder && !one_player && !m.mount.age_locked && !m.persistent;
    if can {
        m.mount.despawn_delay = match trader {
            Some(d) => d - 1,
            None => m.mount.despawn_delay - 1,
        };
        if m.mount.despawn_delay <= 0 {
            s.leash_drop(m, true, false);
            m.removed = true;
        }
    }
}
