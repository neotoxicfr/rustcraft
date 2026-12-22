//! Visible part of a box from an explosion's centre (`seen_percent`), shared by every pass that
//! weighs an explosion or a burst on its targets (mobs, players, objects, decorations, minecarts,
//! crystals, projectiles): a grid of sample points over the box, each joined to the centre by a
//! sightline the blocks' collision shapes may block; the part is the share of clear sightlines.
//!
//! The blocks do not change while one explosion weighs its objects, so the faster paths read the
//! cells the sightlines can cross once, into a cube (`SightCube`), with a running count of the
//! cells that have a collision shape: a layer of sample points, or a sightline, whose cells hold
//! none is clear without its walk (nine sightlines in ten in a TNT heap). An explosion's objects
//! (primed TNT, falling blocks, items, orbs) are weighed together on one cube, two equal boxes
//! once, and on several threads when there are many. Every path gives the same parts to the bit:
//! same sample points, same walk, same box test.

use std::sync::OnceLock;

use hashbrown::HashMap;
use rc_physics::Aabb;

use super::arrows::{CellWalk, clip_boxes};
use crate::chunk::Chunk;
use crate::server::Server;

/// Paths of the visible part, one switch each (`=0`: the former path), read once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VisiblePartPaths {
    /// `RUSTCRAFT_OPT_VISIBLE_PART_CELL_CUBE`: the sightlines of targets weighed together read
    /// each cell from one cube filled once, formerly a chunk lookup per cell crossed.
    pub cell_cube: bool,
    /// `RUSTCRAFT_OPT_VISIBLE_PART_AIR_SHORTCUT`: on a cube, a layer of sample points, or a
    /// sightline, whose cells hold no collision shape is clear without a walk.
    pub air_shortcut: bool,
    /// `RUSTCRAFT_OPT_VISIBLE_PART_CUBE_PER_CALL`: a box weighed alone (mobs, players,
    /// decorations, minecarts…) gets a cube of its own when `lone_box_cube_cost_limit` allows,
    /// with the cell cube and air shortcut switches; off, it takes the former path.
    pub cube_per_call: bool,
    /// `RUSTCRAFT_OPT_VISIBLE_PART_SAME_BOX_ONCE`: among an explosion's objects, a box equal to
    /// the bit to an earlier one takes its part (stacked TNT).
    pub same_box_once: bool,
    /// `RUSTCRAFT_OPT_VISIBLE_PART_THREADS`: an explosion's objects weighed on the helper
    /// threads, the calling thread taking shares too, one task per `walked_cells_per_task`
    /// cells their distinct boxes' walks would still cross once the air shortcut has settled
    /// whole layers (counting those walks woke threads for nothing in the TNT heap).
    pub parallel: bool,
    /// `RUSTCRAFT_OPT_BLAST_OBJECTS_ONE_PASS`: an explosion's objects gathered once, in reach and
    /// with their slot, and weighed together (formerly every item and orb gathered, then each
    /// one weighed alone and searched for by identifier, twice for an item).
    pub objects_one_pass: bool,
    /// A cube is filled only when its cost is at most this many times the cells the sightlines
    /// would cross walked through the world (`worthwhile_cube`; loaded machine: the cube gains up
    /// to a ratio of 2.2, loses from 3.5).
    pub cube_cost_limit: usize,
    /// The same limit for a box weighed alone, lower: its cube serves one box, so the fixed cost
    /// of a fill (the scratch cube set up, the three passes of the count) is not shared (loaded
    /// machine: a TNT on the ground 6 blocks away, ratio 2.5, lost 2× at the limit of 3; at 2 no
    /// case of the bench is slower than the former path).
    pub lone_box_cube_cost_limit: usize,
    /// Fewest cells the walks of a task of the parallel path would cross: the number of tasks,
    /// so of threads at work, follows the work (waking every core for a few hundred short
    /// sightlines costs more than it spares).
    pub walked_cells_per_task: usize,
    /// Threads of the parallel path (0: `RUSTCRAFT_THREADS`, otherwise every logical core).
    pub threads: usize,
}

#[cfg(test)]
thread_local! {
    /// Tests: paths of the visible parts of this thread (`None`: the switches).
    pub(crate) static FORCED_VISIBLE_PART_PATHS: std::cell::Cell<Option<VisiblePartPaths>> =
        const { std::cell::Cell::new(None) };
}

impl VisiblePartPaths {
    /// The defaults: every new path.
    pub(crate) const NEW: VisiblePartPaths = VisiblePartPaths {
        cell_cube: true,
        air_shortcut: true,
        cube_per_call: true,
        same_box_once: true,
        parallel: true,
        objects_one_pass: true,
        cube_cost_limit: 3,
        lone_box_cube_cost_limit: 2,
        walked_cells_per_task: 4096,
        threads: 0,
    };
    #[cfg(test)]
    pub(crate) const OLD: VisiblePartPaths = VisiblePartPaths {
        cell_cube: false,
        air_shortcut: false,
        cube_per_call: false,
        same_box_once: false,
        parallel: false,
        objects_one_pass: false,
        ..VisiblePartPaths::NEW
    };

    pub(crate) fn current() -> VisiblePartPaths {
        #[cfg(test)]
        if let Some(forced) = FORCED_VISIBLE_PART_PATHS.get() {
            return forced;
        }
        static PATHS: OnceLock<VisiblePartPaths> = OnceLock::new();
        *PATHS.get_or_init(|| VisiblePartPaths {
            cell_cube: rc_data::opt_switch!("RUSTCRAFT_OPT_VISIBLE_PART_CELL_CUBE"),
            air_shortcut: rc_data::opt_switch!("RUSTCRAFT_OPT_VISIBLE_PART_AIR_SHORTCUT"),
            cube_per_call: rc_data::opt_switch!("RUSTCRAFT_OPT_VISIBLE_PART_CUBE_PER_CALL"),
            same_box_once: rc_data::opt_switch!("RUSTCRAFT_OPT_VISIBLE_PART_SAME_BOX_ONCE"),
            parallel: rc_data::opt_switch!("RUSTCRAFT_OPT_VISIBLE_PART_THREADS"),
            objects_one_pass: rc_data::opt_switch!("RUSTCRAFT_OPT_BLAST_OBJECTS_ONE_PASS"),
            ..VisiblePartPaths::NEW
        })
    }

    /// The sightlines need a cube (its cells, or its count of shaped cells).
    fn reads_cube(&self) -> bool {
        self.cell_cube || self.air_shortcut
    }

