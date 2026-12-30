//! Frostbite: a zombie of the cold that throws ice balls when it holds one, and hits otherwise.

use super::mob::{Ent, Mob};
use super::mth::{block_of, dist2};
use crate::player::Stack;
use crate::projectiles::PKind;
use crate::server::Server;

const ICE_BALL: &str = "minecraft:ice_ball";
/// Distance beyond which it no longer throws.
const RADIUS: f32 = 16.0;

/// State of the throwing goal.
#[derive(Debug, Clone)]
pub struct Throw {
    target: Option<Ent>,
    /// Ticks before the next throw, −1 to work it out.
    attack_time: i32,
}

impl Default for Throw {
    fn default() -> Throw {
        Throw { target: None, attack_time: -1 }
    }
}

/// Shortest and longest delay between two throws, by difficulty.
fn interval(difficulty: i32) -> (i32, i32) {
    match difficulty {
        1 => (60, 60),
        3 => (15, 30),
        _ => (20, 40),
    }
}

fn holds_ice_ball(m: &Mob) -> bool {
    m.equipment[0].as_ref().is_some_and(|s| s.id == ICE_BALL)
}

impl Server {
    /// Its equipment at spawn (world random): an ice ball one time in four, neither the armour nor
    /// the weapons of a zombie.
    pub(crate) fn frostbite_equipment(&mut self, m: &mut Mob) {
        if self.mobs.rng.next_float() > 0.75 {
            m.equipment[0] = Some(Stack { id: ICE_BALL.into(), count: 1, components: None });
        }
    }

    pub(super) fn frostbite_can_throw(&mut self, g: &mut Throw, m: &mut Mob) -> bool {
        let Some(t) = m.target.filter(|t| self.ent_alive(*t)) else { return false };
        g.target = Some(t);
        self.frostbite_prefers_throwing(m, t)
    }

    /// An ice ball in hand and the target within range but not close; close and out of reach of its
    /// hands, it still throws when no path leads to it.
    fn frostbite_prefers_throwing(&mut self, m: &mut Mob, t: Ent) -> bool {
        if !holds_ice_ball(m) {
            return false;
        }
        let Some(tp) = self.ent_pos(t) else { return false };
        let d2 = dist2(m.pos(), tp);
        if d2 > f64::from(RADIUS * RADIUS) {
            return false;
        }
        // Once throwing it lets the target come closer: 3 blocks instead of 5.
        if d2 >= if m.x.ranged { 9.0 } else { 25.0 } {
            return true;
        }
        if self.within_melee(m, t) {
            return false;
        }
        let at = block_of(tp);
        let unreachable = |p: &super::nav::Path| p.target == at && !p.reached;
        match &m.nav.path {
            Some(p) => unreachable(p),
            None => self.create_path(m, at, 0).as_ref().is_some_and(unreachable),
        }
    }

    pub(super) fn frostbite_throw_tick(&mut self, g: &mut Throw, m: &mut Mob) {
        let Some(t) = g.target else { return };
        let (Some(tp), Some(eye)) = (self.ent_pos(t), self.ent_eye(t)) else { return };
        let away = dist2(m.pos(), tp).sqrt();
        let sight = self.line_of_sight(m, t);
        // It never stops to throw.
        self.move_to_entity(m, tp, 1.0);
        self.look_at(m, [tp[0], eye, tp[2]], 30.0, 30.0);
        let (min, max) = interval(self.level.difficulty_id());
        g.attack_time -= 1;
        if g.attack_time == 0 {
            if !sight {
                return;
            }
            self.throw_ice_ball(m, t);
            g.attack_time = (away as f32 / RADIUS * (max - min) as f32 + min as f32).floor() as i32;
        } else if g.attack_time < 0 {
            g.attack_time = (f64::from(min) + away / f64::from(RADIUS) * f64::from(max - min)).floor() as i32;
        }
    }

    /// An ice ball aimed at a third of the target's height; the one it holds is not used up.
    fn throw_ice_ball(&mut self, m: &mut Mob, target: Ent) {
        let (Some(tp), Some(tb)) = (self.ent_pos(target), self.ent_bbox(target)) else { return };
        let item = match &m.equipment[0] {
            Some(s) if s.id == ICE_BALL => Stack { count: 1, ..s.clone() },
            _ => Stack { id: ICE_BALL.into(), count: 1, components: None },
        };
        let start = [m.pos()[0], m.eye_y() - f64::from(0.1f32), m.pos()[2]];
        let xd = tp[0] - m.pos()[0];
        let yd = tb.min[1] + (tb.max[1] - tb.min[1]) * 0.333_333_333_333_333_3 - start[1];
        let zd = tp[2] - m.pos()[2];
        // Aimed higher with the distance, by four times the ball's gravity.
        let up = (xd * xd + zd * zd).sqrt() * (PKind::IceBall.gravity() * 4.0);
        let unc = (14 - self.level.difficulty_id() * 4) as f32;
        self.throw_ball(PKind::IceBall, item, m.uuid, start, [xd, yd + up, zd], (1.6, unc));
        let pitch = 0.4 / (m.rng.next_float() * 0.4 + 0.8);
        self.mob_sound(m, "minecraft:entity.frostbite.throw", 1.0, pitch);
        self.mob_swing(m);
    }
}
