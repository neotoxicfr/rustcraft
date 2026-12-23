//! Spear held by a mob (any stack with a `kinetic_weapon` component): contact damage over the
//! course of use, piglin brain behaviors (approach, charge, retreat) and zombified piglin goal.
//! Spec: `server-mobs.md` § 4.F13.
//!
//! The charge reaches mobs, the Ender dragon's parts, players, and every other entity a projectile
//! could hit (`spear_objects`).

use rc_data::KineticParams;

use super::super::brainy::brain::{Brain, Track};
use super::super::cubes::view_vector;
use super::super::mob::{Ent, Mob};
use super::super::mth::{DEG, cos, dist2, reduced, sin};
use super::super::species::Kind;
use super::brain::{PB, PK};
use crate::player_spear::StabEffects;
use crate::server::Server;
use crate::spear_objects::SpearObject;

/// Share of the speeds a spear asks for that is enough when a mob holds it.
const MOB_SPEED_FACTOR: f64 = 0.2f32 as f64;

/// Hand of the brain behaviors and goals that fight with a spear.
const MAIN_HAND: usize = 0;

/// Ticks a mob keeps its spear lowered: the delay, then as long as it can deal damage.
pub(crate) fn use_duration(kin: &KineticParams) -> i32 {
    kin.delay + kin.conditions[2].map_or(0, |(ticks, ..)| ticks)
}

/// One tick of a mob's lowered spear, the same for every entity it touches.
struct Charge {
    kin: KineticParams,
    /// Ticks since the end of the delay.
    used: i32,
    look: [f64; 3],
    /// Speed of the carrier along its gaze, blocks per second.
    own_speed: f64,
}

/// Charge speed multiplier of a root mount: camel husk 4, zombie horse
/// 1.4 (single precision), any other mob 1; without a mount or on a minecart: 1.
pub(crate) fn charge_speed(root: Option<Kind>) -> f32 {
    match root {
        Some(Kind::CamelHusk) => 4.0,
        Some(Kind::ZombieHorse) => 1.4,
        _ => 1.0,
    }
}

/// States of the spear state memory.
const APPROACH: u8 = 1;
const CHARGING: u8 = 2;
const RETREAT: u8 = 3;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn contains(b: &rc_physics::Aabb, p: [f64; 3]) -> bool {
    (0..3).all(|i| p[i] >= b.min[i] && p[i] < b.max[i])
}

/// The part of a weapon's reach that can hit (`Server::weapon_reach_segment`), shared by the
/// spears of mobs and of the player.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReachSegment {
    pub from: [f64; 3],
    pub to: [f64; 3],
}

impl ReachSegment {
    fn delta(&self) -> [f64; 3] {
        std::array::from_fn(|i| self.to[i] - self.from[i])
    }

    /// Box around the segment, `margin` plus one block wider each way (the game's search box): an
    /// entity whose box does not meet it cannot be hit, which spares the ray tests on the far ones.
    pub(crate) fn search_area(&self, margin: f64) -> rc_physics::Aabb {
        let pad = margin / 2.0 + 1.0;
        rc_physics::Aabb {
            min: std::array::from_fn(|i| self.from[i].min(self.to[i]) - pad),
            max: std::array::from_fn(|i| self.from[i].max(self.to[i]) + pad),
        }
    }

    /// The search box when `use_search_area`, otherwise none (every entity tested).
    pub(crate) fn prefilter(&self, margin: f64, use_search_area: bool) -> Option<rc_physics::Aabb> {
        use_search_area.then(|| self.search_area(margin))
    }
}

/// `RUSTCRAFT_OPT_SPEAR_SEARCH_AREA` (default 1; `0`: every entity of the world gets the ray tests):
/// the spears' searches (mobs' and the player's) first keep the entities whose box meets the box
/// around the reach.
pub(crate) fn use_spear_search_area() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_SPEAR_SEARCH_AREA")
}

