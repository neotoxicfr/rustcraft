//! The fall of a tick: what the movements crossed that forgets it (water, the blocks that cancel
//! falls), then the descent added.

use rc_data::inside;

use crate::body::Move;
use crate::{Aabb, Fluid, Tables, World, l2, state_of, sub};

/// What the movements of a tick crossed that acts on a fall.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CrossedByFall {
    /// The feet went through a block that cancels falls: what was fallen before is forgotten.
    pub forgotten: bool,
    /// The box went through water: the whole fall is forgotten, this tick's included.
    pub water: bool,
}

/// Blocks that cancel falls: climbables, sweet berry bush, cobweb.
pub fn forgets_fall(t: &Tables, s: u32) -> bool {
    t.climbable(s) || matches!(t.inside(s), inside::WEB | inside::BERRY_BUSH)
}

/// Fall distance after movements that went `dy` up in all: a descent adds to it, then water
/// (crossed, or touched at the start of the tick) forgets it all and lava halves it.
pub fn fall_after(fall: f64, dy: f64, water: bool, lava: bool) -> f64 {
    let fall = if dy < 0.0 { fall - dy } else { fall };
    match (water, lava) {
        (true, _) => 0.0,
        (_, true) => fall * 0.5,
        _ => fall,
    }
}

/// What the movements `moves` of a body crossed that acts on its fall (`box_at`: its box at a
/// position), axis by axis, each cell counted the first time the box meets it only. `touched`:
/// other states that forget the fall as soon as the box meets their cell (a player's portals).
/// `seen`: the caller's buffer.
pub fn crossed_by_fall(
    moves: impl Iterator<Item = Move>,
    box_at: impl Fn([f64; 3]) -> Aabb,
    touched: impl Fn(u32) -> bool,
    seen: &mut Vec<[i32; 3]>,
    w: &dyn World,
    t: &Tables,
) -> CrossedByFall {
    seen.clear();
    let mut found = CrossedByFall::default();
    let mut between = |from: [f64; 3], to: [f64; 3]| {
        let e = f64::from(1.0e-5f32);
        let (a, b) = (box_at(from).deflate(e), box_at(to).deflate(e));
        let lo: [i32; 3] = std::array::from_fn(|i| a.min[i].min(b.min[i]).floor() as i32);
        let hi: [i32; 3] = std::array::from_fn(|i| a.max[i].max(b.max[i]).floor() as i32);
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let c = [x, y, z];
                    let s = state_of(w, c);
                    let (block, water, touch) = (forgets_fall(t, s), t.fluids.fluid(s) == Fluid::Water, touched(s));
                    if !(block || water || touch) || seen.contains(&c) {
                        continue;
                    }
                    seen.push(c);
                    let (start, way) = (box_at(from), sub(to, from));
                    found.forgotten |= block && path_enters(cell_box(c, 1.0), from, to);
                    found.forgotten |= touch && box_meets(&start, way, cell_box(c, 1.0));
                    found.water |= water && !found.water && box_meets(&start, way, water_box(w, t, c));
                }
            }
        }
    };
    for (from, to, d) in moves {
        let travel = sub(to, from);
        match d {
            Some(d) if l2(travel) > 0.0 => {
                // Y first, then X and Z, the smaller of the two last.
                let order = if d[0].abs() < d[2].abs() { [1, 2, 0] } else { [1, 0, 2] };
                let mut p = from;
                for a in order {
                    if travel[a] != 0.0 {
                        let mut q = p;
                        q[a] += travel[a];
                        between(p, q);
                        p = q;
                    }
                }
            }
            _ => between(from, to),
        }
    }
    found
}

/// The bottom `height` of a cell.
fn cell_box(c: [i32; 3], height: f64) -> Aabb {
    let min = c.map(f64::from);
    Aabb { min, max: [min[0] + 1.0, min[1] + height, min[2] + 1.0] }
}

/// Box of the water of a cell (also inside a water-filled block), whole under more water.
fn water_box(w: &dyn World, t: &Tables, c: [i32; 3]) -> Aabb {
    let covered = t.fluids.fluid(state_of(w, [c[0], c[1] + 1, c[2]])) == Fluid::Water;
    cell_box(c, if covered { 1.0 } else { f64::from(t.fluids.height[state_of(w, c) as usize]) })
}

/// Does the box `b`, moved by `d`, meet `o` on its way?
fn box_meets(b: &Aabb, d: [f64; 3], o: Aabb) -> bool {
    let half: [f64; 3] = std::array::from_fn(|i| (b.max[i] - b.min[i]) * 0.5);
    let center: [f64; 3] = std::array::from_fn(|i| b.min[i] + half[i]);
    let grown = Aabb {
        min: std::array::from_fn(|i| o.min[i] - half[i] + 1.0e-7),
        max: std::array::from_fn(|i| o.max[i] + half[i] - 1.0e-7),
    };
    span_inside(&grown, center, d).is_some()
}

/// Does the path `from` to `to` go through the inside of `b`? A path too short, one that stops on a
/// face or leaves from it outwards do not.
pub fn path_enters(b: Aabb, from: [f64; 3], to: [f64; 3]) -> bool {
    let d = sub(to, from);
    l2(d) >= 1.0e-7 && span_inside(&b, from, d).is_some_and(|(t0, t1)| t0 < t1)
}

/// Part of the path `from + t·d` (t in [0, 1]) in `b`, bounds included.
fn span_inside(b: &Aabb, from: [f64; 3], d: [f64; 3]) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for i in 0..3 {
        if d[i].abs() < 1.0e-12 {
            if from[i] < b.min[i] || from[i] > b.max[i] {
                return None;
            }
        } else {
            let (x, y) = ((b.min[i] - from[i]) / d[i], (b.max[i] - from[i]) / d[i]);
            t0 = t0.max(x.min(y));
            t1 = t1.min(x.max(y));
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((t0, t1))
}

#[cfg(test)]
mod tests;