    /// Targets weighed together take another path than one former call each.
    fn weighs_together(&self) -> bool {
        self.reads_cube() || self.same_box_once || self.parallel
    }

    /// Threads of the helper pool and number of tasks to weigh `boxes` distinct boxes on, whose
    /// walks would cross `walked` cells (`walks_left`), `None` for the calling thread alone.
    fn parallel_split(&self, boxes: usize, walked: usize) -> Option<(usize, usize)> {
        let work_tasks = boxes.min(walked / self.walked_cells_per_task.max(1));
        if !self.parallel || work_tasks < 2 {
            return None;
        }
        let threads = match self.threads {
            0 => crate::helper_pool::logical_cores(),
            n => n,
        };
        let tasks = threads.min(work_tasks);
        (tasks > 1).then_some((threads, tasks))
    }
}

/// Steps, as fractions of the box, between the sample points of box `b` on each axis.
fn sample_steps(b: &Aabb) -> [f64; 3] {
    std::array::from_fn(|a| 1.0 / ((b.max[a] - b.min[a]) * 2.0 + 1.0))
}

/// Sample points of box `b` along each axis, counted by the same loops that place them.
fn samples_along_axes(b: &Aabb) -> [usize; 3] {
    sample_steps(b).map(|step| {
        let (mut t, mut n) = (0.0, 0usize);
        while t <= 1.0 {
            n += 1;
            t += step;
        }
        n
    })
}

/// Number of sightlines of box `b`: its sample points.
fn sightline_count(b: &Aabb) -> usize {
    samples_along_axes(b).into_iter().fold(1, usize::saturating_mul)
}

/// Height of each layer of box `b`'s sample points, by the arithmetic of `for_each_sample`
/// (the same bits).
fn for_each_layer_height(b: &Aabb, mut layer_at: impl FnMut(usize, f64)) {
    let step_y = sample_steps(b)[1];
    let (mut yy, mut layer) = (0.0, 0);
    while yy <= 1.0 {
        layer_at(layer, b.min[1] + yy * (b.max[1] - b.min[1]));
        yy += step_y;
        layer += 1;
    }
}

/// The game's sample points of box `b`, each with its layer (the rank of its height): a grid of
/// about two points per block on each axis, the x and z rows shifted by half the room the grid
/// leaves (which can put a point up to half a step past the box). Every point of a layer has the
/// same height.
pub(crate) fn for_each_sample(b: &Aabb, mut sample: impl FnMut([f64; 3], usize)) {
    let [step_x, step_y, step_z] = sample_steps(b);
    let offset_x = (1.0 - (1.0 / step_x).floor() * step_x) / 2.0;
    let offset_z = (1.0 - (1.0 / step_z).floor() * step_z) / 2.0;
    let mut xx = 0.0;
    while xx <= 1.0 {
        let mut yy = 0.0;
        let mut layer = 0;
        while yy <= 1.0 {
            let mut zz = 0.0;
            while zz <= 1.0 {
                let x = b.min[0] + xx * (b.max[0] - b.min[0]);
                let y = b.min[1] + yy * (b.max[1] - b.min[1]);
                let z = b.min[2] + zz * (b.max[2] - b.min[2]);
                sample([x + offset_x, y, z + offset_z], layer);
                zz += step_z;
            }
            yy += step_y;
            layer += 1;
        }
        xx += step_x;
    }
}

/// Every cell a sightline to `center` from a sample point of `b`'s layer at height `y` can
/// visit: the box of the centre and the layer's points (which lie up to half a step past the box
/// in x and z), widened by what the walk adds (each end pushed out by 1e-7 of the segment's
/// length) and a margin for rounding; `None` when not finite.
fn layer_sightline_cells(center: [f64; 3], b: &Aabb, y: f64) -> Option<([i32; 3], [i32; 3])> {
    let lowest = [b.min[0].min(b.max[0]), y, b.min[2].min(b.max[2])];
    let highest = [b.min[0].max(b.max[0]) + 0.5, y, b.min[2].max(b.max[2]) + 0.5];
    let low: [f64; 3] = std::array::from_fn(|a| lowest[a].min(center[a]));
    let high: [f64; 3] = std::array::from_fn(|a| highest[a].max(center[a]));
    let extent = (0..3).map(|a| high[a] - low[a]).fold(0.0, f64::max);
    let margin = 1e-6 + 3e-7 * extent;
    let low = low.map(|v| (v - margin).floor());
    let high = high.map(|v| (v + margin).floor());
    let fits = |v: f64| v.is_finite() && v.abs() < f64::from(i32::MAX);
    (low.iter().chain(&high).all(|&v| fits(v))).then(|| (low.map(|v| v as i32), high.map(|v| v as i32)))
}

/// Which layers of a box's sample points have every sightline clear, worked out at the first
/// point of each layer; layers past the 64th are not tried.
#[derive(Clone, Copy, Default)]
struct ClearLayers {
    known: u64,
    clear: u64,
}

impl ClearLayers {
    fn is_clear(&mut self, layer: usize, work_out: impl FnOnce() -> bool) -> bool {
        let Some(bit) = u32::try_from(layer).ok().and_then(|shift| 1u64.checked_shl(shift)) else { return false };
        if self.known & bit == 0 {
            self.known |= bit;
            if work_out() {
                self.clear |= bit;
            }
        }
        self.clear & bit != 0
    }

    /// Every layer of box `b` worked out on `cube` up front, as `visible_part` would at the
    /// layer's first point: the work left for the walks is then known before choosing threads.
    fn worked_out(cube: &SightCube, center: [f64; 3], b: &Aabb) -> ClearLayers {
        let mut layers = ClearLayers::default();
        for_each_layer_height(b, |layer, y| {
            layers.is_clear(layer, || {
                layer_sightline_cells(center, b, y).is_some_and(|(low, high)| cube.holds_no_shape(low, high))
            });
        });
        layers
    }

    fn clear_count(&self) -> usize {
        self.clear.count_ones() as usize
    }
}

/// Share of `clear` among `count` sightlines, as the game divides it.
fn part(clear: i32, count: i32) -> f32 {
    if count == 0 { 0.0 } else { clear as f32 / count as f32 }
}

/// What the sightlines read, shareable between threads: the chunks and the collision shapes.
pub(crate) struct SightWorld<'a> {
    chunks: &'a HashMap<(i32, i32), Option<Box<Chunk>>>,
    min_y: i32,
    phys: &'a rc_physics::Tables,
}

