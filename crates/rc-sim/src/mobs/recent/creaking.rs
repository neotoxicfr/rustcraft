//! Creaking (`server-mobs.md` § 4.F14): brain (core, idle, fight), frozen when a
//! player looks at it (then activates within 12 blocks), linked to its creaking heart
//! (invulnerable as long as the heart protects it, tears down in 45 ticks when the heart is
//! broken), path limited to 32 blocks from the heart.

use rc_data::PropKey;

use super::super::brainy::brain::{Act, Bk, Brain, K, Sn, Spd, St, act, core, look_sometimes, move_sink, run_one, seq};
use super::super::jrand::JRand;
use super::super::mob::{Ent, Mob};
use super::super::mth::{DEG, cos, sin};
use super::xbrain::{Find, Hook, Stop, XBk};
use crate::server::Server;

/// Activation distance (squared): 12 blocks.
const ACTIVATION_RANGE_SQ: f64 = 144.0;

pub fn brain(rng: &mut JRand) -> Brain {
    let core_nodes = seq(
        0,
        Act::Core,
        vec![
            Bk::X(XBk::Wrap { inner: Box::new(Bk::Swim { chance: 0.8 }), hook: Hook::CanMove }),
            Bk::LookSink { lo: 45, hi: 90 },
            move_sink(),
        ],
    );
    let idle = seq(
        10,
        Act::Idle,
        vec![
            Bk::X(XBk::StartAttack(Find::CreakingPlayer)),
            look_sometimes(8.0, false),
            run_one(
                &[],
                0x4352_4541,
                vec![
                    (Bk::Stroll { speed: 0.3, from_water: true }, 2),
                    (Bk::WalkFromLook { speed: Spd::Fixed(0.3), close: 3, axolotl: false }, 2),
                    (Bk::DoNothing { lo: 30, hi: 60 }, 1),
                ],
            ),
        ],
    );
    let fight = seq(
        10,
        Act::Fight,
        vec![
            Bk::WalkToAttack(Spd::Fixed(1.0)),
            Bk::X(XBk::Wrap { inner: Box::new(Bk::Melee { cd: 40 }), hook: Hook::CanMove }),
            Bk::X(XBk::StopAttack { why: Stop::CreakingUnreachable, positives: 0 }),
        ],
    );
    Brain::new(
        rng,
        &[Sn::Living, Sn::Players],
        vec![
            (core(), core_nodes),
            (act(Act::Idle, &[], &[]), idle),
            (act(Act::Fight, &[(K::Attack, St::Present)], &[]), fight),
        ],
    )
}

/// Frozen → idle; otherwise fight, then idle.
pub fn update_activity(m: &Mob, b: &mut Brain) {
    if !m.rec.can_move {
        b.use_default();
    } else {
        b.first_valid(&[Act::Fight, Act::Idle]);
    }
}

/// Linked heart (own path maluses follow `home`).
pub fn set_transient(m: &mut Mob, home: [i32; 3]) {
    m.rec.home = Some(home);
}

/// A creaking's tick (server): without its heart's protection, the linked creaking dies.
pub fn pre_tick(s: &mut Server, m: &mut Mob) {
    let Some(home) = m.rec.home else { return };
    if !s.heart_is_protector(home, m) {
        m.health = 0.0;
    }
}

/// Linked creaking that tears down (45 ticks, then breaks apart).
pub fn tick_death(s: &mut Server, m: &mut Mob) -> bool {
    if m.rec.home.is_none() || !m.rec.tearing_down {
        return false;
    }
    m.death_time += 1;
    if m.death_time > 45 && !m.removed {
        tear_down(s, m);
    }
    true
}