/// Known velocity, computed at the start of the base tick.
pub(crate) fn compute_speed(m: &mut Mob) {
    let p = m.pos();
    let last = m.pig.last_known.replace(p).unwrap_or(p);
    m.pig.known_speed = [p[0] - last[0], p[1] - last[1], p[2] - last[2]];
}

impl Server {
    /// Mount of the spear carrier: speed multiplier of the root mount (end of the
    /// chain of vehicles; a minecart is not a mob) and distance added to the
    /// retreats when the carrier is a passenger (2 blocks).
    pub(crate) fn spear_mount(&self, m: &Mob) -> (f64, f64) {
        let extra = if m.mount.vehicle.is_some() { 2.0 } else { 0.0 };
        let mut root = None;
        let mut cur = m.mount.vehicle;
        while let Some(v) = cur {
            let Some(o) = self.mob_ref(v) else {
                root = None;
                break;
            };
            root = Some(o.kind);
            cur = o.mount.vehicle;
        }
        (f64::from(charge_speed(root)), extra)
    }

    /// Known velocity of an entity in blocks per second.
    fn spear_motion(&self, e: Ent) -> [f64; 3] {
        let v = match e {
            Ent::Player => self.player_known_speed(),
            Ent::Mob(id) => self.mob_ref(id).map_or([0.0; 3], |o| self.mob_known_speed(o)),
        };
        [v[0] * 20.0, v[1] * 20.0, v[2] * 20.0]
    }

    /// Kinetic weapon a mob holds in `hand`.
    pub(crate) fn mob_kinetic(&self, m: &Mob, hand: usize) -> Option<KineticParams> {
        m.equipment[hand].as_ref().and_then(|s| self.kinetic_weapon(s))
    }

    /// Does the mob hold a kinetic weapon, in either hand?
    pub(crate) fn mob_holds_kinetic(&self, m: &Mob) -> bool {
        (0..2).any(|hand| self.mob_kinetic(m, hand).is_some())
    }