impl SightWorld<'_> {
    /// State of cell `p`, as the server reads it (air outside the loaded chunks and the height).
    fn state(&self, p: [i32; 3]) -> u32 {
        crate::play::block_at(self.chunks, self.min_y, p).unwrap_or(0)
    }

    /// Does a collision shape block the segment from `from` to `to`? The walk and the box test of
    /// the mobs' block clip (`clip_blocks`), the cells read from `cube` when it holds them.
    fn blocked(&self, cube: Option<&SightCube>, paths: VisiblePartPaths, from: [f64; 3], to: [f64; 3]) -> bool {
        if from == to {
            return false;
        }
        let mut walk = CellWalk::new(from, to);
        if paths.air_shortcut
            && let Some(cube) = cube
            && walk.cell_range().is_some_and(|(low, high)| cube.holds_no_shape(low, high))
        {
            return false;
        }
        let cells = if paths.cell_cube { cube } else { None };
        loop {
            let cell = walk.cell();
            let state = cells.and_then(|c| c.state(cell)).unwrap_or_else(|| self.state(cell));
            if clip_boxes(self.phys.shape(state), cell, from, to).is_some() {
                return true;
            }
            if !walk.advance() {
                return false;
            }
        }
    }

    /// Visible part of `b` from `center`. With the air shortcut, a layer of sample points whose
    /// sightlines can only visit cells without a shape counts as clear without a walk (a box on
    /// the ground: every layer but the lowest, whose sightlines start in the ground's cell);
    /// `layers` holds the layers already worked out (none: each at its first point).
    fn visible_part(
        &self,
        cube: Option<&SightCube>,
        paths: VisiblePartPaths,
        center: [f64; 3],
        b: &Aabb,
        mut layers: ClearLayers,
    ) -> f32 {
        let shortcut = if paths.air_shortcut { cube } else { None };
        let (mut clear, mut count) = (0, 0);
        for_each_sample(b, |sample, layer| {
            let layer_clear = shortcut.is_some_and(|cube| {
                layers.is_clear(layer, || {
                    layer_sightline_cells(center, b, sample[1]).is_some_and(|(low, high)| cube.holds_no_shape(low, high))
                })
            });
            if layer_clear || !self.blocked(cube, paths, sample, center) {
                clear += 1;
            }
            count += 1;
        });
        part(clear, count)
    }
}

/// Most cells a cube holds (4 bytes of state and 4 of count each: 2 MB); targets spread wider
/// are weighed one by one.
const MAX_CUBE_CELLS: usize = 1 << 18;

/// First cell and size of a cube.
#[derive(Clone, Copy)]
struct CubeBounds {
    origin: [i32; 3],
    size: [usize; 3],
}

/// Every cell the sightlines from the sample points of `boxes` to `center` can cross: their box
/// widened by one block, which holds the half step a sample point can lie past its box and the
/// segment's ends pushed 1e-7 out. `None` when that box is not finite or holds more than
/// `MAX_CUBE_CELLS`. (A cell outside is still read right, from the world: the bounds only
/// decide what is read up front.)
fn cube_bounds(center: [f64; 3], boxes: &[Aabb]) -> Option<CubeBounds> {
    let (mut low, mut high) = (center, center);
    for b in boxes {
        for axis in 0..3 {
            low[axis] = low[axis].min(b.min[axis]);
            high[axis] = high[axis].max(b.max[axis]);
        }
    }
    let low = low.map(|v| (v - 1.0).floor());
    let high = high.map(|v| (v + 1.0).floor());
    if !(0..3).all(|a| low[a].is_finite() && high[a].is_finite() && high[a] - low[a] < 4096.0) {
        return None;
    }
    let size: [usize; 3] = std::array::from_fn(|a| (high[a] - low[a] + 1.0) as usize);
    (size.iter().product::<usize>() <= MAX_CUBE_CELLS).then(|| CubeBounds { origin: low.map(|v| v as i32), size })
}

/// Cost of filling a cube, in cell reads: each column of the cube also pays a chunk lookup and
/// the setup of its section reads, about this many cells' worth (the flat cube of objects on the
/// ground is mostly columns).
const CUBE_COST_PER_COLUMN: usize = 8;

fn cube_fill_cost(bounds: CubeBounds) -> usize {
    let [sx, sy, sz] = bounds.size;
    sx * sz * (sy + CUBE_COST_PER_COLUMN)
}

/// Cells one sightline of `b` crosses on its way to `center`: the distance from the box's middle
/// to the centre along the three axes, plus its first cell.
fn walk_length(center: [f64; 3], b: &Aabb) -> usize {
    let distance: f64 = (0..3).map(|a| ((b.min[a] + b.max[a]) / 2.0 - center[a]).abs()).sum();
    // A distance that is not finite becomes 0 or saturates: the cube bounds refuse those.
    (distance as usize).saturating_add(1)
}

/// Cells the sightlines of `boxes` to `center` would cross walked through the world: for each
/// box, its sightlines times their length.
fn walked_cells(center: [f64; 3], boxes: &[Aabb]) -> usize {
    boxes.iter().map(|b| sightline_count(b).saturating_mul(walk_length(center, b))).fold(0, usize::saturating_add)
}

/// Cells the sightlines of `b` outside its clear `layers` would still cross: the work left once
/// the air shortcut has settled whole layers.
fn walks_left(center: [f64; 3], b: &Aabb, layers: &ClearLayers) -> usize {
    let [along_x, along_y, along_z] = samples_along_axes(b);
    let open_layers = along_y.saturating_sub(layers.clear_count());
    along_x.saturating_mul(along_z).saturating_mul(open_layers).saturating_mul(walk_length(center, b))
}

/// The cube of `boxes`, whose walks would cross `walked` cells (`walked_cells`), when it is worth
/// filling: every cell is read and counted up front, while a sightline walked through the world
/// reads only the cells it crosses, so a cube much larger than the walks it serves (objects far
/// apart, on either side of the centre) costs more than it spares.
/// `cost_limit`: how many times the walked cells the fill may cost.
fn worthwhile_cube(center: [f64; 3], boxes: &[Aabb], walked: usize, cost_limit: usize) -> Option<CubeBounds> {
    let bounds = cube_bounds(center, boxes)?;
    let affordable = walked.saturating_mul(cost_limit);
    (cube_fill_cost(bounds) <= affordable).then_some(bounds)
}

/// Bench: cost of the cube of `boxes` over the cells their walks would cross.
#[cfg(test)]
pub(crate) fn cube_cost_ratio(center: [f64; 3], boxes: &[Aabb]) -> Option<f64> {
    cube_bounds(center, boxes).map(|bounds| cube_fill_cost(bounds) as f64 / walked_cells(center, boxes) as f64)
}