/// Pale oak wood particles (100) and awake heart particles (10), death sound, removal.
pub fn tear_down(s: &mut Server, m: &mut Mob) {
    let b = m.bbox();
    let c = [(b.min[0] + b.max[0]) * 0.5, (b.min[1] + b.max[1]) * 0.5, (b.min[2] + b.max[2]) * 0.5];
    let spread = [
        ((b.max[0] - b.min[0]) * 0.3) as f32,
        ((b.max[1] - b.min[1]) * 0.3) as f32,
        ((b.max[2] - b.min[2]) * 0.3) as f32,
    ];
    if let Some(wood) = s.default_state_of("minecraft:pale_oak_wood") {
        s.state_particles("minecraft:block_crumble", wood, c, spread, 0.0, 100);
    }
    if let Some(heart) = s.default_state_of("minecraft:creaking_heart")
        && let Some(awake) = s.with_prop(heart, PropKey::CreakingHeartState, "awake")
    {
        s.state_particles("minecraft:block_crumble", awake, c, spread, 0.0, 10);
    }
    let death = m.death_sound();
    s.make_sound(m, death);
    m.removed = true;
}

/// The responsible for a hurt, noted as for any mob; the player who hurt it, if any, still in the
/// game. The creaking takes the player who hit it for the one it deals with only while no player
/// has activated it: the hit does not change its target.
fn blame(s: &mut Server, m: &mut Mob, ty: &str, by: Option<Ent>) -> bool {
    s.mob_blames(m, ty, by);
    if by == Some(Ent::Player) && !m.rec.active {
        s.bind_mob_to_installed_player(m);
    }
    s.credited_player(m).is_some()
}

/// Death attributed to the source, convulsion sound; then tears down.
pub fn death_effects(s: &mut Server, m: &mut Mob, ty: &str, by: Option<Ent>) {
    blame(s, m, ty, by);
    s.mob_die(m, ty, by);
    s.make_sound(m, "minecraft:entity.creaking.twitch");
    m.rec.tearing_down = true;
    m.health = 0.0;
}

/// The overridden server-side damage computation: linked creaking, invulnerable; the heart
/// suffers if a player is responsible.
pub fn before_hurt(s: &mut Server, m: &mut Mob, ty: &str, by: Option<Ent>) -> Option<bool> {
    let home = m.rec.home?;
    if s.dmg_tag(ty, "minecraft:bypasses_invulnerability") {
        return None;
    }
    if m.rec.invul_anim > 0 || m.dead || m.health <= 0.0 {
        return Some(false);
    }
    // Living direct source or projectile, or responsible player: the author of the hit, the owner of
    // the wolf that bites, or the player still remembered from an earlier hit.
    let player = blame(s, m, ty, by);
    let direct_ok = by.is_some() || s.dmg_tag(ty, "minecraft:is_projectile");
    if !direct_ok && !player {
        return Some(false);
    }
    m.rec.invul_anim = 8;
    s.mob_event(m, 66);
    s.mob_game_event(m, "minecraft:entity_action");
    if s.heart_is_protector(home, m) {
        if player {
            s.heart_creaking_hurt(home, m);
        }
        let h = super::hurt_sound(m, false).unwrap_or_else(|| m.hurt_sound());
        s.make_sound(m, h);
    }
    Some(true)
}

/// The AI step (start): animations, then "can move" recomputed (freeze and unfreeze sounds).
pub fn pre_ai_step(s: &mut Server, m: &mut Mob) {
    if m.rec.invul_anim > 0 {
        m.rec.invul_anim -= 1;
    }
    if m.rec.attack_anim > 0 {
        m.rec.attack_anim -= 1;
    }
    let was = m.rec.can_move;
    let now = check_can_move(s, m);
    if now != was {
        s.mob_game_event(m, "minecraft:entity_action");
        if now {
            s.make_sound(m, "minecraft:entity.creaking.unfreeze");
        } else {
            // Navigation cut, no movement input.
            m.nav.stop();
            m.xxa = 0.0;
            m.yya = 0.0;
            m.zza = 0.0;
            m.speed = 0.0;
            m.vel = [0.0; 3];
            s.make_sound(m, "minecraft:entity.creaking.freeze");
        }
    }
    m.rec.can_move = now;
}

/// What one player does to the creaking.
#[derive(Clone, Copy, PartialEq)]
enum PlayerEffect {
    /// It may not fight them.
    Nothing,
    /// A potential target, not stopping it.
    Threat,
    /// Their gaze freezes the active creaking.
    Freezes,
    /// Their gaze from close by activated the creaking, against them.
    Activated,
}

