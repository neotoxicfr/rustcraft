//! What a fast movement crosses that forgets a fall: water, the blocks that cancel falls.

use rc_data::inside;

use crate::{Fluid, Tables, World, state_of};

/// A move `mv` from `from` of at least one block crosses, within its first 8 blocks, water or a
/// block that cancels falls (climbables, sweet berry bush, cobweb): the fall distance restarts
/// from zero (any entity's move, before its landing is worked out). Shorter moves never test.
/// `also`: other states that forget the fall of the one moving (the portals, for a player).
pub fn move_resets_fall(
    w: &dyn World,
    t: &Tables,
    from: [f64; 3],
    mv: [f64; 3],
    also: impl Fn(u32) -> bool,
) -> bool {
    let len2 = mv[0] * mv[0] + mv[1] * mv[1] + mv[2] * mv[2];
    if len2 < 1.0 {
        return false;
    }
    let len = len2.sqrt();
    let d = mv.map(|v| v * (len.min(8.0) / len));
    let mut cell = from.map(|v| v.floor() as i32);
    let step = d.map(|v| if v == 0.0 { 0 } else { v.signum() as i32 });
    let delta: [f64; 3] = std::array::from_fn(|i| if step[i] == 0 { f64::MAX } else { 1.0 / d[i].abs() });
    let mut tmax: [f64; 3] = std::array::from_fn(|i| match step[i] {
        1 => (f64::from(cell[i]) + 1.0 - from[i]) * delta[i],
        -1 => (from[i] - f64::from(cell[i])) * delta[i],
        _ => f64::MAX,
    });
    for _ in 0..64 {
        if touches(cell, reset_height(w, t, cell, &also), from, d) {
            return true;
        }
        let a = if tmax[0] < tmax[1] {
            if tmax[0] < tmax[2] { 0 } else { 2 }
        } else if tmax[1] < tmax[2] {
            1
        } else {
            2
        };
        if tmax[a] > 1.0 {
            return false;
        }
        cell[a] += step[a];
        tmax[a] += delta[a];
    }
    false
}

/// Height of what forgets a fall in `cell` (0: nothing): the whole cell for a block that cancels
/// falls, the water's own height (also inside a water-filled block, 1 under more water).
fn reset_height(w: &dyn World, t: &Tables, cell: [i32; 3], also: impl Fn(u32) -> bool) -> f64 {
    let s = state_of(w, cell);
    if t.climbable(s) || matches!(t.inside(s), inside::WEB | inside::BERRY_BUSH) || also(s) {
        1.0
    } else if t.fluids.fluid(s) != Fluid::Water {
        0.0
    } else if t.fluids.fluid(state_of(w, [cell[0], cell[1] + 1, cell[2]])) == Fluid::Water {
        1.0
    } else {
        f64::from(t.fluids.height[s as usize])
    }
}

/// Does the segment `from + t·d` (t in [0, 1]) touch the bottom `height` of the cell?
fn touches(cell: [i32; 3], height: f64, from: [f64; 3], d: [f64; 3]) -> bool {
    if height <= 0.0 {
        return false;
    }
    let lo = cell.map(f64::from);
    let hi = [lo[0] + 1.0, lo[1] + height, lo[2] + 1.0];
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for i in 0..3 {
        if d[i].abs() < 1.0e-12 {
            if from[i] < lo[i] || from[i] > hi[i] {
                return false;
            }
        } else {
            let (a, b) = ((lo[i] - from[i]) / d[i], (hi[i] - from[i]) / d[i]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests;