/// The states of the cells of a box of the world, read once, and the running count of the cells
/// with a collision shape, which tells in eight reads whether any box of cells holds one.
#[derive(Default)]
pub(crate) struct SightCube {
    origin: [i32; 3],
    size: [usize; 3],
    /// States, y fastest, then z, then x (the order a column of a chunk is read in).
    states: Vec<u32>,
    /// Over (size + 1)³ corners, the cells with a collision shape between the origin and the
    /// corner (excluded); empty when not counted.
    shaped_sums: Vec<u32>,
}

thread_local! {
    /// The cube of the visible parts weighed on this thread, its buffers kept from one
    /// explosion to the next.
    static SCRATCH_CUBE: std::cell::RefCell<SightCube> = std::cell::RefCell::new(SightCube::default());
}

#[cfg(test)]
thread_local! {
    /// Tests: cubes filled on this thread.
    static CUBE_FILLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl SightCube {
    /// Runs `f` with this thread's cube (a call nested in `f` gets a new one).
    fn with_scratch<T>(f: impl FnOnce(&mut SightCube) -> T) -> T {
        SCRATCH_CUBE.with(|cell| match cell.try_borrow_mut() {
            Ok(mut cube) => f(&mut cube),
            Err(_) => f(&mut SightCube::default()),
        })
    }

    /// Fills the cube with the cells of `bounds`, and counts their shapes if `count_shapes`.
    fn refill(&mut self, bounds: CubeBounds, world: &SightWorld, count_shapes: bool) {
        #[cfg(test)]
        CUBE_FILLS.set(CUBE_FILLS.get() + 1);
        self.origin = bounds.origin;
        self.size = bounds.size;
        self.states.clear();
        self.shaped_sums.clear();
        self.read_states(world);
        if count_shapes {
            self.count_shapes(world.phys);
        }
    }

    fn read_states(&mut self, world: &SightWorld) {
        let [sx, sy, sz] = self.size;
        let (bottom, top) = (self.origin[1], self.origin[1] + sy as i32);
        for x in 0..sx {
            for z in 0..sz {
                let (wx, wz) = (self.origin[0] + x as i32, self.origin[2] + z as i32);
                // One chunk lookup per column and one stack read per section, instead of a
                // lookup and a division per cell.
                let column = world.chunks.get(&(wx >> 4, wz >> 4)).and_then(Option::as_deref);
                let mut y = bottom;
                while y < top {
                    let height = y - world.min_y;
                    let from = height.rem_euclid(16) as usize;
                    let run = (16 - from).min((top - y) as usize);
                    let section = usize::try_from(height >> 4).ok().and_then(|s| column?.sections.get(s));
                    match section {
                        Some(s) => self.states.extend(s.blocks.column_iter((wx & 15) as usize, (wz & 15) as usize, from..from + run)),
                        // Below or above the sections, or no chunk: air, as the server reads it.
                        None => self.states.extend(std::iter::repeat_n(0, run)),
                    }
                    y += run as i32;
                }
            }
        }
    }

    /// Index of a corner of the running count.
    fn corner(&self, x: usize, z: usize, y: usize) -> usize {
        (x * (self.size[2] + 1) + z) * (self.size[1] + 1) + y
    }

    fn count_shapes(&mut self, phys: &rc_physics::Tables) {
        let [sx, sy, sz] = self.size;
        self.shaped_sums.resize((sx + 1) * (sz + 1) * (sy + 1), 0);
        let mut cell = 0;
        // The shape table is large and a column is mostly runs of one state (air, the ground):
        // the answer for the state before is kept.
        let mut last: Option<(u32, u32)> = None;
        for x in 0..sx {
            for z in 0..sz {
                let start = self.corner(x + 1, z + 1, 1);
                for y in 0..sy {
                    let state = self.states[cell];
                    let shaped = match last {
                        Some((known, shaped)) if known == state => shaped,
                        _ => u32::from(!phys.shape(state).is_empty()),
                    };
                    last = Some((state, shaped));
                    self.shaped_sums[start + y] = shaped;
                    cell += 1;
                }
            }
        }
        // Running sums along y, then z, then x (the corners of index 0 on an axis stay 0): each
        // corner then counts its whole box. Along z and x the runs are contiguous rows and
        // planes, added as whole slices.
        let row = sy + 1;
        let plane = (sz + 1) * row;
        for column in self.shaped_sums.chunks_mut(row) {
            for y in 1..row {
                column[y] += column[y - 1];
            }
        }
        for corners in self.shaped_sums.chunks_mut(plane) {
            for i in row..plane {
                corners[i] += corners[i - row];
            }
        }
        for i in plane..self.shaped_sums.len() {
            self.shaped_sums[i] += self.shaped_sums[i - plane];
        }
    }

    /// Offset of world cell `p` in the cube on each axis, `None` outside.
    fn local(&self, p: [i32; 3]) -> Option<[usize; 3]> {
        let mut out = [0; 3];
        for axis in 0..3 {
            let offset = usize::try_from(p[axis].checked_sub(self.origin[axis])?).ok()?;
            if offset >= self.size[axis] {
                return None;
            }
            out[axis] = offset;
        }
        Some(out)
    }

    fn state(&self, p: [i32; 3]) -> Option<u32> {
        let [x, y, z] = self.local(p)?;
        Some(self.states[(x * self.size[2] + z) * self.size[1] + y])
    }

    /// The cells from `low` to `high` (included) lie in the cube and none has a collision shape;
    /// false when the shapes were not counted.
    fn holds_no_shape(&self, low: [i32; 3], high: [i32; 3]) -> bool {
        if self.shaped_sums.is_empty() {
            return false;
        }
        let (Some([x0, y0, z0]), Some([x1, y1, z1])) = (self.local(low), self.local(high)) else { return false };
        let (x1, y1, z1) = (x1 + 1, y1 + 1, z1 + 1);
        let sum = |x, z, y| i64::from(self.shaped_sums[self.corner(x, z, y)]);
        let shaped = sum(x1, z1, y1) - sum(x0, z1, y1) - sum(x1, z0, y1) - sum(x1, z1, y0)
            + sum(x0, z0, y1)
            + sum(x0, z1, y0)
            + sum(x1, z0, y0)
            - sum(x0, z0, y0);
        shaped == 0
    }
}

/// Working lists of the boxes weighed together.
#[derive(Default)]
struct BoxLists {
    /// The boxes to weigh, by the bits of their bounds.
    first_of: HashMap<[u64; 6], usize>,
    distinct: Vec<Aabb>,
    /// For each box given, its index in `distinct`.
    slot_of: Vec<usize>,
    /// For each distinct box, the layers settled without a walk, then its part.
    layers: Vec<ClearLayers>,
    parts: Vec<f32>,
}

thread_local! {
    /// The lists of the boxes weighed on this thread, their room kept from one explosion to the
    /// next.
    static SCRATCH_LISTS: std::cell::RefCell<BoxLists> = std::cell::RefCell::new(BoxLists::default());
}

impl BoxLists {
    /// Keeps the boxes of `boxes` that differ (to the bit) from every earlier one, and for each
    /// box the index of its first equal among them. Equal bits go through the same arithmetic, so
    /// they get the same part. `same_box_once` off: every box is kept.
    fn keep_distinct(&mut self, boxes: &[Aabb], same_box_once: bool) {
        self.first_of.clear();
        self.distinct.clear();
        self.slot_of.clear();
        if !same_box_once {
            self.distinct.extend_from_slice(boxes);
            self.slot_of.extend(0..boxes.len());
            return;
        }
        for b in boxes {
            let key = [b.min[0], b.min[1], b.min[2], b.max[0], b.max[1], b.max[2]].map(f64::to_bits);
            let slot = *self.first_of.entry(key).or_insert_with(|| {
                self.distinct.push(*b);
                self.distinct.len() - 1
            });
            self.slot_of.push(slot);
        }
    }
}

impl Server {
    pub(crate) fn sight_world(&self) -> SightWorld<'_> {
        SightWorld { chunks: &self.chunks, min_y: self.dim.height.min_y, phys: &self.phys }
    }

    /// Visible part of a box from the centre.
    pub(crate) fn seen_percent(&self, center: [f64; 3], b: &Aabb) -> f32 {
        let paths = VisiblePartPaths::current();
        if !(paths.cube_per_call && paths.reads_cube()) {
            return self.seen_percent_by_world_reads(center, b);
        }
        let world = self.sight_world();
        let boxes = std::slice::from_ref(b);
        let walked = walked_cells(center, boxes);
        let Some(bounds) = worthwhile_cube(center, boxes, walked, paths.lone_box_cube_cost_limit) else {
            return world.visible_part(None, paths, center, b, ClearLayers::default());
        };
        SightCube::with_scratch(|cube| {
            cube.refill(bounds, &world, paths.air_shortcut);
            world.visible_part(Some(cube), paths, center, b, ClearLayers::default())
        })
    }

    /// The former path: every sightline through the mobs' block clip, a world read per cell.
    fn seen_percent_by_world_reads(&self, center: [f64; 3], b: &Aabb) -> f32 {
        let (mut clear, mut count) = (0, 0);
        for_each_sample(b, |sample, _| {
            if !self.clip_blocks(sample, center) {
                clear += 1;
            }
            count += 1;
        });
        part(clear, count)
    }

    /// Visible parts of `boxes` from `center`, in order, for targets weighed one after the other
    /// while the blocks do not change (an explosion's objects): one cube for all of them when it
    /// is worth filling (otherwise each sightline reads the world), two equal boxes weighed once,
    /// on several threads when there are many.
    pub(crate) fn seen_percents(&self, center: [f64; 3], boxes: &[Aabb]) -> Vec<f32> {
        let paths = VisiblePartPaths::current();
        // A lone box (one object in reach, or all of them on one spot) goes the per-call way: a
        // cube and its count serve too few sightlines to pay for themselves (1 box: 3.3 µs
        // together against 2.8 µs, 2 boxes: 2.4 against 3.1, loaded machine).
        if !paths.weighs_together() || boxes.len() < 2 {
            return boxes.iter().map(|b| self.seen_percent(center, b)).collect();
        }
        // Taken for the time of the weighing (a nested call would start from empty lists).
        let mut lists = SCRATCH_LISTS.take();
        lists.keep_distinct(boxes, paths.same_box_once);
        let parts = if let [lone] = lists.distinct.as_slice() {
            vec![self.seen_percent(center, lone); boxes.len()]
        } else {
            self.weigh_together(center, paths, &mut lists);
            lists.slot_of.iter().map(|&i| lists.parts[i]).collect()
        };
        SCRATCH_LISTS.set(lists);
        parts
    }

    /// Weighs the distinct boxes of `lists`, on one cube when it is worth filling.
    fn weigh_together(&self, center: [f64; 3], paths: VisiblePartPaths, lists: &mut BoxLists) {
        let distinct = lists.distinct.as_slice();
        let walked = walked_cells(center, distinct);
        let bounds =
            if paths.reads_cube() { worthwhile_cube(center, distinct, walked, paths.cube_cost_limit) } else { None };
        let world = self.sight_world();
        SightCube::with_scratch(|scratch| {
            let cube = bounds.map(|bounds| {
                scratch.refill(bounds, &world, paths.air_shortcut);
                &*scratch
            });
            weigh_boxes(&world, cube, paths, center, lists);
        });
    }
}