/// Frozen if an attackable player looks at it; activates within 12 blocks. The players are
/// those its sensor found nearby, nearest first.
fn check_can_move(s: &mut Server, m: &mut Mob) -> bool {
    let lan = s.lan.is_some();
    let sensed = match m.bm.brain.as_ref() {
        Some(b) if lan => b.nearby_players.len(),
        Some(b) => b.mem.players.v.as_ref().map_or(0, Vec::len),
        None => 0,
    };
    let active = m.rec.active;
    if sensed == 0 {
        if active {
            deactivate(s, m);
        }
        return true;
    }
    let mut potential = false;
    let stopped = if lan {
        effects_of_nearby_players(s, m, active, &mut potential)
    } else {
        // Singleplayer: the sensed players are at most the player.
        stops_it(installed_player_effect(s, m, active), &mut potential)
    };
    if stopped {
        return false;
    }
    if !potential && active {
        deactivate(s, m);
    }
    true
}

/// Notes a potential target; true if the player's gaze stops the creaking.
fn stops_it(effect: PlayerEffect, potential: &mut bool) -> bool {
    *potential |= effect != PlayerEffect::Nothing;
    matches!(effect, PlayerEffect::Freezes | PlayerEffect::Activated)
}

/// The local network's players its sensor found nearby, each tried with them installed: the one
/// whose gaze activates it becomes the player it deals with (and stays installed for its tick);
/// otherwise the player installed before comes back.
fn effects_of_nearby_players(s: &mut Server, m: &mut Mob, active: bool, potential: &mut bool) -> bool {
    // Copied on the stack (eight players at most): the mob is borrowed again for each one.
    let nearby: smallvec::SmallVec<[i32; 8]> =
        m.bm.brain.as_ref().map(|b| b.nearby_players.iter().copied().collect()).unwrap_or_default();
    let before = s.installed_seat();
    let mut stopped = false;
    for id in nearby {
        let Some(seat) = s.seat_of_player_here(id) else { continue };
        s.install_player_for_mob(m, seat);
        let effect = installed_player_effect(s, m, active);
        if effect == PlayerEffect::Activated {
            m.bind_to_player(id);
            return true;
        }
        if stops_it(effect, potential) {
            stopped = true;
            break;
        }
    }
    s.install_player_for_mob(m, before);
    stopped
}

/// What the installed player does to the creaking (`active`: it was active before).
fn installed_player_effect(s: &mut Server, m: &mut Mob, active: bool) -> PlayerEffect {
    if !s.bz_mob_can_attack(m, Ent::Player) {
        return PlayerEffect::Nothing;
    }
    let disguised = s.slots[5].as_ref().is_some_and(|h| s.item_tag(&h.id, "minecraft:gaze_disguise_equipment"));
    let eye = m.eye_y();
    let heights = [eye, m.pos()[1] + 0.5 * m.scale, (eye + m.pos()[1]) / 2.0];
    if (!active || !disguised) && s.player_looks_at(m, 0.5, &heights) {
        if active {
            return PlayerEffect::Freezes;
        }
        let pp = s.pos;
        let d = (0..3).map(|i| (pp[i] - m.pos()[i]).powi(2)).sum::<f64>();
        if d < ACTIVATION_RANGE_SQ {
            activate(s, m);
            return PlayerEffect::Activated;
        }
    }
    PlayerEffect::Threat
}

fn activate(s: &mut Server, m: &mut Mob) {
    if let Some(b) = m.bm.brain.as_mut() {
        b.mem.attack.set(Ent::Player);
    }
    s.mob_game_event(m, "minecraft:entity_action");
    s.make_sound(m, "minecraft:entity.creaking.activate");
    m.rec.active = true;
}

fn deactivate(s: &mut Server, m: &mut Mob) {
    if let Some(b) = m.bm.brain.as_mut() {
        b.mem.attack.erase();
    }
    s.mob_game_event(m, "minecraft:entity_action");
    s.make_sound(m, "minecraft:entity.creaking.deactivate");
    m.rec.active = false;
}

/// The eyes of a player its sensor found nearby in the box more than 4 tests in a row (one count
/// for all the players, whoever is in the box).
pub fn player_stuck_in_you(s: &Server, m: &mut Mob) -> bool {
    m.rec.stuck_counter = if nearby_player_eyes_inside(s, m) { m.rec.stuck_counter + 1 } else { 0 };
    m.rec.stuck_counter > 4
}

