//! Wither (`server-mobs.md`, rendering): body, three heads, invulnerability texture,
//! energy armor at half health, summoning scale.
//!
//! Entry points (called by `entity_render.rs` before its own rules):
//! - `layers`: body (cutout) and, at half health, armor ("energy swirl" pass);
//! - `skin`: bit 0 = invulnerability texture, bit 1 = armor;
//! - `animate`: rib cage, tail (oscillation), heads;
//! - `scale`: 2, reduced during the summoning;
//! - `swirl_offset`: texture offset of the armor;
//! - `track`: aim of the side heads (client state per tick).
//!
//! Client state: `extra[0..2]` = pitch of the right and left heads, `extra[2..4]` = absolute yaw
//! (degrees). Metadata: 16, 17, 18 = targets of the three heads (network ids), 19 = invulnerability
//! ticks; health = 9.

use super::*;
use crate::entities::Entities;

const KIND: &str = "wither";
const HEALTH_MAX: f32 = 300.0;
const DEG: f32 = PI / 180.0;

pub(super) fn layers(
    _r: &EntityRenderer,
    k: &str,
    _baby: bool,
    skin: u32,
) -> Option<Vec<(String, String, Pass, Wool)>> {
    if k != KIND {
        return None;
    }
    let tex = if skin & 1 != 0 { "entity/wither/wither_invulnerable" } else { "entity/wither/wither" };
    let mut v = vec![("minecraft:wither#main".to_owned(), tex.to_owned(), Pass::Cutout, Wool::None)];
    if skin & 2 != 0 {
        v.push(("minecraft:wither#armor".to_owned(), "entity/wither/wither_armor".to_owned(), Pass::Swirl, Wool::None));
    }
    Some(v)
}

/// Remaining invulnerability ticks (0 outside the summoning).
fn invulnerable(e: &Entity) -> i32 {
    e.meta_int(19).unwrap_or(0).max(0)
}

fn powered(e: &Entity) -> bool {
    matches!(e.meta.get(&9), Some(rc_proto_v777::entity::Meta::Float(h)) if *h <= HEALTH_MAX / 2.0)
}

pub(super) fn skin(_r: &EntityRenderer, e: &Entity) -> Option<u32> {
    if e.kind != KIND {
        return None;
    }
    // The game tests `floor(ticks − partial)`: one tick less over almost the whole frame.
    let n = (invulnerable(e) - 1).max(0);
    let invulnerable_texture = n > 0 && (n > 80 || n / 5 % 2 != 1);
    Some(u32::from(invulnerable_texture) | u32::from(powered(e)) << 1)
}

pub(super) fn shadow(k: &str) -> Option<(f32, f32)> {
    (k == KIND).then_some((1.0, 1.0))
}

pub(super) fn scale(e: &Entity, pt: f32, scale: &mut Vec3) {
    if e.kind != KIND {
        return;
    }
    let ticks = invulnerable(e) as f32 - pt;
    let mut s = 2.0;
    if ticks > 0.0 {
        s -= ticks / 220.0 * 0.5;
    }
    *scale *= s;
}

pub(super) fn animate(p: &mut Pose<'_>, e: &Entity, s: &AnimState, pt: f32) -> bool {
    if e.kind != KIND {
        return false;
    }
    let body = rot_lerp(pt, e.body_o, e.body);
    for (i, name) in ["right_head", "left_head"].into_iter().enumerate() {
        let (x, y) = (e.extra[i], e.extra[2 + i]);
        p.set(name, |h| {
            h[3] = x * DEG;
            h[4] = (y - body) * DEG;
        });
    }
    let anim = table_cos(s.age * 0.1);
    let rib = (0.065 + 0.05 * anim) * PI;
    p.set("ribcage", |r| r[3] = rib);
    p.set("tail", |t| {
        t[1] = 6.9 + table_cos(rib) * 10.0;
        t[2] = -0.5 + table_sin(rib) * 10.0;
        t[3] = (0.265 + 0.1 * anim) * PI;
    });
    p.set("center_head", |h| {
        h[4] = s.yaw;
        h[3] = s.pitch;
    });
    true
}

/// (u, v) offset of the armor texture, in [0, 1[: `(cos(0.02 t) × 3, 0.01 t)` modulo 1.
pub(super) fn swirl_offset(t: f32) -> (f32, f32) {
    use rc_data::java_math::remainder_by_one;
    (remainder_by_one(table_cos(t * 0.02) * 3.0), remainder_by_one(t * 0.01))
}