    /// Where the way from `from` to `to` first meets a collision shape, or the world border when
    /// it starts inside: the border then stops it at the point brought back within its bounds.
    fn clip_with_border(&self, from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
        let hit = self.clip_t(from, to).map(|t| std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t));
        let end = hit.unwrap_or(to);
        let [x_min, x_max, z_min, z_max] = self.border_bounds();
        let inside = |p: [f64; 3]| p[0] >= x_min && p[0] < x_max && p[2] >= z_min && p[2] < z_max;
        if !inside(from) || inside(end) {
            return hit;
        }
        let edge = f64::from(1.0e-5f32);
        let within = |v: f64, min: f64, max: f64| v.min(max - edge).max(min);
        Some([within(end[0], x_min, x_max), end[1], within(end[2], z_min, z_max)])
    }

    /// The stretch of a weapon's reach that can hit, for an eye looking along `look`: from the
    /// minimum reach to the maximum one lengthened by the forward part of `movement`, cut at the
    /// first collision block or at the world border; `None` when that stands closer than the
    /// minimum reach.
    pub(crate) fn weapon_reach_segment(
        &self,
        eye: [f64; 3],
        look: [f64; 3],
        reach: (f64, f64),
        movement: [f64; 3],
    ) -> Option<ReachSegment> {
        let along = |d: f64| -> [f64; 3] { std::array::from_fn(|i| eye[i] + look[i] * d) };
        let from = along(reach.0);
        let mut to = along(reach.1 + dot(movement, look).max(0.0));
        if let Some(hit) = self.clip_with_border(eye, to) {
            if dist2(eye, hit) < dist2(eye, from) {
                return None;
            }
            to = hit;
        }
        Some(ReachSegment { from, to })
    }

    /// Does the reach segment hit the box `bb`: it holds the segment's start, the segment crosses
    /// it, or (with a positive `margin`) the segment crosses the box inflated by the margin and the
    /// box is then reached from that point toward its center before any collision block.
    pub(crate) fn reach_segment_hits(&self, seg: &ReachSegment, bb: &rc_physics::Aabb, margin: f64) -> bool {
        use super::super::arrows::ray_t;
        let (from, d) = (seg.from, seg.delta());
        if contains(bb, from) || ray_t(bb, from, d).is_some() {
            return true;
        }
        if margin <= 0.0 {
            return false;
        }
        let big = rc_physics::Aabb { min: bb.min.map(|v| v - margin), max: bb.max.map(|v| v + margin) };
        let Some(t) = ray_t(&big, from, d) else { return false };
        let outside: [f64; 3] = std::array::from_fn(|i| from[i] + d[i] * t);
        let center: [f64; 3] = std::array::from_fn(|i| (bb.min[i] + bb.max[i]) / 2.0);
        let toward = self.clip_with_border(outside, center).unwrap_or(center);
        let dd = [toward[0] - outside[0], toward[1] - outside[1], toward[2] - outside[2]];
        ray_t(bb, outside, dd).is_some()
    }

    /// Reach of the weapon held by a mob, (nearest, farthest) and margin: the stack's
    /// `attack_range` (bounds times its mob factor), otherwise the mob's entity interaction range
    /// (3) without a minimum or a margin. A standard spear: 1.0 to 2.25, margin 0.125.
    pub(super) fn mob_weapon_reach(&self, weapon: Option<&crate::player::Stack>) -> ((f64, f64), f64) {
        match weapon.and_then(|w| self.attack_range(w)) {
            Some([min, max, _, _, margin, factor]) => {
                ((f64::from(min * factor), f64::from(max * factor)), f64::from(margin))
            }
            None => ((0.0, 3.0), 0.0),
        }
    }

    /// Entities hit by the tip along `seg`, into `out` (emptied first): mobs (the Ender dragon by
    /// any of its parts), then the installed player. Never those that share the carrier's root
    /// vehicle: its mount, the other riders.
    fn spear_hits(&self, m: &Mob, seg: &ReachSegment, margin: f64, out: &mut Vec<Ent>) {
        out.clear();
        let area = seg.prefilter(margin, use_spear_search_area());
        let hits = |bb: &rc_physics::Aabb| {
            area.is_none_or(|a| a.intersects(bb)) && self.reach_segment_hits(seg, bb, margin)
        };
        // The species bound of `touches` skips the far mobs before their box is even built.
        let touched = |o: &Mob| {
            if o.kind == Kind::EnderDragon {
                return !self.dragon_parts_hit(o, hits).is_empty();
            }
            area.is_none_or(|a| o.touches(&a)) && Self::spear_touches_mob(o) && hits(&o.bbox())
        };
        let mobs = self.mobs.list.iter().filter(|o| o.id != m.id && touched(o) && !self.same_root(m, o));
        out.extend(mobs.map(|o| Ent::Mob(o.id)));
        let player_hit = self.ent_alive(Ent::Player)
            && self.game_mode != 3
            && self.ent_bbox(Ent::Player).is_some_and(|bb| hits(&bb))
            && !self.player_same_root(m);
        if player_hit {
            out.push(Ent::Player);
        }
    }

    /// The contacts of a lowered spear, once per tick of use (before the counter advances): every
    /// entity its tip touches, the other players of the world included.
    pub(crate) fn spear_use_tick(&mut self, m: &mut Mob) {
        let hand = usize::from(m.use_off_hand);
        let Some(kin) = self.mob_kinetic(m, hand).filter(|kin| m.use_ticks >= kin.delay) else { return };
        let gaze = view_vector(m.pitch, m.head_yaw);
        let eye = [m.pos()[0], m.pos()[1] + m.eye_height(), m.pos()[2]];
        let (reach, margin) = self.mob_weapon_reach(m.equipment[hand].as_ref());
        let Some(seg) = self.weapon_reach_segment(eye, gaze, reach, m.vel) else { return };
        let look = view_vector(m.pitch, m.yaw);
        let own_speed = dot(look, self.mob_known_speed(m).map(|c| c * 20.0));
        let charge = Charge { kin, used: m.use_ticks - kin.delay, look, own_speed };
        let mut affected = false;
        let mut hits = std::mem::take(&mut self.mobs.pig.spear_hits);
        self.spear_hits(m, &seg, margin, &mut hits);
        for &e in &hits {
            affected |= self.spear_contact(m, e, &charge);
        }
        hits.clear();
        self.mobs.pig.spear_hits = hits;
        let mut objects = Vec::new();
        self.spear_objects(&seg, margin, self.root_of(m.id, m.mount.vehicle), &mut objects);
        for o in objects {
            affected |= self.spear_object_contact(m, o, &charge);
        }
        // The other players of the world, each hit on its own side.
        for o in self.lan_peers() {
            if o.game_mode != 3 && self.reach_segment_hits(&seg, &o.bbox, margin) {
                affected |= self.as_player(o.who, |sv| !sv.player_same_root(m) && sv.spear_contact(m, Ent::Player, &charge));
            }
        }
        if affected {
            self.mob_event(m, 2);
        }
    }

    /// Contact of the tip with `e`: nothing within the weapon's cooldown since the last one,
    /// otherwise a stab when the speeds meet one of its conditions (a condition the weapon does not
    /// have is never met). True if the stab did something.
    fn spear_contact(&mut self, m: &mut Mob, e: Ent, charge: &Charge) -> bool {
        let id = match e {
            Ent::Player => self.player_id,
            Ent::Mob(id) => id,
        };
        let motion = self.spear_motion(e);
        self.charge_effects(m, id, motion, charge).is_some_and(|fx| self.spear_stab(m, e, fx))
    }

    /// The same with an entity that is neither a mob nor a player.
    fn spear_object_contact(&mut self, m: &mut Mob, o: SpearObject, charge: &Charge) -> bool {
        let motion = self.spear_object_speed(o).map(|v| v * 20.0);
        self.charge_effects(m, o.id, motion, charge).is_some_and(|fx| self.mob_stab_object(m, o, fx))
    }

    /// What the charge does to the entity `id` it touches, moving at `motion` (blocks per second);
    /// `None`: nothing. The contact is remembered.
    fn charge_effects(&self, m: &mut Mob, id: i32, motion: [f64; 3], charge: &Charge) -> Option<StabEffects> {
        let cooldown = i64::from(charge.kin.contact_cooldown);
        if m.pig.stabbed.iter().any(|&(o, t)| o == id && self.time - t < cooldown) {
            return None;
        }
        m.pig.stabbed.retain(|&(o, _)| o != id);
        m.pig.stabbed.push((id, self.time));
        let relative = (charge.own_speed - dot(charge.look, motion)).max(0.0);
        let met = |c: Option<(i32, f32, f32)>| {
            c.is_some_and(|(ticks, speed, rel)| {
                charge.used <= ticks
                    && charge.own_speed >= f64::from(speed) * MOB_SPEED_FACTOR
                    && relative >= f64::from(rel) * MOB_SPEED_FACTOR
            })
        };
        let [dismounts, deals_knockback, deals_damage] = charge.kin.conditions.map(met);
        if !(dismounts || deals_knockback || deals_damage) {
            return None;
        }
        let bonus = (relative * f64::from(charge.kin.damage_multiplier)).floor() as i32;
        let damage = m.attrs.attack.base as f32 + bonus as f32;
        Some(StabEffects { damage, deals_damage, deals_knockback, dismounts })
    }

    /// The stab of the weapon in use on `e`: damage, knockbacks, then the target taken off its
    /// vehicle; true if any of them happened.
    fn spear_stab(&mut self, m: &mut Mob, e: Ent, fx: StabEffects) -> bool {
        let weapon = m.equipment[usize::from(m.use_off_hand)].clone();
        let ty = self.weapon_damage_type(weapon.as_ref(), false, "minecraft:mob_attack");
        let dmg = self.mob_blow_value(m, e, &ty, weapon.as_ref(), "minecraft:damage", fx.damage);
        let mut affected = fx.deals_knockback;
        let mut hit = false;
        if fx.deals_damage {
            let dealt = match e {
                Ent::Player => {
                    let kb = (m.pos()[0] - self.pos[0], m.pos()[2] - self.pos[2]);
                    let r = self.player_hurt_by_mob(m, &ty, dmg, Some(kb));
                    self.forgive_player_it_killed(m);
                    r
                }
                Ent::Mob(id) => {
                    let Some(i) = self.mob_index(id) else { return false };
                    let mut o = self.mobs.list.take(i).expect("mob");
                    self.mobs.killer = Some(crate::mobs::Killer::of(m));
                    let r = self.mob_hurt_by(&mut o, m, &ty, dmg);
                    if let Some(crate::mobs::Killer { rng, .. }) = self.mobs.killer.take() {
                        m.rng = rng;
                    }
                    self.mobs.list.put(i, o);
                    r
                }
            };
            affected |= dealt;
            hit = dealt;
        }
        if fx.deals_knockback {
            // 0.4 then the attacker's knockback, after the enchantments of its main hand.
            let main = m.equipment[0].clone();
            let own = m.attrs.attack_knockback.value() as f32;
            let own = self.mob_blow_value(m, e, &ty, main.as_ref(), "minecraft:knockback", own) / 2.0;
            for (k, power) in [0.4f32, own].into_iter().enumerate() {
                if power <= 0.0 {
                    continue;
                }
                let (s, c) = (sin(m.yaw * DEG), cos(m.yaw * DEG));
                match e {
                    Ent::Player => self.player_knockback(f64::from(power), f64::from(s), f64::from(-c)),
                    Ent::Mob(id) => {
                        if let Some(i) = self.mob_index(id) {
                            let mut o = self.mobs.list.take(i).expect("mob");
                            // Victim's own knockback (full sulfur cube: aim).
                            self.ghost_push(m);
                            let (by, eff) = (Some(Ent::Mob(m.id)), k == 1);
                            self.mob_knockback(&mut o, f64::from(power), f64::from(s), f64::from(-c), by, dmg, eff);
                            self.ghost_pop();
                            self.mobs.list.put(i, o);
                        }
                    }
                }
                m.vel[0] *= 0.6;
                m.vel[2] *= 0.6;
            }
        }
        if fx.dismounts {
            affected |= match e {
                Ent::Player => self.player_dismount_by_item(),
                Ent::Mob(id) => match self.mob_index(id).and_then(|i| self.mobs.list.take(i).map(|o| (i, o))) {
                    Some((i, mut o)) => {
                        let off = self.dismount_by_item(&mut o);
                        self.mobs.list.put(i, o);
                        off
                    }
                    None => false,
                },
            };
        }
        // G5-F04: after-hit effects of a hit dealt (G5-F02d: the victim's thorns, the player's or a
        // mob's), then the weapon's (fire aspect, bane of arthropods).
        if hit {
            self.melee_post_attack(m, e, &ty, weapon.as_ref());
        }
        if affected {
            m.last_hurt_mob = Some(e);
        }
        affected
    }

    // ---------- Brain behaviors (piglin) ----------

    fn spear_able(&self, m: &Mob, b: &Brain) -> bool {
        b.mem.attack.has() && self.mob_kinetic(m, MAIN_HAND).is_some()
    }

    pub(crate) fn spear_check(&mut self, m: &mut Mob, b: &mut Brain, p: &mut PB) -> bool {
        let using = m.use_ticks >= 0;
        match p {
            PB::SpearApproach => self.spear_able(m, b) && !using,
            PB::SpearAttack { .. } => {
                b.mem.pig.spear_status.get() == Some(CHARGING) && self.spear_able(m, b) && !using
            }
            PB::SpearRetreat { away, .. } => {
                if !(self.spear_able(m, b) && !using) || b.mem.pig.spear_status.get() != Some(RETREAT) {
                    return false;
                }
                let Some(tp) = b.mem.attack.get().and_then(|t| self.ent_pos(t)) else { return false };
                let dist = dist2(m.pos(), tp).sqrt();
                let (_, md) = self.spear_mount(m);
                *away = self.pig_land_pos_away(m, (9.0 + md - dist).max(0.0), (11.0 + md - dist).max(1.0), 7, tp);
                away.is_some()
            }
            _ => true,
        }
    }

    pub(crate) fn spear_start(&mut self, m: &mut Mob, b: &mut Brain, p: &mut PB) {
        match p {
            PB::SpearApproach => {
                m.aggressive = true;
                b.mem.pig.spear_status.set(APPROACH);
            }
            PB::SpearAttack { engage, charge } => {
                m.aggressive = true;
                *engage = self.mob_kinetic(m, MAIN_HAND).map_or(0, |k| use_duration(&k));
                *charge = None;
                self.mob_start_using(m, MAIN_HAND);
            }
            PB::SpearRetreat { time, .. } => {
                m.aggressive = true;
                *time = 0;
            }
            _ => {}
        }
    }

    pub(crate) fn spear_continue(&mut self, m: &mut Mob, b: &mut Brain, p: &mut PB) -> bool {
        let able = self.spear_able(m, b);
        match p {
            PB::SpearApproach => {
                let far = b.mem.attack.get().and_then(|t| self.ent_pos(t)).is_some_and(|tp| dist2(m.pos(), tp) > 100.0);
                able && far
            }
            PB::SpearAttack { engage, .. } => *engage > 0 && able,
            PB::SpearRetreat { time, away } => *time < 100 && away.is_some() && !m.nav.is_done() && able,
            _ => false,
        }
    }

    pub(crate) fn spear_tick(&mut self, m: &mut Mob, b: &mut Brain, p: &mut PB) {
        let Some(target) = b.mem.attack.get() else { return };
        let Some(tp) = self.ent_pos(target) else { return };
        b.mem.look.set(Track::ent(target, true));
        // Brain speeds (1.0) multiplied by that of the mount.
        let (sp, md) = self.spear_mount(m);
        match p {
            PB::SpearApproach => {
                self.move_to_entity(m, tp, sp);
            }
            PB::SpearAttack { engage, charge } => {
                let d2 = dist2(m.pos(), tp);
                *engage -= 1;
                if let Some(c) = *charge {
                    self.move_to_pos(m, c, sp);
                    if m.nav.is_done() {
                        *charge = None;
                    }
                } else {
                    self.move_to_entity(m, tp, sp);
                    if d2 < 4.0 || m.nav.is_done() {
                        let dist = d2.sqrt();
                        *charge = self.pig_land_pos_away(m, 6.0 + md - dist, 7.0 + md - dist, 7, tp);
                    }
                }
            }
            PB::SpearRetreat { time, away } => {
                *time += 1;
                if let Some(a) = *away {
                    self.move_to_pos(m, a, sp);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn spear_stop(&mut self, m: &mut Mob, b: &mut Brain, p: &mut PB) {
        match p {
            PB::SpearApproach => {
                m.nav.stop();
                b.mem.pig.spear_status.set(CHARGING);
            }
            PB::SpearAttack { engage, charge } => {
                m.nav.stop();
                self.mob_stop_using(m);
                *charge = None;
                *engage = 0;
                b.mem.pig.spear_status.set(RETREAT);
            }
            PB::SpearRetreat { time, away } => {
                m.nav.stop();
                m.aggressive = false;
                self.mob_stop_using(m);
                *time = 0;
                *away = None;
                b.mem.pig.erase(PK::SpearStatus);
            }
            _ => {}
        }
    }
}

// ---------- Zombified piglin goal ----------

/// Goal state: absent while the goal is not running.
#[derive(Debug, Clone, Default)]
pub struct SpearGoal {
    on: bool,
    engage: i32,
    fleeing: i32,
    away: Option<[f64; 3]>,
    done: bool,
}

impl SpearGoal {
    pub fn new() -> SpearGoal {
        SpearGoal { on: false, engage: -1, fleeing: -1, away: None, done: false }
    }
}

impl Server {
    fn spear_goal_able(&self, m: &Mob) -> bool {
        m.target.is_some() && self.mob_kinetic(m, MAIN_HAND).is_some()
    }

    pub(crate) fn spear_goal_can_use(&mut self, m: &Mob) -> bool {
        self.spear_goal_able(m) && m.use_ticks < 0
    }

    pub(crate) fn spear_goal_can_continue(&mut self, g: &SpearGoal, m: &Mob) -> bool {
        g.on && !g.done && self.spear_goal_able(m)
    }

    pub(crate) fn spear_goal_start(&mut self, g: &mut SpearGoal, m: &mut Mob) {
        m.aggressive = true;
        *g = SpearGoal { on: true, engage: -1, fleeing: -1, away: None, done: false };
    }

    pub(crate) fn spear_goal_stop(&mut self, g: &mut SpearGoal, m: &mut Mob) {
        m.nav.stop();
        m.aggressive = false;
        *g = SpearGoal::new();
        self.mob_stop_using(m);
    }

    pub(crate) fn spear_goal_tick(&mut self, g: &mut SpearGoal, m: &mut Mob) {
        if !g.on {
            return;
        }
        let Some(t) = m.target else { return };
        let (Some(tp), Some(eye)) = (self.ent_pos(t), self.ent_eye(t)) else { return };
        let d2 = dist2(m.pos(), tp);
        // Goal speeds (1.0) multiplied by that of the mount; extended retreats if passenger.
        let (sp, md) = self.spear_mount(m);
        // The carrier turns at once, body included, then its look control follows.
        super::super::goals::mob_look_at_direct(m, tp, eye, 30.0, 30.0);
        self.look_at(m, [tp[0], eye, tp[2]], 30.0, 30.0);
        if g.engage < 0 {
            // Approach (10 blocks) then start of use.
            if d2 > 100.0 {
                self.move_to_entity(m, tp, sp);
                return;
            }
            g.engage = reduced(self.mob_kinetic(m, MAIN_HAND).map_or(0, |k| use_duration(&k)));
            self.mob_start_using(m, MAIN_HAND);
        }
        if g.engage > 0 {
            g.engage -= 1;
            if g.engage == 0 {
                self.mob_stop_using(m);
                let dist = d2.sqrt();
                g.away = self.pig_land_pos_away(m, (9.0 + md - dist).max(0.0), (11.0 + md - dist).max(1.0), 7, tp);
                g.fleeing = 1;
            }
        }
        let flee_over = if g.fleeing > 0 {
            g.fleeing += 1;
            if g.fleeing > reduced(100) {
                g.done = true;
                true
            } else {
                false
            }
        } else {
            false
        };
        if flee_over {
            return;
        }
        if let Some(a) = g.away {
            self.move_to_pos(m, a, sp);
            if m.nav.is_done() {
                if g.fleeing > 0 {
                    g.done = true;
                    return;
                }
                g.away = None;
            }
        } else {
            self.move_to_entity(m, tp, sp);
            if d2 < 4.0 || m.nav.is_done() {
                let dist = d2.sqrt();
                g.away = self.pig_land_pos_away(m, 6.0 + md - dist, 7.0 + md - dist, 7, tp);
            }
        }
    }
}
