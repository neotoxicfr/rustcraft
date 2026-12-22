//! Flying path evaluators (parrot) and amphibious (turtle) grafted onto the land
//! evaluator (`server-mobs.md` § 3.5), free straight line, stability of destinations.

use super::super::arrows::{CellWalk, clip_boxes};
use super::super::env::Fluid;
use super::super::jrand::JRand;
use super::super::mob::Mob;
use super::{NodeEvaluator, Path, PathType};
use crate::server::Server;

impl NodeEvaluator<'_> {
    /// Type of a cell for a flyer.
    pub(super) fn fly_type(&mut self, x: i32, y: i32, z: i32) -> PathType {
        let mut t = self.type_from_state([x, y, z]);
        if t == PathType::Open && y > self.s.dim.height.min_y {
            let below = self.type_from_state([x, y - 1, z]);
            t = match below {
                PathType::Fire | PathType::Lava => PathType::Fire,
                PathType::Damaging => PathType::Damaging,
                PathType::Cocoa => PathType::Cocoa,
                PathType::Fence => {
                    if [x, y - 1, z] != self.m.block {
                        PathType::Fence
                    } else {
                        PathType::Open
                    }
                }
                PathType::Walkable | PathType::Open | PathType::Water => PathType::Open,
                _ => PathType::Walkable,
            };
        }
        // Same neighbour scan as the ground cells.
        if (t == PathType::Walkable || t == PathType::Open)
            && let Some(danger) = self.neighbour_danger(x, y, z)
        {
            return danger;
        }
        t
    }

    /// Water seen by the amphibious evaluator: border if a direct neighbour is blocking.
    pub(super) fn amphibious_type(&mut self, x: i32, y: i32, z: i32) -> Option<PathType> {
        if self.type_from_state([x, y, z]) != PathType::Water {
            return None;
        }
        let dirs = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
        for (dx, dy, dz) in dirs {
            if self.type_from_state([x + dx, y + dy, z + dz]) == PathType::Blocked {
                return Some(PathType::WaterBorder);
            }
        }
        Some(PathType::Water)
    }

    fn can_start_fly(&mut self, x: i32, y: i32, z: i32) -> bool {
        let t = self.path_type_for_mob(x, y, z);
        self.malus(t) >= 0.0
    }

    /// Start of a flying path.
    pub(super) fn fly_start(&mut self) -> usize {
        let m = self.m;
        let s = self.s;
        let (bx, bz) = (m.pos[0].floor() as i32, m.pos[2].floor() as i32);
        let start_y = if m.can_float && m.in_water {
            let mut y = m.block[1];
            while s.mob_fluid([bx, y, bz]) == Fluid::Water && s.is_water_block([bx, y, bz]) {
                y += 1;
            }
            y
        } else {
            (m.pos[1] + 0.5).floor() as i32
        };
        if !self.can_start_fly(bx, start_y, bz) {
            let b = m.bbox;
            let size = ((b.max[0] - b.min[0]) + (b.max[1] - b.min[1]) + (b.max[2] - b.min[2])) / 3.0;
            // Tried in turn: the corners of a large body, ten draws around a small one.
            let mut cands = [[0; 3]; 10];
            let cands = if size >= 1.0 {
                let corners = [(b.min[0], b.min[2]), (b.min[0], b.max[2]), (b.max[0], b.min[2]), (b.max[0], b.max[2])];
                for (c, (x, z)) in cands.iter_mut().zip(corners) {
                    *c = [x.floor() as i32, m.block[1], z.floor() as i32];
                }
                &cands[..corners.len()]
            } else {
                // Draws on the mob's random in the game; here an own sequence (difference noted).
                let pad = |len: f64| (f64::from(1.1f32) - len).max(0.0);
                let (px, py, pz) = (pad(b.max[0] - b.min[0]), pad(b.max[1] - b.min[1]), pad(b.max[2] - b.min[2]));
                let lo =
                    [(b.min[0] - px).floor() as i32, (b.min[1] - py).floor() as i32, (b.min[2] - pz).floor() as i32];
                let hi =
                    [(b.max[0] + px).floor() as i32, (b.max[1] + py).floor() as i32, (b.max[2] + pz).floor() as i32];
                let mut r = JRand::new(m.rng_seed);
                for c in &mut cands {
                    *c = [
                        lo[0] + r.next_int_bound(hi[0] - lo[0] + 1),
                        lo[1] + r.next_int_bound(hi[1] - lo[1] + 1),
                        lo[2] + r.next_int_bound(hi[2] - lo[2] + 1),
                    ];
                }
                &cands[..]
            };
            for &[x, y, z] in cands {
                if self.can_start_fly(x, y, z) {
                    return self.start_node(x, y, z);
                }
            }
        }
        self.start_node(bx, start_y, bz)
    }

    /// The penalty of a walkable cell climbs by 1 at each
    /// examination (node cached), as in the game.
    fn fly_accepted(&mut self, x: i32, y: i32, z: i32) -> Option<usize> {
        let t = self.path_type_for_mob(x, y, z);
        let cost = self.malus(t);
        if cost < 0.0 {
            return None;
        }
        let i = self.node(x, y, z);
        self.buffers.nodes[i].ty = t;
        self.buffers.nodes[i].malus = self.buffers.nodes[i].malus.max(cost);
        if t == PathType::Walkable {
            self.buffers.nodes[i].malus += 1.0;
        }
        Some(i)
    }

    fn open(&self, n: Option<usize>) -> bool {
        n.is_some_and(|i| !self.buffers.nodes[i].closed)
    }

    fn has_m(&self, n: Option<usize>) -> bool {
        n.is_some_and(|i| self.buffers.nodes[i].malus >= 0.0)
    }

    /// Neighbours of a flyer: 6 faces, 12 edges, 8 corners (the game's order).
    pub(super) fn fly_neighbors(&mut self, cur: usize, out: &mut Vec<usize>) {
        let c = self.buffers.nodes[cur];
        let (x, y, z) = (c.x, c.y, c.z);
        let f = |e: &mut Self, dx: i32, dy: i32, dz: i32| e.fly_accepted(x + dx, y + dy, z + dz);
        let south = f(self, 0, 0, 1);
        let west = f(self, -1, 0, 0);
        let east = f(self, 1, 0, 0);
        let north = f(self, 0, 0, -1);
        let up = f(self, 0, 1, 0);
        let down = f(self, 0, -1, 0);
        for n in [south, west, east, north, up, down] {
            if self.open(n) {
                out.push(n.unwrap_or_default());
            }
        }
        let mut edge = |e: &mut Self, dx: i32, dy: i32, dz: i32, a: Option<usize>, b: Option<usize>| {
            let n = f(e, dx, dy, dz);
            if e.open(n) && e.has_m(a) && e.has_m(b) {
                out.push(n.unwrap_or_default());
            }
            n
        };
        let south_up = edge(self, 0, 1, 1, south, up);
        let west_up = edge(self, -1, 1, 0, west, up);
        let east_up = edge(self, 1, 1, 0, east, up);
        let north_up = edge(self, 0, 1, -1, north, up);
        let south_down = edge(self, 0, -1, 1, south, down);
        let west_down = edge(self, -1, -1, 0, west, down);
        let east_down = edge(self, 1, -1, 0, east, down);
        let north_down = edge(self, 0, -1, -1, north, down);
        let north_east = edge(self, 1, 0, -1, north, east);
        let south_east = edge(self, 1, 0, 1, south, east);
        let north_west = edge(self, -1, 0, -1, north, west);
        let south_west = edge(self, -1, 0, 1, south, west);
        let corners = [
            ((1, 1, -1), [north_east, north, east, up, north_up, east_up]),
            ((1, 1, 1), [south_east, south, east, up, south_up, east_up]),
            ((-1, 1, -1), [north_west, north, west, up, north_up, west_up]),
            ((-1, 1, 1), [south_west, south, west, up, south_up, west_up]),
            ((1, -1, -1), [north_east, north, east, down, north_down, east_down]),
            ((1, -1, 1), [south_east, south, east, down, south_down, east_down]),
            ((-1, -1, -1), [north_west, north, west, down, north_down, west_down]),
            ((-1, -1, 1), [south_west, south, west, down, south_down, west_down]),
        ];
        for ((dx, dy, dz), need) in corners {
            let n = f(self, dx, dy, dz);
            if self.open(n) && need.iter().all(|&k| self.has_m(k)) {
                out.push(n.unwrap_or_default());
            }
        }
    }

    /// Vertical neighbours in the water of the amphibious evaluator.
    pub(super) fn amphibious_neighbors(&mut self, cur: usize, out: &mut Vec<usize>) {
        let c = self.buffers.nodes[cur];
        let above = self.path_type_for_mob(c.x, c.y + 1, c.z);
        let here = self.path_type_for_mob(c.x, c.y, c.z);
        let jump = if self.malus(above) >= 0.0 && here != PathType::StickyHoney {
            self.m.step.max(1.0).floor() as i32
        } else {
            0
        };
        let h = self.floor_level([c.x, c.y, c.z]);
        let up = self.find_accepted(c.x, c.y + 1, c.z, (jump - 1).max(0), h, (0, 0), here);
        let down = self.find_accepted(c.x, c.y - 1, c.z, jump, h, (0, 0), here);
        let valid = |e: &Self, n: Option<usize>| {
            n.is_some_and(|i| {
                let nn = e.buffers.nodes[i];
                !nn.closed && (nn.malus >= 0.0 || c.malus < 0.0) && nn.ty == PathType::Water
            })
        };
        if valid(self, up) {
            out.push(up.unwrap_or_default());
        }
        if valid(self, down) && here != PathType::Trapdoor {
            out.push(down.unwrap_or_default());
        }
    }
}