fn nearby_player_eyes_inside(s: &Server, m: &Mob) -> bool {
    let Some(brain) = m.bm.brain.as_ref() else { return false };
    let b = m.bbox();
    let inside = |p: [f64; 3], eye_h: f64| {
        let eye = [p[0], p[1] + eye_h, p[2]];
        (0..3).all(|i| eye[i] >= b.min[i] && eye[i] < b.max[i])
    };
    if s.lan.is_none() {
        let sensed = brain.mem.players.v.as_ref().is_some_and(|p| p.contains(&Ent::Player));
        return sensed && inside(s.pos, s.player_eye_h());
    }
    let near = &brain.nearby_players;
    (near.contains(&s.player_id) && s.player_stands_here() && inside(s.pos, s.player_eye_h()))
        || s.kept_players().any(|(_, c)| {
            near.contains(&c.player_id)
                && s.stands_here(&c.client_world)
                && inside(c.pos, super::super::guest_dims(c).2)
        })
}

impl Server {
    /// The player's gaze passes
    /// through the cone toward one of the heights, and the view (visual shapes) is clear.
    pub(crate) fn player_looks_at(&self, m: &Mob, cone: f64, heights: &[f64]) -> bool {
        let (f, g) = (self.pitch * DEG, -self.yaw * DEG);
        let (h, i, j, k) = (cos(g), sin(g), cos(f), sin(f));
        let look = [f64::from(i * j), f64::from(-k), f64::from(h * j)];
        let look = crate::mobs::mth::normalize(look);
        let eye = self.player_eye_y();
        for &gh in heights {
            let dir = [m.pos()[0] - self.pos[0], gh - eye, m.pos()[2] - self.pos[2]];
            let n = crate::mobs::mth::normalize(dir);
            let dot = look[0] * n[0] + look[1] * n[1] + look[2] * n[2];
            if dot > 1.0 - cone {
                let from = [self.pos[0], eye, self.pos[2]];
                let to = [m.pos()[0], gh, m.pos()[2]];
                let d = ((0..3).map(|x| (to[x] - from[x]).powi(2)).sum::<f64>()).sqrt();
                if d <= 128.0 && !self.clip_visual(from, to) {
                    return true;
                }
            }
        }
        false
    }

    /// Does the segment touch a block's visual shape? Glass,
    /// panes, bars and powder snow hide nothing; fences at outline height;
    /// full mud and soul sand; layered snow according to its thickness.
    pub(crate) fn clip_visual(&self, from: [f64; 3], to: [f64; 3]) -> bool {
        if from == to {
            return false;
        }
        let lerp = |k: f64, a: f64, b: f64| a + k * (b - a);
        let te: [f64; 3] = std::array::from_fn(|i| lerp(-1.0e-7, to[i], from[i]));
        let fe: [f64; 3] = std::array::from_fn(|i| lerp(-1.0e-7, from[i], to[i]));
        let mut cell = fe.map(|v| v.floor() as i32);
        if self.visual_cell_hit(cell, from, to) {
            return true;
        }
        let d: [f64; 3] = std::array::from_fn(|i| te[i] - fe[i]);
        let sign = d.map(|v| {
            if v > 0.0 {
                1
            } else if v < 0.0 {
                -1
            } else {
                0
            }
        });
        let delta: [f64; 3] = std::array::from_fn(|i| if sign[i] == 0 { f64::MAX } else { f64::from(sign[i]) / d[i] });
        let frac = |v: f64| v - v.floor();
        let mut t: [f64; 3] =
            std::array::from_fn(|i| delta[i] * if sign[i] > 0 { 1.0 - frac(fe[i]) } else { frac(fe[i]) });
        while t[0] <= 1.0 || t[1] <= 1.0 || t[2] <= 1.0 {
            let a = if t[0] < t[1] {
                if t[0] < t[2] { 0 } else { 2 }
            } else if t[1] < t[2] {
                1
            } else {
                2
            };
            cell[a] += sign[a];
            t[a] += delta[a];
            if self.visual_cell_hit(cell, from, to) {
                return true;
            }
        }
        false
    }