/// Visible parts of the distinct boxes of `lists`, in order, on the calling thread or shared with
/// the helper threads when the walks left are long enough. The layers the air shortcut settles are
/// worked out first (once, handed to the weighing): what is left to walk sets the task count.
fn weigh_boxes(
    world: &SightWorld,
    cube: Option<&SightCube>,
    paths: VisiblePartPaths,
    center: [f64; 3],
    lists: &mut BoxLists,
) {
    let BoxLists { distinct: boxes, layers, parts, .. } = lists;
    parts.clear();
    if !paths.parallel {
        // The former path, exactly: each layer worked out at its first point, while weighing.
        parts.extend(boxes.iter().map(|b| world.visible_part(cube, paths, center, b, ClearLayers::default())));
        return;
    }
    let shortcut = if paths.air_shortcut { cube } else { None };
    layers.clear();
    match shortcut {
        Some(cube) => layers.extend(boxes.iter().map(|b| ClearLayers::worked_out(cube, center, b))),
        None => layers.resize(boxes.len(), ClearLayers::default()),
    }
    let weigh = |(b, layers): (&Aabb, &ClearLayers)| world.visible_part(cube, paths, center, b, *layers);
    let walked = boxes.iter().zip(layers.iter()).map(|(b, l)| walks_left(center, b, l)).fold(0, usize::saturating_add);
    let Some((threads, tasks)) = paths.parallel_split(boxes.len(), walked) else {
        parts.extend(boxes.iter().zip(layers.iter()).map(weigh));
        return;
    };
    let per = boxes.len().div_ceil(tasks);
    let jobs: Vec<_> = boxes
        .chunks(per)
        .zip(layers.chunks(per))
        .map(|(boxes, layers)| move || boxes.iter().zip(layers).map(weigh).collect::<Vec<f32>>())
        .collect();
    parts.extend(crate::helper_pool::run_in_order(threads, jobs).into_iter().flatten());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Floats in [0, 1) of a small fixed generator.
    struct Draws(u64);

    impl Draws {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Segments of every kind: random, along one axis, along two, on whole and half coordinates,
    /// very short, and from a whole point.
    fn segments() -> Vec<([f64; 3], [f64; 3])> {
        let mut r = Draws(5);
        let mut out = Vec::new();
        for i in 0..4000 {
            let from: [f64; 3] = std::array::from_fn(|_| r.next() * 40.0 - 20.0);
            let mut to: [f64; 3] = std::array::from_fn(|_| r.next() * 40.0 - 20.0);
            match i % 8 {
                0 => to = [from[0], from[1], to[2]],
                1 => to = [to[0], from[1], from[2]],
                2 => to = [to[0], to[1], from[2]],
                3 => to = to.map(f64::round),
                4 => to = std::array::from_fn(|a| from[a] + (r.next() - 0.5) * 1e-6),
                5 => to = to.map(|v| (v * 2.0).round() / 2.0),
                _ => {}
            }
            let from = if i % 16 == 3 { from.map(f64::round) } else { from };
            out.push((from, to));
        }
        out.push(([0.5, -60.0, 0.5], [3.5, -59.938_75, 0.5]));
        out.push(([1.0, 2.0, 3.0], [1.0, 2.0, 7.0]));
        out
    }

    /// The range a walk announces is exactly the lowest and highest cell it visits on each axis.
    #[test]
    fn cell_range_is_the_walks_own_range() {
        let mut checked = 0;
        for (from, to) in segments() {
            if from == to {
                continue;
            }
            let mut walk = CellWalk::new(from, to);
            let announced = walk.cell_range().expect("finite segment");
            let (mut low, mut high) = (walk.cell(), walk.cell());
            while walk.advance() {
                for axis in 0..3 {
                    low[axis] = low[axis].min(walk.cell()[axis]);
                    high[axis] = high[axis].max(walk.cell()[axis]);
                }
            }
            assert_eq!(announced, (low, high), "segment {from:?} to {to:?}");
            checked += 1;
        }
        assert!(checked > 3900, "too few segments: {checked}");
    }

    /// A segment whose crossing fractions are not finite, or too long, announces no range (the
    /// walk then runs).
    #[test]
    fn cell_range_refuses_what_it_cannot_count() {
        assert_eq!(CellWalk::new([0.5, 0.5, 0.5], [f64::NAN, 0.5, 0.5]).cell_range(), None);
        assert_eq!(CellWalk::new([f64::NAN, 0.5, 0.5], [3.5, 1.5, 0.5]).cell_range(), None);
        assert_eq!(CellWalk::new([0.5, 0.5, 0.5], [f64::INFINITY, 0.5, 0.5]).cell_range(), None);
        assert_eq!(CellWalk::new([0.5, 0.5, 0.5], [5000.5, 0.5, 0.5]).cell_range(), None);
        assert!(CellWalk::new([0.5, 0.5, 0.5], [900.5, 0.5, 0.5]).cell_range().is_some());
    }

    /// The running count of shaped cells answers like a cell by cell count, for boxes inside the
    /// cube, and no for a box that leaves it; the cube holds the world's states.
    #[test]
    fn shape_count_matches_a_cell_by_cell_count() {
        let (mut p, _dir) = crate::tests_g3f13::open("visible-part-count");
        let blocks =
            ["oak_fence", "glass_pane", "stone_slab", "white_carpet", "torch", "stone", "air", "water", "iron_chain"];
        let mut placed = [0; 9];
        let mut r = Draws(9);
        for _ in 0..300 {
            let (x, y, z) = ((r.next() * 20.0) as i32 + 30, (r.next() * 10.0) as i32 - 61, (r.next() * 20.0) as i32 + 5);
            let kind = (r.next() * blocks.len() as f64) as usize;
            let src = p.s.server_source();
            // Refused only when the cell already holds that very state.
            placed[kind] += i32::from(p.s.perform(src, &format!("setblock {x} {y} {z} minecraft:{}", blocks[kind])).0);
        }
        assert!(placed.iter().all(|&n| n > 0), "every block must be placed: {placed:?} of {blocks:?}");
        let world = p.s.sight_world();
        let area = Aabb { min: [31.2, -60.0, 6.3], max: [49.0, -52.5, 24.1] };
        let bounds = cube_bounds([40.5, -56.0, 15.5], &[area]).expect("cube bounds");
        let mut cube = SightCube::default();
        cube.refill(bounds, &world, true);
        let shaped = |p: [i32; 3]| !world.phys.shape(world.state(p)).is_empty();
        let mut answers = [0; 2];
        for _ in 0..3000 {
            let low: [i32; 3] =
                std::array::from_fn(|a| bounds.origin[a] + (r.next() * (bounds.size[a] as f64 + 2.0)) as i32 - 1);
            let high: [i32; 3] = std::array::from_fn(|a| low[a] + (r.next() * 4.0) as i32);
            let inside =
                (0..3).all(|a| low[a] >= bounds.origin[a] && high[a] < bounds.origin[a] + bounds.size[a] as i32);
            let none = (low[0]..=high[0])
                .all(|x| (low[1]..=high[1]).all(|y| (low[2]..=high[2]).all(|z| !shaped([x, y, z]))));
            let expected = inside && none;
            assert_eq!(cube.holds_no_shape(low, high), expected, "cells {low:?} to {high:?}");
            answers[usize::from(expected)] += 1;
        }
        assert!(answers.iter().all(|&n| n > 300), "both answers must be tested: {answers:?}");
        // The states, here and across sections, below the world, at its top, past the loaded
        // chunks.
        let areas = [
            area,
            Aabb { min: [28.0, -75.0, 3.0], max: [37.0, -40.0, 9.0] },
            Aabb { min: [28.0, 300.0, 3.0], max: [33.0, 330.0, 7.0] },
            Aabb { min: [150.0, -62.0, 40.0], max: [170.0, -58.0, 52.0] },
        ];
        for area in areas {
            let bounds = cube_bounds(area.min, &[area]).expect("cube bounds");
            cube.refill(bounds, &world, false);
            for x in 0..bounds.size[0] as i32 {
                for z in 0..bounds.size[2] as i32 {
                    for y in 0..bounds.size[1] as i32 {
                        let at = [bounds.origin[0] + x, bounds.origin[1] + y, bounds.origin[2] + z];
                        assert_eq!(cube.state(at), Some(world.state(at)), "state at {at:?}");
                    }
                }
            }
        }
    }

    /// The cells announced for a layer's sightlines hold every cell their walks visit, and all
    /// the points of a layer have its height.
    #[test]
    fn layer_sightline_cells_hold_every_walk_of_the_layer() {
        let mut r = Draws(13);
        let mut walks = 0;
        for i in 0..3000 {
            let center: [f64; 3] = std::array::from_fn(|_| r.next() * 20.0 - 10.0);
            let size = [r.next() * 2.0, r.next() * 3.0, r.next() * 2.0].map(|v| if i % 7 == 0 { v * 0.2 - 0.1 } else { v });
            let corner: [f64; 3] = std::array::from_fn(|a| center[a] + r.next() * 16.0 - 8.0);
            let corner = if i % 3 == 0 { corner.map(f64::round) } else { corner };
            let b = Aabb { min: corner, max: std::array::from_fn(|a| corner[a] + size[a]) };
            let mut heights: Vec<f64> = Vec::new();
            for_each_sample(&b, |sample, layer| {
                if layer == heights.len() {
                    heights.push(sample[1]);
                }
                assert_eq!(sample[1].to_bits(), heights[layer].to_bits(), "box {b:?}: layer {layer} height");
                let (low, high) = layer_sightline_cells(center, &b, sample[1]).expect("finite box");
                if sample == center {
                    return;
                }
                walks += 1;
                let mut walk = CellWalk::new(sample, center);
                loop {
                    let c = walk.cell();
                    assert!((0..3).all(|a| low[a] <= c[a] && c[a] <= high[a]), "box {b:?} centre {center:?}: cell {c:?}");
                    if !walk.advance() {
                        break;
                    }
                }
            });
        }
        assert!(walks > 50_000, "too few walks: {walks}");
    }

    /// Equal boxes share their first index; boxes equal but for one bound (or a zero's sign) do
    /// not.
    #[test]
    fn distinct_boxes_keep_the_first_of_each() {
        let a = Aabb { min: [0.0, 1.0, 2.0], max: [1.0, 2.0, 3.0] };
        let b = Aabb { max: [1.0, 2.0, 3.5], ..a };
        let c = Aabb { min: [-0.0, 1.0, 2.0], ..a };
        let mut lists = BoxLists::default();
        lists.keep_distinct(&[a, b, a, c, b, a], true);
        assert_eq!(lists.distinct, vec![a, b, c]);
        assert_eq!(lists.slot_of, vec![0, 1, 0, 2, 1, 0]);
        // Weighed again: nothing left of the boxes before; switch off: every box kept.
        lists.keep_distinct(&[b, b], true);
        assert_eq!((lists.distinct.as_slice(), lists.slot_of.as_slice()), ([b].as_slice(), [0, 0].as_slice()));
        lists.keep_distinct(&[a, a], false);
        assert_eq!((lists.distinct.as_slice(), lists.slot_of.as_slice()), ([a, a].as_slice(), [0, 1].as_slice()));
    }

    /// Once warm, a chain of explosions weighs its objects without a list of its own: the only
    /// allocation is the list of parts handed back, on a cube (close boxes) or not (far ones).
    #[test]
    fn weighing_boxes_again_allocates_only_the_answer() {
        let (p, _dir) = crate::tests_g3f13::open("visible-part-allocations");
        let center = [40.5, -59.9, 10.5];
        let near: Vec<Aabb> = (0..10).map(|i| tnt_at([38.5 + f64::from(i % 5), -60.0, 9.5 + f64::from(i / 5)])).collect();
        let far = [tnt_at([60.5, -52.0, 30.5]), tnt_at([20.5, -52.0, -9.5])];
        FORCED_VISIBLE_PART_PATHS.set(Some(VisiblePartPaths::NEW));
        for boxes in [near.as_slice(), far.as_slice()] {
            let first = p.s.seen_percents(center, boxes);
            let before = crate::test_alloc::allocations();
            let again = p.s.seen_percents(center, boxes);
            let allocations = crate::test_alloc::allocations() - before;
            assert_eq!(again, first);
            assert!(allocations <= 1, "{} boxes: {allocations} allocations", boxes.len());
        }
        FORCED_VISIBLE_PART_PATHS.set(None);
    }

    /// The sightline count is the number of sample points the game places, flat, empty and not
    /// finite boxes included.
    #[test]
    fn sightline_count_matches_the_sample_points() {
        let mut r = Draws(17);
        let mut boxes: Vec<Aabb> = (0..2000)
            .map(|i| {
                let corner: [f64; 3] = std::array::from_fn(|_| r.next() * 10.0);
                let size: [f64; 3] = std::array::from_fn(|_| if i % 5 == 0 { 0.0 } else { r.next() * 4.0 - 0.3 });
                Aabb { min: corner, max: std::array::from_fn(|a| corner[a] + size[a]) }
            })
            .collect();
        boxes.push(Aabb { min: [0.0; 3], max: [f64::NAN, 1.0, 1.0] });
        for b in boxes {
            let mut placed = 0;
            for_each_sample(&b, |_, _| placed += 1);
            assert_eq!(sightline_count(&b), placed, "box {b:?}");
        }
    }

    fn tnt_at(at: [f64; 3]) -> Aabb {
        Aabb { min: [at[0] - 0.49, at[1], at[2] - 0.49], max: [at[0] + 0.49, at[1] + 0.98, at[2] + 0.49] }
    }

    /// The cube is filled for boxes close together, not for far ones whose cube would hold far
    /// more cells than their sightlines cross.
    #[test]
    fn cube_is_filled_only_when_it_spares_more_than_it_costs() {
        let limit = VisiblePartPaths::NEW.cube_cost_limit;
        let center = [0.5, 0.0, 0.5];
        let worth =
            |boxes: &[Aabb], limit| worthwhile_cube(center, boxes, walked_cells(center, boxes), limit).is_some();
        let near: Vec<Aabb> = (0..10).map(|i| tnt_at([f64::from(i % 5) - 2.0, 0.0, f64::from(i / 5) * 2.0])).collect();
        assert!(worth(&near, limit));
        let far = [tnt_at([20.5, 8.0, 20.5]), tnt_at([-20.5, 8.0, -20.5])];
        assert!(!worth(&far, limit));
        // Two boxes on the ground 6 blocks away on either side: a flat cube of 225 columns for 54
        // short walks (5.4-5.7 µs a box with it, 2.2 without, loaded machine).
        let apart = [tnt_at([6.5, 0.0, 6.5]), tnt_at([-5.5, 0.0, -5.5])];
        assert!(!worth(&apart, limit));
        assert!(worth(&far, usize::MAX));
        // A box alone: one on the ground 6 blocks away (ratio 2.5) is walked through the world,
        // a zombie 3 blocks away gets its cube.
        let lone_limit = VisiblePartPaths::NEW.lone_box_cube_cost_limit;
        assert!(!worth(&[tnt_at([6.5, 0.0, 6.5])], lone_limit));
        let zombie = Aabb { min: [3.2, 0.0, 3.2], max: [3.8, 1.95, 3.8] };
        assert!(worth(&[zombie], lone_limit));
    }

    /// Cubes the default paths fill for one batch of boxes.
    fn cube_fills(p: &crate::blocks::probe::Probe, center: [f64; 3], boxes: &[Aabb]) -> usize {
        FORCED_VISIBLE_PART_PATHS.set(Some(VisiblePartPaths::NEW));
        let before = CUBE_FILLS.get();
        p.s.seen_percents(center, boxes);
        FORCED_VISIBLE_PART_PATHS.set(None);
        CUBE_FILLS.get() - before
    }

    /// A lone box, or several on one spot, and far boxes are weighed without a cube; a crowd of
    /// close boxes shares one.
    #[test]
    fn lone_and_far_boxes_fill_no_cube() {
        let (p, _dir) = crate::tests_g3f13::open("visible-part-cube-fills");
        let center = [40.5, -59.9, 10.5];
        let lone = tnt_at([42.5, -60.0, 11.5]);
        assert_eq!(cube_fills(&p, center, &[lone]), 0, "one box");
        assert_eq!(cube_fills(&p, center, &[lone, lone, lone]), 0, "three boxes on one spot");
        let far = [tnt_at([60.5, -52.0, 30.5]), tnt_at([20.5, -52.0, -9.5])];
        assert_eq!(cube_fills(&p, center, &far), 0, "two far boxes");
        let near: Vec<Aabb> = (0..10).map(|i| tnt_at([38.5 + f64::from(i % 5), -60.0, 9.5 + f64::from(i / 5)])).collect();
        assert_eq!(cube_fills(&p, center, &near), 1, "ten close boxes");
    }

    /// Tasks the paths split `boxes` around `center` into, `None` for one thread.
    fn tasks_for(paths: VisiblePartPaths, center: [f64; 3], boxes: &[Aabb]) -> Option<usize> {
        paths.parallel_split(boxes.len(), walked_cells(center, boxes)).map(|(_, tasks)| tasks)
    }

    /// The number of tasks follows the walks: none for the primed TNT packed around a heap
    /// explosion (short walks), a few for 300 items on the ground in reach, every thread for a
    /// thousand TNT scattered around.
    #[test]
    fn parallel_tasks_follow_the_walks() {
        let paths = VisiblePartPaths { parallel: true, threads: 32, ..VisiblePartPaths::NEW };
        let center = [0.5, 0.0, 0.5];
        let packed: Vec<Aabb> = (0..64)
            .filter(|&i| i != 21)
            .map(|i| tnt_at([f64::from(i % 4) - 0.5, f64::from(i / 16) - 1.0, f64::from(i / 4 % 4) - 0.5]))
            .collect();
        assert_eq!(tasks_for(paths, center, &packed), None, "heap");
        let items: Vec<Aabb> = (0..400)
            .map(|i| [f64::from(i % 20) * 0.8 - 7.5, f64::from(i / 20) * 0.8 - 7.5])
            .filter(|[x, z]| x * x + z * z < 64.0)
            .map(|[x, z]| Aabb { min: [x, 0.0, z], max: [x + 0.25, 0.25, z + 0.25] })
            .collect();
        assert!(items.len() > 150, "{} items", items.len());
        assert!(tasks_for(paths, center, &items).is_some_and(|tasks| (2..32).contains(&tasks)), "items");
        let mut r = Draws(23);
        let scattered: Vec<Aabb> =
            (0..1000).map(|_| tnt_at([r.next() * 11.0 - 5.0, r.next() * 6.0, r.next() * 11.0 - 5.0])).collect();
        assert_eq!(tasks_for(paths, center, &scattered), Some(32), "a thousand TNT");
        // A task per walked cell: as many tasks as boxes, up to the threads; none when switched
        // off or on one thread.
        let eager = VisiblePartPaths { walked_cells_per_task: 1, ..paths };
        assert_eq!(tasks_for(eager, center, &packed[..3]), Some(3));
        assert_eq!(tasks_for(VisiblePartPaths { parallel: false, ..eager }, center, &scattered), None);
        assert_eq!(tasks_for(VisiblePartPaths { threads: 1, ..eager }, center, &scattered), None);
    }

    /// The work left counts only the layers the air shortcut does not settle: a TNT on the
    /// ground keeps its lowest layer (its sightlines start in the ground's cell), one in open air
    /// none, one sunk in stone all of them.
    #[test]
    fn walks_left_skip_the_layers_the_shortcut_settles() {
        let (mut p, _dir) = crate::tests_g3f13::open("visible-part-walks-left");
        let src = p.s.server_source();
        let _ = p.s.perform(src, "fill 30 -52 0 35 -46 5 minecraft:stone");
        let world = p.s.sight_world();
        let center = [40.5, -59.9, 10.5];
        let on_ground = tnt_at([43.5, -60.0, 12.5]);
        let in_air = tnt_at([44.5, -56.0, 8.5]);
        let sunk = tnt_at([32.5, -50.0, 2.5]);
        let mut cube = SightCube::default();
        let mut left = |b: &Aabb| {
            cube.refill(cube_bounds(center, std::slice::from_ref(b)).expect("cube bounds"), &world, true);
            walks_left(center, b, &ClearLayers::worked_out(&cube, center, b))
        };
        let [along_x, along_y, along_z] = samples_along_axes(&on_ground);
        assert_eq!(along_y, 3);
        assert_eq!(left(&on_ground), along_x * along_z * walk_length(center, &on_ground));
        assert_eq!(left(&in_air), 0);
        assert_eq!(left(&sunk), walked_cells(center, &[sunk]));
    }
}
