//! The eight parts of an ender dragon (head, neck, body, three tails, two wings): the crosshair
//! aims at their boxes and never at the dragon itself (`targeting.md` § 3). The server never
//! announces them: the client places them on each tick from the flight history, and their ids are
//! the eight that follow the dragon's.

use super::{Entities, Entity};

/// Ring of the dragon's flight history (`entity_render::dragon`).
const RING: usize = 64;

/// Parts of a dragon, in the order of their ids.
const PARTS: usize = 8;

/// Width and height of each part.
const SIZES: [(f32, f32); PARTS] =
    [(1.0, 1.0), (3.0, 3.0), (5.0, 3.0), (2.0, 2.0), (2.0, 2.0), (2.0, 2.0), (4.0, 2.0), (4.0, 2.0)];

/// Parts of the dragon `e`: position interpolated between the previous and the current tick,
/// width, height.
pub(crate) fn interpolated(e: &Entity, pt: f32) -> [([f64; 3], f32, f32); PARTS] {
    let (old, now) = (feet_at(e, 1, e.pos_o), feet(e));
    let t = f64::from(pt);
    std::array::from_fn(|i| (std::array::from_fn(|a| old[i][a] + (now[i][a] - old[i][a]) * t), SIZES[i].0, SIZES[i].1))
}

/// Feet of the parts at the current tick.
fn feet(e: &Entity) -> [[f64; 3]; PARTS] {
    feet_at(e, 0, e.pos)
}

/// Boxes of the parts at the current tick: what the crosshair aims at.
pub(crate) fn boxes(e: &Entity) -> [rc_physics::Aabb; PARTS] {
    let feet = feet(e);
    std::array::from_fn(|i| {
        let (p, r, h) = (feet[i], f64::from(SIZES[i].0) / 2.0, f64::from(SIZES[i].1));
        rc_physics::Aabb { min: [p[0] - r, p[1], p[2] - r], max: [p[0] + r, p[1] + h, p[2] + r] }
    })
}

/// Id of part `index` of the dragon `dragon`.
pub(crate) fn part_id(dragon: i32, index: usize) -> i32 {
    dragon.wrapping_add(1 + index as i32)
}

impl Entities {
    /// Dragon owning the part `id`, and which part it is: `None` for the id of an entity of the
    /// table (the dragon itself included) or of nothing.
    pub(crate) fn part_owner(&self, id: i32) -> Option<(&Entity, usize)> {
        if self.map.contains_key(&id) {
            return None;
        }
        (0..PARTS).find_map(|index| {
            let owner = self.map.get(&id.wrapping_sub(1 + index as i32))?;
            (owner.kind == "ender_dragon").then_some((owner, index))
        })
    }

    /// Feet of the entity or dragon part `id`, and the entity it belongs to (itself, or the
    /// dragon): what an aimed id stands for.
    pub(crate) fn aimed(&self, id: i32) -> Option<(&Entity, [f64; 3])> {
        if let Some(e) = self.map.get(&id) {
            return Some((e, e.pos));
        }
        self.part_owner(id).map(|(dragon, index)| (dragon, feet(dragon)[index]))
    }

    /// Box of the dragon part `id`, as the last tick placed it.
    pub(crate) fn aimed_part_box(&self, id: i32) -> Option<rc_physics::Aabb> {
        let (dragon, index) = self.part_owner(id)?;
        let ([x, y, z], (width, height)) = (feet(dragon)[index], SIZES[index]);
        let half = f64::from(width) / 2.0;
        Some(rc_physics::Aabb { min: [x - half, y, z - half], max: [x + half, y + f64::from(height), z + half] })
    }

    /// UUID the command suggestions show for the aimed id. A part has one of its own, that no
    /// server knows (the game draws it at random): here worked out from the dragon's.
    pub(crate) fn aimed_uuid(&self, id: i32) -> Option<u128> {
        let whole = self.map.get(&id).map(|e| e.uuid);
        whole.or_else(|| self.part_owner(id).map(|(dragon, index)| dragon.uuid ^ (1 + index as u128)))
    }
}

/// Feet of the parts at the tick `shift` ticks before the last (dragon feet `pos`), placed as the
/// game's client places them on each tick; never placed (no AI from the spawn): at the world
/// origin.
fn feet_at(e: &Entity, shift: usize, pos: [f64; 3]) -> [[f64; 3]; PARTS] {
    use rc_physics::{cos_t, sin_t};
    const DEG: f32 = std::f32::consts::PI / 180.0;
    if e.history.len() < RING {
        return [[0.0; 3]; PARTS];
    }
    let head = e.extra[0] as usize;
    let sitting = matches!(e.meta_int(16), Some(5 | 6 | 7 | 10));
    let get = |k: usize| e.history[(head + RING - ((k + shift) & (RING - 1))) & (RING - 1)];
    let yaw = get(0)[1] as f32;
    let tilt = ((get(5)[0] - get(10)[0]) as f32) * 10.0 * DEG;
    let (cc_tilt, ss_tilt) = (cos_t(tilt), sin_t(tilt));
    let rot1 = yaw * DEG;
    let (ss1, cc1) = (sin_t(rot1), cos_t(rot1));
    let at = |x: f32, y: f64, z: f32| [pos[0] + f64::from(x), pos[1] + y, pos[2] + f64::from(z)];
    let y_off = if sitting { -1.0 } else { (get(5)[0] - get(0)[0]) as f32 };
    let mut out = [[0.0; 3]; PARTS];
    out[2] = at(ss1 * 0.5, 0.0, -cc1 * 0.5);
    out[6] = at(cc1 * 4.5, 2.0, ss1 * 4.5);
    out[7] = at(cc1 * -4.5, 2.0, ss1 * -4.5);
    out[0] = at(ss1 * 6.5 * cc_tilt, f64::from(y_off + ss_tilt * 6.5), -cc1 * 6.5 * cc_tilt);
    out[1] = at(ss1 * 5.5 * cc_tilt, f64::from(y_off + ss_tilt * 5.5), -cc1 * 5.5 * cc_tilt);
    let p1 = get(5);
    for i in 0..3 {
        let p0 = get(12 + i * 2);
        let rot = rot1 + wrap_degrees(p0[1] - p1[1]) * DEG;
        let (ss, cc) = (sin_t(rot), cos_t(rot));
        let dd = (i + 1) as f32 * 2.0;
        out[3 + i] = at(
            -(ss1 * 1.5 + ss * dd) * cc_tilt,
            p0[0] - p1[0] - f64::from((dd + 1.5) * ss_tilt) + 1.5,
            (cc1 * 1.5 + cc * dd) * cc_tilt,
        );
    }
    out
}

/// Angle brought into [−180, 180[ (degrees).
fn wrap_degrees(a: f64) -> f32 {
    let mut v = a % 360.0;
    if v >= 180.0 {
        v -= 360.0;
    }
    if v < -180.0 {
        v += 360.0;
    }
    v as f32
}