    pub(crate) fn visual_cell_hit(&self, cell: [i32; 3], from: [f64; 3], to: [f64; 3]) -> bool {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let c = cell.map(f64::from);
        let p = [from[0] + d[0] * 0.001, from[1] + d[1] * 0.001, from[2] + d[2] * 0.001];
        self.visual_boxes(cell).any(|b| {
            (0..3).all(|k| p[k] - c[k] >= b.min[k] && p[k] - c[k] < b.max[k])
                || super::super::arrows::ray_t(&b.offset(c[0], c[1], c[2]), from, d).is_some()
        })
    }

    /// Visual shapes of a cell (block units), read in place: a line of sight is traced every tick
    /// a player looks at a creaking.
    pub(crate) fn visual_boxes(&self, p: [i32; 3]) -> impl Iterator<Item = rc_physics::Aabb> + '_ {
        let s = self.st(p);
        let name = self.state_name(s).trim_start_matches("minecraft:");
        let transparent = name == "glass"
            || name == "tinted_glass"
            || name.ends_with("_stained_glass")
            || name.ends_with("_pane")
            || name == "iron_bars"
            || name.ends_with("copper_bars")
            || name == "powder_snow"
            || (name.contains("copper_grate"));
        // Height of a shape as wide as the cell, for the blocks not seen like their collision shape.
        let full_width = if name == "mud" || name == "soul_sand" {
            Some(1.0)
        } else if name == "snow" {
            let layers = self.view().get(s, PropKey::Layers).and_then(|v| v.parse::<f64>().ok());
            Some(layers.unwrap_or(1.0) * 2.0 / 16.0)
        } else {
            None
        };
        let collision = if transparent || full_width.is_some() { &[][..] } else { self.phys.shape(s) };
        let top = if name.ends_with("_fence") { 1.0 } else { f64::INFINITY };
        let seen = collision
            .iter()
            .map(move |b| rc_physics::Aabb { min: b.min, max: [b.max[0], b.max[1].min(top), b.max[2]] });
        full_width.map(|h| rc_physics::Aabb { min: [0.0; 3], max: [1.0, h, 1.0] }).into_iter().chain(seen)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests_g3f13::{finish, open};

    /// What hides a creaking from a gaze: mud and soul sand as full cells, snow by its layers,
    /// fences no higher than their block, nothing for glass, the collision shape otherwise.
    #[test]
    fn visual_shapes_of_the_blocks_seen_unlike_their_collision() {
        let (mut p, dir) = open("creaking-visual");
        for (x, block) in [
            (1, "mud"),
            (2, "soul_sand"),
            (3, "snow[layers=3]"),
            (4, "oak_fence[east=true]"),
            (5, "white_stained_glass"),
            (6, "oak_slab"),
            (7, "oak_stairs"),
        ] {
            let src = p.s.server_source();
            assert!(p.s.perform(src, &format!("setblock {x} -60 0 minecraft:{block}")).0, "{block}");
        }
        let tops = |x: i32| p.s.visual_boxes([x, -60, 0]).map(|b| b.max[1]).collect::<Vec<_>>();
        assert_eq!(tops(1), [1.0]);
        assert_eq!(tops(2), [1.0]);
        assert_eq!(tops(3), [0.375]);
        assert!(!tops(4).is_empty() && tops(4).iter().all(|&y| y == 1.0), "fence: {:?}", tops(4));
        assert!(tops(5).is_empty());
        assert_eq!(tops(6), [0.5]);
        for x in [6, 7] {
            let shape = p.s.phys.shape(p.s.st([x, -60, 0]));
            assert!(p.s.visual_boxes([x, -60, 0]).eq(shape.iter().copied()), "cell {x}");
        }
        // Just over the slab: seen; through it: hidden.
        assert!(!p.s.visual_cell_hit([6, -60, 0], [5.5, -59.4, 0.5], [7.5, -59.4, 0.5]));
        assert!(p.s.visual_cell_hit([6, -60, 0], [5.5, -59.6, 0.5], [7.5, -59.6, 0.5]));
        finish(p, dir);
    }
}