/// Moves `a` towards `b` by at most `max` degrees.
fn rotlerp(a: f32, b: f32, max: f32) -> f32 {
    a + rc_data::java_math::wrap_degrees(b - a).clamp(-max, max)
}

thread_local! {
    /// Aims computed by [`track`] before they are written (the targets are read from the same
    /// map), kept between ticks.
    static UPDATES: std::cell::RefCell<Vec<(i32, [f32; 4])>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// One aiming tick of the side heads of each wither: pitch 40°/tick and yaw 10°/tick
/// towards the target (eyes), otherwise yaw towards the body direction.
pub(super) fn track(ents: &mut Entities) {
    let mut updates = UPDATES.take();
    updates.clear();
    for (&id, e) in &ents.map {
        if e.kind != KIND {
            continue;
        }
        let mut x = [e.extra[0], e.extra[1]];
        let mut y = [e.extra[2], e.extra[3]];
        let target_of = |i: usize| {
            let tid = e.meta_int(17 + i as u8).filter(|&t| t > 0)?;
            if tid == ents.local {
                return ents.me.as_ref();
            }
            ents.map.get(&tid)
        };
        for i in 0..2 {
            match target_of(i) {
                Some(t) => {
                    let a = (e.body + 180.0 * i as f32) * DEG;
                    let hx = e.pos[0] + f64::from(table_cos(a)) * 1.3;
                    let hy = e.pos[1] + 2.2;
                    let hz = e.pos[2] + f64::from(table_sin(a)) * 1.3;
                    let eye = f64::from(t.size(&ents.dims).eye);
                    let (xd, yd, zd) = (t.pos[0] - hx, t.pos[1] + eye - hy, t.pos[2] - hz);
                    let sd = (xd * xd + zd * zd).sqrt();
                    let yaw_d = (zd.atan2(xd) as f32).to_degrees() - 90.0;
                    let pitch_d = -(yd.atan2(sd) as f32).to_degrees();
                    x[i] = rotlerp(x[i], pitch_d, 40.0);
                    y[i] = rotlerp(y[i], yaw_d, 10.0);
                }
                None => y[i] = rotlerp(y[i], e.body, 10.0),
            }
        }
        updates.push((id, [x[0], x[1], y[0], y[1]]));
    }
    for (id, v) in updates.drain(..) {
        if let Some(e) = ents.map.get_mut(&id) {
            e.extra[..4].copy_from_slice(&v);
        }
    }
    UPDATES.set(updates);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotlerp_is_clamped_and_wraps() {
        assert_eq!(rotlerp(0.0, 100.0, 10.0), 10.0);
        assert_eq!(rotlerp(0.0, -100.0, 40.0), -40.0);
        // By the shortest path: 170 → -170 goes through 180.
        assert_eq!(rotlerp(170.0, -170.0, 10.0), 180.0);
    }

    /// Two withers without a target turn their side heads towards their own body, 10 degrees per
    /// tick each, tick after tick and with one of them gone: the kept buffer of aims carries
    /// nothing from a tick to the next.
    #[test]
    fn track_aims_every_wither_each_tick() {
        let mut all = Entities { type_names: vec![format!("minecraft:{KIND}")], ..Default::default() };
        for id in [7, 8] {
            let add = rc_proto_v777::entity::AddEntity {
                id,
                uuid: 1000 + id as u128,
                kind: 0,
                pos: [0.5, 64.0, 0.5],
                velocity: [0.0; 3],
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                data: 0,
            };
            all.apply(rc_client::EntityEvent::Add(Box::new(add)));
        }
        all.map.get_mut(&7).expect("first wither").body = 100.0;
        all.map.get_mut(&8).expect("second wither").body = -100.0;
        let yaws = |all: &Entities, id: i32| {
            let e = &all.map[&id];
            [e.extra[2], e.extra[3]]
        };
        for tick in 1..=2 {
            track(&mut all);
            let t = 10.0 * tick as f32;
            assert_eq!(yaws(&all, 7), [t, t], "tick {tick}");
            assert_eq!(yaws(&all, 8), [-t, -t], "tick {tick}");
        }
        all.map.remove(&7);
        track(&mut all);
        assert_eq!(yaws(&all, 8), [-30.0, -30.0]);
    }

    #[test]
    fn swirl_offset_stays_in_range() {
        for t in 0..2000 {
            let (u, v) = swirl_offset(t as f32 * 0.37);
            assert!((-1.0..1.0).contains(&u) && (0.0..1.0).contains(&v));
        }
    }
}
