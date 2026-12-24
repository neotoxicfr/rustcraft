//! Vex: flight through blocks (no physics during its tick, no gravity after the first one), own
//! movement control (acceleration toward the target, yaw turned toward the target or the movement),
//! wandering around its linked origin, limited life (1 starvation damage every 20 ticks once
//! elapsed), target copied from its summoner.

use super::super::mob::{Mob, MoveOp};
use super::super::mth::atan2;
use crate::server::Server;

/// The movement control's position setpoint.
pub fn set_wanted(m: &mut Mob, p: [f64; 3], speed: f64) {
    m.move_ctl.wanted = p;
    m.move_ctl.speed_mod = speed;
    m.move_ctl.op = MoveOp::MoveTo;
}

impl Server {
    /// Summoner resolved (id from the recorded UUID). The id kept from the last call only saves the
    /// lookup: `/data` may have named another summoner, or none, since.
    pub(crate) fn vex_owner(&self, m: &mut Mob) -> Option<i32> {
        let owner = m.ill.owner;
        if let Some(id) = m.ill.owner_id
            && self.mob_ref(id).is_some_and(|o| Some(o.uuid) == owner)
        {
            return Some(id);
        }
        m.ill.owner_id = owner.and_then(|u| self.mobs.get_uuid(u)).map(|o| o.id);
        m.ill.owner_id
    }

    /// Tick of the vex's movement control.
    pub(crate) fn vex_move_control(&self, m: &mut Mob) {
        if m.move_ctl.op != MoveOp::MoveTo {
            return;
        }
        let w = m.move_ctl.wanted;
        let d = [w[0] - m.pos()[0], w[1] - m.pos()[1], w[2] - m.pos()[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let b = m.bbox();
        let size = ((b.max[0] - b.min[0]) + (b.max[1] - b.min[1]) + (b.max[2] - b.min[2])) / 3.0;
        if len < size {
            m.move_ctl.op = MoveOp::Wait;
            m.vel = m.vel.map(|v| v * 0.5);
            return;
        }
        let k = m.move_ctl.speed_mod * 0.05 / len;
        m.vel = [m.vel[0] + d[0] * k, m.vel[1] + d[1] * k, m.vel[2] + d[2] * k];
        let deg = 180.0f32 / std::f32::consts::PI;
        match m.target.and_then(|t| self.ent_pos(t)) {
            None => {
                let v = m.vel;
                m.yaw = -(atan2(v[0], v[2]) as f32) * deg;
            }
            Some(tp) => {
                m.yaw = -(atan2(tp[0] - m.pos()[0], tp[2] - m.pos()[2]) as f32) * deg;
            }
        }
        m.body_yaw = m.yaw;
    }

    /// Tick of the vex's random movement goal: three tries at ±7 / ±5 / ±7 from the origin (or the position).
    pub(crate) fn vex_random_move(&self, m: &mut Mob) {
        let o = m.ill.bound.unwrap_or_else(|| m.block_pos());
        for _ in 0..3 {
            let p = [
                o[0] + m.rng.next_int_bound(15) - 7,
                o[1] + m.rng.next_int_bound(11) - 5,
                o[2] + m.rng.next_int_bound(15) - 7,
            ];
            if self.is_air(p) {
                let w = [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.5];
                set_wanted(m, w, 0.25);
                if m.target.is_none() {
                    self.look_at(m, w, 180.0, 20.0);
                }
                break;
            }
        }
    }

    /// End of the tick: physics back, no gravity, limited life.
    pub(crate) fn vex_post_tick(&mut self, m: &mut Mob) {
        m.ill.in_own_tick = false;
        // Like the game, gravity is turned off after every tick (synced, then saved).
        m.surf.no_gravity = true;
        if let Some(l) = m.ill.life.as_mut() {
            // Wraps around like the game's (a save may hold the lowest value).
            *l = l.wrapping_sub(1);
            if *l <= 0 {
                *l = 20;
                self.mob_hurt(m, "minecraft:starve", 1.0, None, None);
            }
        }
    }
}
