//! Shulker box lids, shared by the server and the client: the shape of a box whose lid is off its
//! seat (collision and outline), and what an opening lid sweeps and pushes each tick.

use crate::Aabb;
use crate::piston::STEP;

/// A shulker box whose lid is raised, however little.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lid {
    pub pos: [i32; 3],
    /// State of the box: with another state at `pos`, the box is gone and its lid with it.
    pub state: u32,
    /// Shape local to the cell: the unit cube, half a block longer on the lid's side once open.
    pub shape: rc_data::Aabb,
}

impl Lid {
    /// `facing`: side of the lid (0 down, 1 up, 2 north, 3 south, 4 west, 5 east); `progress`:
    /// 0 closed, 1 open.
    pub fn new(pos: [i32; 3], state: u32, facing: u8, progress: f32) -> Lid {
        let b = zone(facing, -1.0, 0.5 * progress, [0.5, 0.0, 0.5]);
        Lid { pos, state, shape: rc_data::Aabb { min: b.min, max: b.max } }
    }

    /// [`Lid::shape`] as a collision box.
    pub fn collision(&self) -> Aabb {
        Aabb { min: self.shape.min, max: self.shape.max }
    }
}

/// The raised lid of the box of state `state` at `pos`, among `lids`.
pub fn raised_at(lids: &[Lid], state: u32, pos: [i32; 3]) -> Option<&Lid> {
    lids.iter().find(|l| l.pos == pos && l.state == state)
}

/// A raised lid among the cells `lo..=hi`: its shape leaves its cell.
pub fn raised_between(lids: &[Lid], lo: [i32; 3], hi: [i32; 3]) -> bool {
    lids.iter().any(|l| (0..3).all(|a| lo[a] <= l.pos[a] && l.pos[a] <= hi[a]))
}

/// Part of a unit cube standing on `bottom` (centre of its underside) between the openings `from`
/// and `to` toward `facing`, counted from the lid's seat (−1: the whole cube).
pub fn zone(facing: u8, from: f32, to: f32, bottom: [f64; 3]) -> Aabb {
    let step = STEP[usize::from(facing % 6)].map(f64::from);
    let (max, min) = (f64::from(from.max(to)), f64::from(from.min(to)));
    let mut b = Aabb { min: [-0.5, 0.0, -0.5], max: [0.5, 1.0, 0.5] };
    for (k, &s) in step.iter().enumerate() {
        let reach = s * max;
        if reach < 0.0 {
            b.min[k] += reach;
        } else {
            b.max[k] += reach;
        }
        let cut = -s * (1.0 + min);
        if cut < 0.0 {
            b.min[k] -= cut;
        } else if cut > 0.0 {
            b.max[k] -= cut;
        }
    }
    b.offset(bottom[0], bottom[1], bottom[2])
}

/// One tick of the opening of the box at `pos`, its lid going from `from` to `to`: the zone it
/// sweeps (a full block over the whole opening, twice what its shape gains) and the movement of
/// every entity found there, 0.01 more than the zone is thick. A lid already open that is told to
/// open again (one of two viewers leaves) sweeps a zone without thickness.
pub fn opening(pos: [i32; 3], facing: u8, from: f32, to: f32) -> (Aabb, [f64; 3]) {
    let p = pos.map(f64::from);
    let b = zone(facing, from, to, [p[0] + 0.5, p[1], p[2] + 0.5]);
    let step = STEP[usize::from(facing % 6)];
    (b, std::array::from_fn(|k| (b.max[k] - b.min[k] + 0.01) * f64::from(step[k])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Half-open lid, upward then westward: the cube is a quarter of a block longer on that side
    /// alone. First step of an opening: a tenth of a block above the box, moving by 0.11.
    #[test]
    fn a_lid_lengthens_its_box_and_sweeps_twice_as_fast() {
        let up = Lid::new([3, 64, -5], 7, 1, 0.5).shape;
        assert_eq!((up.min, up.max), ([0.0; 3], [1.0, 1.25, 1.0]));
        let west = Lid::new([3, 64, -5], 7, 4, 0.5).shape;
        assert_eq!((west.min, west.max), ([-0.25, 0.0, 0.0], [1.0; 3]));
        let (area, d) = opening([3, 64, -5], 1, 0.0, 0.1);
        assert_eq!(area.min, [3.0, 65.0, -5.0]);
        assert!((area.max[1] - 65.1).abs() < 1e-6 && area.max[0] == 4.0 && area.max[2] == -4.0, "{area:?}");
        assert!(d[0] == 0.0 && (d[1] - 0.11).abs() < 1e-6 && d[2] == 0.0, "{d:?}");
        let (area, d) = opening([3, 64, -5], 0, 0.9, 1.0);
        assert!((area.min[1] - 63.0).abs() < 1e-6 && (area.max[1] - 63.1).abs() < 1e-6, "{area:?}");
        assert!((d[1] + 0.11).abs() < 1e-6, "{d:?}");
    }

    /// Shulker boxes in every cell, their lids open or closed.
    struct Boxes {
        state: u32,
        open: bool,
    }

    impl crate::World for Boxes {
        fn state(&self, _: i32, _: i32, _: i32) -> Option<u32> {
            Some(self.state)
        }
        fn collision(&self, _: i32, _: i32, _: i32, out: &mut Vec<Aabb>) -> bool {
            out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
            false
        }
        fn open_lid(&self, _: i32, _: i32, _: i32) -> bool {
            self.open
        }
    }

    /// The local player is pushed out of a closed box, never out of an open one.
    #[test]
    fn an_open_box_does_not_suffocate_the_player() {
        let Some(d) = rc_testdata::version_data() else { return };
        let mut t = crate::Tables::new(&d);
        let block = d.blocks.iter().position(|b| b.name == "minecraft:white_shulker_box").expect("shulker box");
        t.set_block_tags(&[("minecraft:causes_suffocation".into(), vec![block as i32])]);
        let state = d.blocks[block].default_state;
        assert!(t.suffocating(state), "a closed box suffocates");
        let p = crate::Player::new([0.5, 64.0, 0.5], 0.0, 0.0);
        assert!(p.suffocates_at(&Boxes { state, open: false }, &t, 0, 0));
        assert!(!p.suffocates_at(&Boxes { state, open: true }, &t, 0, 0));
    }
}