impl Server {
    /// Cuts to the next node in a free straight line: flyers, and
    /// amphibians in a liquid.
    pub(super) fn next_in_direction_direct(&self, m: &Mob, p: &Path, mp: [f64; 3]) -> bool {
        let fluids = if m.nav.fly {
            true
        } else if m.nav.swim || (m.nav.amphibious && (m.in_water || m.lava_height > 0.0)) {
            false
        } else {
            return false;
        };
        if p.next + 1 >= p.nodes.len() {
            return false;
        }
        let c = p.nodes[p.next].0;
        let cur = [f64::from(c[0]) + 0.5, f64::from(c[1]), f64::from(c[2]) + 0.5];
        if super::super::mth::dist2(mp, cur) >= 4.0 {
            return false;
        }
        let t = p.entity_pos_at(m.width(), p.next);
        let to = [t[0], t[1] + f64::from(m.height()) * 0.5, t[2]];
        self.clear_between(mp, to, fluids)
    }

    /// No block (and, if needed, no fluid) on the segment.
    pub(crate) fn clear_between(&self, from: [f64; 3], to: [f64; 3], fluids: bool) -> bool {
        !self.clip_blocks(from, to) && !(fluids && self.clip_fluids(from, to))
    }

    /// Does the segment touch the fluid of a cell it crosses? Like the shape of a block, that of
    /// a fluid is a box: its cell up to the surface, the whole cell under the same fluid.
    fn clip_fluids(&self, from: [f64; 3], to: [f64; 3]) -> bool {
        if from == to {
            return false;
        }
        let mut walk = CellWalk::new(from, to);
        loop {
            let cell = walk.cell();
            let height = self.fluid_height_at(cell);
            if height > 0.0 {
                let fluid = rc_physics::Aabb { min: [0.0; 3], max: [1.0, height, 1.0] };
                if clip_boxes(&[fluid], cell, from, to).is_some() {
                    return true;
                }
            }
            if !walk.advance() {
                return false;
            }
        }
    }

