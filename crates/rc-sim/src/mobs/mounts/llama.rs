//! Llama: spit (shot on the common projectile engine, `PKind::LlamaSpit`), caravan behind a leashed
//! llama, trader llama countdown.

use super::super::mob::{Ent, Mob};
use super::super::mth::{DEG, cos, dist2, sin};
use super::super::species::Kind;
use super::is_llama;
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};
use crate::server::Server;

/// Mounts world: mounted player, visual lightning.
#[derive(Debug, Clone, Default)]
pub struct World {
    pub riding: super::riding::PlayerRide,
    pub bolts: Vec<super::trap::Bolt>,
}

impl Server {
    /// Start in front of the mouth, aim at a third of the target's height,
    /// speed 1.5, inaccuracy 10; spit sound (llama's random).
    pub(crate) fn llama_spit(&mut self, m: &mut Mob, target: Ent) {
        let (Some(tp), Some(tb)) = (self.ent_pos(target), self.ent_bbox(target)) else { return };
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
        let none = Stack { id: PKind::LlamaSpit.default_item().into(), count: 1, components: None };
        let id = self.proj_new_id();
        let mut spit = Proj::new(PKind::LlamaSpit, id, start, none);
        spit.owner = Some(m.uuid);
        spit.shoot([xd, yd + yo, zd], 1.5, 10.0);
        self.proj_add(spit);
        let p = 1.0 + (m.rng.next_float() - m.rng.next_float()) * 0.2;
        self.mount_sound(m, "minecraft:entity.llama.spit", 1.0, p);
        m.mount.did_spit = true;
    }

    /// Spit of llama `owner` put in flight as is, `ticks` ticks old, having left its llama or not;
    /// its entity id.
    #[cfg(test)]
    pub(crate) fn put_spit(&mut self, owner: i32, pos: [f64; 3], vel: [f64; 3], ticks: i32, left_owner: bool) -> i32 {
        let none = Stack { id: "minecraft:air".into(), count: 1, components: None };
        let id = self.proj_new_id();
        let mut p = Proj::new(PKind::LlamaSpit, id, pos, none);
        p.owner = self.mob_ref(owner).map(|m| m.uuid);
        (p.vel, p.tick_count, p.left_owner) = (vel, ticks, left_owner);
        self.proj_add(p);
        id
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