    /// The stable destination test according to the mob's navigation.
    pub(crate) fn nav_stable(&self, m: &Mob, p: [i32; 3]) -> bool {
        // F11: bee, block below not empty.
        if let Some(v) = super::super::wild::nav_stable(self, m, p) {
            return v;
        }
        // F12: lava is a stable destination for the strider.
        if super::super::nether::stable_destination(self, m, p) {
            return true;
        }
        // F08/F09: swimmer: everything that is not full when rendered.
        if m.nav.swim {
            return !self.solid_render(p);
        }
        if m.nav.fly {
            return self.data.state(self.st(p)).is_some_and(|i| i.sturdy & 2 != 0);
        }
        if m.nav.amphibious {
            if m.surf.travel.is_some() {
                return self.is_water_block(p);
            }
            return !self.is_air([p[0], p[1] - 1, p[2]]);
        }
        self.stable_destination(p)
    }
}

/// Scenes built by hand in a fresh flat world (first air layer at y = -60, no tick played).
#[cfg(test)]
mod tests {
    use super::super::search_buffers::{keep, take_kept};
    use super::super::{MobView, SearchOptions};
    use super::*;
    use crate::bench_kit::cmd;
    use crate::mobs::species::Kind;

    /// The shortcut of a flyer is refused when its segment touches the fluid of any cell it
    /// crosses, however short the crossing, and only the fluid: over the surface it is free.
    #[test]
    fn flyer_shortcut_meets_the_fluid_of_every_crossed_cell() {
        let (mut p, _world_folder) = crate::tests_g3f13::open("flyer-shortcut-fluid");
        cmd(&mut p, "setblock 8 -50 8 minecraft:water");
        let segment = |y: f64| ([8.55, y, 9.4], [9.5, y, 8.5]);
        // The segment cuts the corner of the water cell over 3 % of its length.
        let (from, to) = segment(-49.7);
        assert!(!p.s.clear_between(from, to, true), "the corner of the water cell is crossed");
        assert!(p.s.clear_between(from, to, false), "a swimmer ignores the fluids");
        // A source fills 8/9 of its cell.
        let (from, to) = ([8.1, -49.05, 8.5], [8.9, -49.05, 8.5]);
        assert!(p.s.clear_between(from, to, true), "over the surface, inside the cell of the water");
        let (from, to) = ([8.1, -49.15, 8.5], [8.9, -49.15, 8.5]);
        assert!(!p.s.clear_between(from, to, true), "under the surface");
        // Under more water it fills its whole cell.
        cmd(&mut p, "setblock 8 -49 8 minecraft:water");
        let (from, to) = ([8.1, -49.05, 8.5], [8.9, -49.05, 8.5]);
        assert!(!p.s.clear_between(from, to, true), "water under water has no surface");
        let (from, to) = segment(-52.5);
        assert!(p.s.clear_between(from, to, true), "a dry segment");
    }

    /// Start cell of a flyer's path and allocations of the choice, in the buffers of this thread.
    fn start_cell(s: &Server, view: &MobView) -> ([i32; 3], u64) {
        let mut e = NodeEvaluator::new(s, view, SearchOptions::ALL_NEW, take_kept());
        let before = crate::test_alloc::allocations();
        let start = e.fly_start();
        let allocations = crate::test_alloc::allocations() - before;
        let n = e.buffers.nodes[start];
        keep(std::mem::take(&mut e.buffers));
        ([n.x, n.y, n.z], allocations)
    }

    /// Beside a fire, a flyer starts from the first cell it accepts among its ten draws (small
    /// body) or the corners of its box (large one), without allocating once the buffers are warm.
    #[test]
    fn flyer_beside_a_fire_picks_its_start_without_allocating() {
        const SEED: i64 = 11;
        let (mut p, _world_folder) = crate::tests_g3f13::open("flyer-start-fire");
        cmd(&mut p, "setblock 10 -60 0 minecraft:fire");
        let parrot = p.s.new_mob(Kind::Parrot, [9.5, -60.0, 0.5], 0.0);
        let mut view = p.s.mob_view(&parrot);
        view.rng_seed = SEED;
        // The box widened to 1.1 covers x 8..=10, y -61..=-59, z -1..=1; the fire forbids x 9..=11.
        let mut r = JRand::new(SEED);
        let drawn: Vec<[i32; 3]> =
            (0..10).map(|_| [8 + r.next_int_bound(3), -61 + r.next_int_bound(3), -1 + r.next_int_bound(3)]).collect();
        let accepted = drawn.iter().find(|c| c[0] == 8 && c[1] >= -60).copied().expect("a free draw");
        let _ = start_cell(&p.s, &view);
        assert_eq!(start_cell(&p.s, &view), (accepted, 0), "draws {drawn:?}");
        view.bbox = rc_physics::Aabb { min: [8.4, -60.0, -0.6], max: [10.6, -58.0, 1.6] };
        let _ = start_cell(&p.s, &view);
        assert_eq!(start_cell(&p.s, &view), ([8, -60, -1], 0), "first corner");
    }
}
