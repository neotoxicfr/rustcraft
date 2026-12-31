//! Blending of new terrain into the chunks an older version generated (spec
//! `docs/specs/generation-terrain.md` § 11).
//!
//! An old chunk is a chunk that carries `blending_data`. It is described by up to 16 columns on its
//! edges ([`OldChunk`]): the height of its surface, its density by cells of 8 blocks and its biomes.
//! A chunk generated within reach of old ones bends its relief, its density and its biomes towards
//! those columns ([`Blend`]). Nothing here knows about the disk.

use std::sync::{Arc, LazyLock, OnceLock};

use hashbrown::HashMap;

use crate::decor_blocks::{Blocks, State};
use crate::decor_region::{DecoChunk, Hm};
use crate::noise::{NoiseStack, NormalNoise};
use crate::rng::Rng;

/// Columns kept on the edges of an old chunk, by quart of the chunk; 4 is the far side, read at
/// block 15.
const EDGES: [(i32, i32); 16] = [
    (3, 0),
    (2, 0),
    (1, 0),
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (0, 4),
    (1, 4),
    (2, 4),
    (3, 4),
    (4, 4),
    (4, 3),
    (4, 2),
    (4, 1),
    (4, 0),
];

/// The eight chunks around another, in the order of the bits of [`NewSides`].
pub const AROUND: [(i32, i32); 8] = [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

/// Sides and corners of an old chunk where the neighbour is not an old one (bits of [`AROUND`]).
pub type NewSides = u8;

const N: NewSides = 1;
const NE: NewSides = 1 << 1;
const E: NewSides = 1 << 2;
const SE: NewSides = 1 << 3;
const S: NewSides = 1 << 4;
const W: NewSides = 1 << 6;
const NW: NewSides = 1 << 7;

/// Is the column of an edge kept, given the new neighbours?
fn kept(edge: (i32, i32), new: NewSides) -> bool {
    let has = |sides: NewSides| new & sides == sides;
    match edge {
        (0, 0) => new & (N | W | NW) != 0,
        (4, 0) => has(E | NE),
        (4, 4) => has(E | S | SE),
        (_, 0) => has(N),
        (0, 1..=3) => has(W),
        (4, _) => has(E),
        _ => has(S),
    }
}

/// Reach of the relief and of the biomes, in quarts, and in chunks.
const REACH_QUARTS: f64 = 27.0;
pub const REACH_CHUNKS: i32 = 7;
/// A column that has no height.
const NO_HEIGHT: f32 = f32::MAX;
/// Height of a density cell.
const CELL: i32 = 8;
/// Densities of the columns are kept 10 times larger than they are read.
const DENSITY_SCALE: f32 = 0.1;

/// The highest of these blocks is the surface of an old column.
const SURFACE: [&str; 11] = [
    "podzol",
    "gravel",
    "grass_block",
    "stone",
    "coarse_dirt",
    "sand",
    "red_sand",
    "mycelium",
    "snow_block",
    "terracotta",
    "dirt",
];

/// What the edges of an old chunk read of a block.
#[derive(Debug)]
pub struct EdgeBlocks {
    surface: Vec<u16>,
    not_ground: Vec<u16>,
    not_ground_tags: Vec<u16>,
}

impl EdgeBlocks {
    pub fn new(b: &Blocks) -> Self {
        let ids = |names: &[&str]| names.iter().filter_map(|n| b.block_id(n)).collect();
        EdgeBlocks {
            surface: ids(&SURFACE),
            not_ground: ids(&["brown_mushroom_block", "red_mushroom_block"]),
            not_ground_tags: ["minecraft:leaves", "minecraft:logs"].iter().filter_map(|t| b.tag(t)).collect(),
        }
    }

    fn is_surface(&self, b: &Blocks, s: State) -> bool {
        self.surface.contains(&b.block(s))
    }

    fn is_ground(&self, b: &Blocks, s: State) -> bool {
        !b.facts(s).collision_empty
            && !self.not_ground.contains(&b.block(s))
            && !self.not_ground_tags.iter().any(|&t| b.in_tag(s, t))
    }
}

/// What the terrain of a chunk made by an older version covers, and the heights of its edges when
/// they were already saved (`blending_data`).
#[derive(Debug, Clone, PartialEq)]
pub struct OldTerrain {
    pub min_section: i32,
    /// Excluded.
    pub max_section: i32,
    heights: Option<[f32; 16]>,
}

impl OldTerrain {
    /// `None`: a bound is missing, or the list of heights has another length than 16; the chunk
    /// then counts as a new one.
    pub fn read(data: &rc_proto::nbt::Nbt) -> Option<Self> {
        use rc_proto::nbt::Nbt;
        let section = |k: &str| data.get(k).and_then(Nbt::as_i64).map(|v| v as i32);
        let heights = match data.get("heights") {
            Some(Nbt::List(l)) => {
                let read: Option<Vec<f32>> = l
                    .iter()
                    .map(|v| match v {
                        Nbt::Float(f) => Some(*f),
                        Nbt::Double(d) => Some(*d as f32),
                        other => other.as_i64().map(|i| i as f32),
                    })
                    .collect();
                // Entries that are no numbers: as if there was no list.
                match read {
                    Some(read) => Some(<[f32; 16]>::try_from(read).ok()?),
                    None => None,
                }
            }
            _ => None,
        };
        Some(OldTerrain { min_section: section("min_section")?, max_section: section("max_section")?, heights })
    }

    pub fn min_y(&self) -> i32 {
        self.min_section * 16
    }

    /// Highest block.
    pub fn max_y(&self) -> i32 {
        self.max_section * 16 - 1
    }

    fn sections(&self) -> usize {
        (self.max_section - self.min_section).max(0) as usize
    }
}

/// How far an old chunk has been made: what is left of its generation to read its edges from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldStage {
    /// It still has the biomes of its cells.
    Undecorated,
    /// It only has the biomes of its blocks.
    Decorated,
    /// It has no generation height map any more either.
    Full,
}

/// One edge column of an old chunk.
#[derive(Debug, Clone, PartialEq)]
struct Edge {
    /// By cell of 8 blocks, from the one above the bottom of the old terrain.
    density: Box<[f32]>,
    /// By quart, from the bottom of the old terrain.
    biomes: Box<[u16]>,
}

/// An old chunk seen from the new terrain around it.
#[derive(Debug, Clone, PartialEq)]
pub struct OldChunk {
    terrain: OldTerrain,
    heights: [f32; 16],
    edges: [Option<Edge>; 16],
}

impl OldChunk {
    /// Reads the edges of `c`, made up to `stage`, that face the new sides `new`.
    pub fn read(terrain: OldTerrain, c: &DecoChunk, new: NewSides, stage: OldStage, b: &Blocks, blocks: &EdgeBlocks) -> Self {
        let mut heights = terrain.heights.unwrap_or([NO_HEIGHT; 16]);
        let edges = std::array::from_fn(|i| {
            let (qx, qz) = EDGES[i];
            if !kept((qx, qz), new) {
                return None;
            }
            let (x, z) = ((qx * 4).min(15), (qz * 4).min(15));
            if heights[i] == NO_HEIGHT {
                heights[i] = surface_height(&terrain, c, (x, z), stage, b, blocks) as f32;
            }
            Some(Edge {
                density: density_column(&terrain, c, (x, z), heights[i].floor() as i32, b, blocks),
                biomes: biome_column(&terrain, c, (x, z), stage),
            })
        });
        OldChunk { terrain, heights, edges }
    }

    /// The 16 heights to save with the chunk, `None` as long as no column has one.
    pub fn heights(&self) -> Option<[f32; 16]> {
        self.heights.iter().any(|&h| h != NO_HEIGHT).then_some(self.heights)
    }

    fn bottom_cell(&self) -> i32 {
        self.terrain.min_section * 2
    }

    /// Density of the edge column `i` at the vertical cell `cy`.
    fn density_at(&self, i: usize, cy: i32) -> Option<f32> {
        let k = usize::try_from(cy - self.bottom_cell() - 1).ok()?;
        self.edges[i].as_ref()?.density.get(k).map(|d| d * DENSITY_SCALE)
    }
}

fn state_at(c: &DecoChunk, x: i32, y: i32, z: i32) -> Option<State> {
    (y >= c.min_y && y < c.min_y + c.height).then(|| c.blocks[c.index(x, y, z)])
}

/// Looked for from the generation height map, from the top of the old terrain without one.
fn surface_height(
    t: &OldTerrain,
    c: &DecoChunk,
    (x, z): (i32, i32),
    stage: OldStage,
    b: &Blocks,
    blocks: &EdgeBlocks,
) -> i32 {
    let highest = if stage == OldStage::Full || c.without_generation_surface {
        t.max_y()
    } else {
        t.max_y().min(i32::from(c.heights[Hm::WorldSurfaceWg as usize][(x + 16 * z) as usize]) - 1)
    };
    (t.min_y() + 1..=highest)
        .rev()
        .find(|&y| state_at(c, x, y, z).is_some_and(|s| blocks.is_surface(b, s)))
        .unwrap_or_else(|| t.min_y())
}

fn density_column(
    t: &OldTerrain,
    c: &DecoChunk,
    (x, z): (i32, i32),
    height: i32,
    b: &Blocks,
    blocks: &EdgeBlocks,
) -> Box<[f32]> {
    let mut column = vec![-1.0f32; t.sections() * 2].into_boxed_slice();
    let n = column.len();
    if n == 0 {
        return column;
    }
    let mut y = t.max_y() + 1;
    let mut read = |count: i32| {
        (0..count).fold(0.0f32, |sum, _| {
            y -= 1;
            let ground = state_at(c, x, y, z).is_some_and(|s| blocks.is_ground(b, s));
            sum + if ground { 1.0 } else { -1.0 }
        })
    };
    let mut above = read(7);
    for cell in column[..n - 1].iter_mut().rev() {
        let between = read(1);
        let below = read(7);
        *cell = (above + between + below) / 15.0;
        above = below;
    }
    // The two cells around the surface are set so that the density crosses 0 at its height.
    let k = height.div_euclid(CELL) - (t.min_section * 2 + 1);
    if k >= 0 && k < n as i32 - 1 {
        let in_cell = (height as f32 + 0.5) % 8.0 / 8.0;
        let above = (1.0 - in_cell) / in_cell;
        let largest = above.max(1.0) * 0.25;
        column[k as usize + 1] = -above / largest;
        column[k as usize] = 1.0 / largest;
    }
    column
}

/// Biomes of the column (x, z), one per quart. From its decoration on a chunk only knows those of its
/// blocks: the game reads them two blocks further on each axis, and turns back past the side of the chunk, so the far
/// columns (block 15) get the biomes of block 1.
fn biome_column(t: &OldTerrain, c: &DecoChunk, (x, z): (i32, i32), stage: OldStage) -> Box<[u16]> {
    let by_block = stage != OldStage::Undecorated;
    let quarts = c.height >> 2;
    let (x, z) = if by_block { ((x + 2) & 15, (z + 2) & 15) } else { (x, z) };
    (0..t.sections() as i32 * 4)
        .map(|i| {
            let qy = (t.min_section * 4 + i - (c.min_y >> 2)).clamp(0, quarts - 1);
            match c.block_biomes.get((qy >> 2) as usize) {
                Some(Some(biomes)) if by_block => biomes.get(((((qy & 3) * 4 + 2) * 16 + z) * 16 + x) as usize),
                _ => c.biomes[((qy * 4 + (z >> 2)) * 4 + (x >> 2)) as usize],
            }
        })
        .collect()
}

/// The noise that frays the borders: the one of `minecraft:offset`, drawn from a fixed seed, the
/// same in every world.
static FRAY: LazyLock<NoiseStack> = LazyLock::new(|| {
    let shape = r#"{"base_octave": -3, "octave_count": 4, "base_amplitude": 0.9381732587751005,
        "amplitude_modifiers": [1.0, 1.0, 1.0, 0.0]}"#;
    let shape = crate::json::parse(shape).expect("fixed text");
    NormalNoise::from_json(&shape).expect("fixed noise").create(&mut Rng::xoroshiro(42))
});

/// Order in which the game walks the chunks it put, in the order of `chunks`, in a hash table with
/// the chunk as a 64-bit key: the sums and the ties of the blending depend on it.
pub fn walk_order(chunks: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let key = |(x, z): (i32, i32)| i64::from(x) & 0xffff_ffff | i64::from(z) << 32;
    let slot = |key: i64| {
        let h = (key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let h = h ^ (h >> 32);
        (h ^ (h >> 16)) as usize
    };
    fn put(table: &mut [Option<(i32, i32)>], from: usize, chunk: (i32, i32)) {
        let mask = table.len() - 1;
        let mut at = from & mask;
        while table[at].is_some() {
            at = (at + 1) & mask;
        }
        table[at] = Some(chunk);
    }
    let mut table: Vec<Option<(i32, i32)>> = vec![None; 32];
    // The key 0 lives apart, but counts.
    let mut zero = None;
    for (held, &chunk) in chunks.iter().enumerate() {
        if key(chunk) == 0 {
            zero = Some(chunk);
        } else {
            put(&mut table, slot(key(chunk)), chunk);
        }
        if held >= table.len() * 3 / 4 {
            let mut larger = vec![None; table.len() * 2];
            for &old in table.iter().rev().flatten() {
                put(&mut larger, slot(key(old)), old);
            }
            table = larger;
        }
    }
    zero.into_iter().chain(table.into_iter().rev().flatten()).collect()
}

/// Relief of a quart: weight of the new terrain and offset of the old one.
type Relief = (f32, f32);

/// Offset of the relief that puts the surface at the height `h`.
fn offset_of_height(h: f64) -> f64 {
    let y = h + 0.5;
    let in_cell = (y % 8.0 + 8.0) % 8.0;
    (32.0 * (y - 128.0) - 3.0 * (y - 120.0) * in_cell + 3.0 * in_cell * in_cell) / (128.0 * (32.0 - 3.0 * in_cell))
}

fn length2(x: i32, z: i32) -> f64 {
    let (x, z) = (x as f32, z as f32);
    f64::from((x * x + z * z).sqrt())
}

fn length3(x: i32, y: i32, z: i32) -> f64 {
    let (x, y, z) = (x as f32, y as f32, z as f32);
    f64::from((x * x + y * y + z * z).sqrt())
}

/// Weighted average of values around a point, and the distance of the closest one.
struct Average {
    weights: f64,
    sum: f64,
    closest: f64,
}

impl Average {
    const EMPTY: Average = Average { weights: 0.0, sum: 0.0, closest: f64::INFINITY };

    fn add(&mut self, distance: f64, value: f32) {
        if distance < self.closest {
            self.closest = distance;
        }
        let weight = 1.0 / (distance * distance * distance * distance);
        self.sum += f64::from(value) * weight;
        self.weights += weight;
    }

    /// `None`: nothing in reach.
    fn mean(&self) -> Option<f64> {
        (self.closest != f64::INFINITY).then(|| self.sum / self.weights)
    }
}

/// Old terrain cut out of the caves: centre and half height of the block of the chunk.
#[derive(Debug, Clone, Copy)]
struct OldBlock {
    x: f64,
    y: f64,
    z: f64,
    half_height: f64,
}

/// Quarts whose relief is kept, from the chunk's own: what its terrain and its aquifers read.
const GRID_MARGIN: i32 = 12;
const GRID_SIDE: i32 = 2 * GRID_MARGIN + 4;

/// The old terrain in reach of a chunk, itself included.
#[derive(Debug)]
pub struct Blend {
    /// For the relief and the biomes, in the game's order.
    near: Vec<((i32, i32), Arc<OldChunk>)>,
    /// For the density: the 3 × 3 chunks, in the game's order.
    close: Vec<((i32, i32), Arc<OldChunk>)>,
    at: HashMap<(i32, i32), Arc<OldChunk>>,
    old_blocks: Vec<OldBlock>,
    first_quart: (i32, i32),
    relief: Vec<OnceLock<Relief>>,
}

impl Blend {
    /// The blending of the chunk `centre`; `old` gives the old chunks. `None`: none in reach, the
    /// chunk is made as in a world without any.
    pub fn around(centre: (i32, i32), old: impl Fn((i32, i32)) -> Option<Arc<OldChunk>>) -> Option<Blend> {
        let mut at = HashMap::new();
        let (mut near, mut close) = (Vec::new(), Vec::new());
        for dx in -REACH_CHUNKS..=REACH_CHUNKS {
            for dz in -REACH_CHUNKS..=REACH_CHUNKS {
                let chunk = (centre.0 + dx, centre.1 + dz);
                if dx * dx + dz * dz > (REACH_CHUNKS + 1) * (REACH_CHUNKS + 1) {
                    continue;
                }
                let Some(data) = old(chunk) else { continue };
                at.insert(chunk, data);
                near.push(chunk);
                if dx.abs() <= 1 && dz.abs() <= 1 {
                    close.push(chunk);
                }
            }
        }
        if near.is_empty() {
            return None;
        }
        let old_blocks = close
            .iter()
            .map(|chunk| {
                let t = &at[chunk].terrain;
                let half_height = f64::from(t.sections() as i32 * 16) / 2.0;
                OldBlock {
                    x: f64::from((chunk.0 - centre.0) * 16) + 8.0,
                    y: f64::from(t.min_y()) + half_height,
                    z: f64::from((chunk.1 - centre.1) * 16) + 8.0,
                    half_height,
                }
            })
            .collect();
        let in_order = |chunks: &[(i32, i32)]| walk_order(chunks).into_iter().map(|c| (c, at[&c].clone())).collect();
        Some(Blend {
            near: in_order(&near),
            close: in_order(&close),
            old_blocks,
            first_quart: (centre.0 * 4 - GRID_MARGIN, centre.1 * 4 - GRID_MARGIN),
            relief: (0..GRID_SIDE * GRID_SIDE).map(|_| OnceLock::new()).collect(),
            at,
        })
    }

    /// Weight of the new terrain at the block (x, z): 0 on an old edge, 1 out of reach.
    pub fn alpha(&self, x: i32, z: i32) -> f32 {
        self.relief(x >> 2, z >> 2).0
    }

    /// Offset of the old relief at the block (x, z).
    pub fn offset(&self, x: i32, z: i32) -> f32 {
        self.relief(x >> 2, z >> 2).1
    }

    fn relief(&self, qx: i32, qz: i32) -> Relief {
        let (gx, gz) = (qx - self.first_quart.0, qz - self.first_quart.1);
        if (0..GRID_SIDE).contains(&gx) && (0..GRID_SIDE).contains(&gz) {
            *self.relief[(gx + gz * GRID_SIDE) as usize].get_or_init(|| self.compute_relief(qx, qz))
        } else {
            self.compute_relief(qx, qz)
        }
    }

    fn compute_relief(&self, qx: i32, qz: i32) -> Relief {
        let height_of = |c: &OldChunk, (x, z): (i32, i32)| {
            let i = EDGES.iter().position(|&e| e == (x, z))?;
            Some(c.heights[i]).filter(|&h| h != NO_HEIGHT)
        };
        if let Some(h) = self.on_edge(qx, qz, height_of) {
            return (0.0, offset_of_height(f64::from(h)) as f32);
        }
        let mut heights = Average::EMPTY;
        for ((cx, cz), c) in &self.near {
            for (&(x, z), &h) in EDGES.iter().zip(&c.heights) {
                if h == NO_HEIGHT {
                    continue;
                }
                let distance = length2(qx - (cx * 4 + x), qz - (cz * 4 + z));
                if distance <= REACH_QUARTS {
                    heights.add(distance, h);
                }
            }
        }
        let Some(mean) = heights.mean() else { return (1.0, 0.0) };
        let a = (heights.closest / (REACH_QUARTS + 1.0)).clamp(0.0, 1.0);
        ((3.0 * a * a - 2.0 * a * a * a) as f32, offset_of_height(mean) as f32)
    }

    /// Value the old chunks hold for a quart: its own chunk, then, on the first row of a chunk, the
    /// chunks whose far side it is.
    fn on_edge(&self, qx: i32, qz: i32, value: impl Fn(&OldChunk, (i32, i32)) -> Option<f32>) -> Option<f32> {
        let (cx, cz) = (qx >> 2, qz >> 2);
        let of = |chunk: (i32, i32)| {
            self.at.get(&chunk).and_then(|c| value(c, (qx - chunk.0 * 4, qz - chunk.1 * 4)))
        };
        let (first_x, first_z) = (qx & 3 == 0, qz & 3 == 0);
        of((cx, cz))
            .or_else(|| if first_x && first_z { of((cx - 1, cz - 1)) } else { None })
            .or_else(|| if first_x { of((cx - 1, cz)) } else { None })
            .or_else(|| if first_z { of((cx, cz - 1)) } else { None })
    }

    /// Density at the block (x, y, z), `noise` being the one of the new terrain.
    pub fn density(&self, x: i32, y: i32, z: i32, noise: f32) -> f32 {
        let (qx, cy, qz) = (x >> 2, y / CELL, z >> 2);
        let density_of = |c: &OldChunk, edge: (i32, i32)| {
            // The bottom of the old terrain is solid over the whole chunk.
            if cy == c.bottom_cell() {
                return Some(DENSITY_SCALE);
            }
            c.density_at(EDGES.iter().position(|&e| e == edge)?, cy)
        };
        if let Some(d) = self.on_edge(qx, qz, density_of) {
            return d;
        }
        let mut densities = Average::EMPTY;
        for ((cx, cz), c) in &self.close {
            for (i, &(ex, ez)) in EDGES.iter().enumerate() {
                if c.edges[i].is_none() {
                    continue;
                }
                for cell in [cy - 1, cy] {
                    let Some(d) = c.density_at(i, cell) else { continue };
                    let distance = length3(qx - (cx * 4 + ex), (cy - cell) * 2, qz - (cz * 4 + ez));
                    if distance <= 2.0 {
                        densities.add(distance, d);
                    }
                }
            }
        }
        let Some(mean) = densities.mean() else { return noise };
        let a = (densities.closest / 3.0).clamp(0.0, 1.0);
        (mean + a * (f64::from(noise) - mean)) as f32
    }

    /// Replaces, in the biomes of a chunk whose first quart is `first` (order y, z, x), those the
    /// old chunks impose.
    pub fn bend_biomes(&self, first: [i32; 3], biomes: &mut [u16]) {
        let [x0, y0, z0] = first;
        let rows = biomes.len() as i32 / 16;
        // The closest column depends on y only through which old terrains reach that height.
        let mut cuts: Vec<i32> = vec![y0, y0 + rows];
        for (_, c) in &self.near {
            cuts.extend([c.terrain.min_section * 4, c.terrain.max_section * 4]);
        }
        cuts.retain(|&y| (y0..=y0 + rows).contains(&y));
        cuts.sort_unstable();
        cuts.dedup();
        for qz in 0..4 {
            for qx in 0..4 {
                for rows in cuts.windows(2) {
                    let Some((c, i)) = self.closest_biomes(x0 + qx, rows[0], z0 + qz) else { continue };
                    let Some(edge) = &c.edges[i] else { continue };
                    for y in rows[0]..rows[1] {
                        let at = (((y - y0) * 4 + qz) * 4 + qx) as usize;
                        biomes[at] = edge.biomes[(y - c.terrain.min_section * 4) as usize];
                    }
                }
            }
        }
    }

    /// The old column whose biomes hold at a quart, `None` where the new ones do.
    fn closest_biomes(&self, qx: i32, qy: i32, qz: i32) -> Option<(&OldChunk, usize)> {
        let mut closest = f32::INFINITY;
        let mut found = None;
        for ((cx, cz), c) in &self.near {
            if qy < c.terrain.min_section * 4 || qy >= c.terrain.max_section * 4 {
                continue;
            }
            for (i, &(x, z)) in EDGES.iter().enumerate() {
                if c.edges[i].is_none() {
                    continue;
                }
                let distance = length2(qx - (cx * 4 + x), qz - (cz * 4 + z)) as f32;
                if f64::from(distance) <= REACH_QUARTS && distance < closest {
                    closest = distance;
                    found = Some((&**c, i));
                }
            }
        }
        let fray = FRAY.get(f64::from(qx), 0.0, f64::from(qz)) * 12.0;
        let a = ((closest + fray) / (REACH_QUARTS as f32 + 1.0)).clamp(0.0, 1.0);
        found.filter(|_| a <= 0.5)
    }

    /// Next to old terrain, the caves are only dug less than 4 blocks away from it (x and z in the
    /// chunk): the game's own behaviour, though the reverse was surely meant.
    pub fn lets_carve(&self, x: i32, y: i32, z: i32) -> bool {
        if self.old_blocks.is_empty() {
            return true;
        }
        let (bx, by, bz) = (f64::from(x), f64::from(y), f64::from(z));
        let fray = |a: f64, b: f64, c: f64| f64::from(FRAY.get(a, b, c) * 4.0);
        let p = [bx + 0.5 + fray(bx, by, bz), by + 0.5 + fray(by, bz, bx), bz + 0.5 + fray(bz, bx, by)];
        self.old_blocks.iter().any(|o| {
            let outside = |v: f64, half: f64| (v.abs() - half).max(0.0);
            let (dx, dy, dz) =
                (outside(p[0] - o.x, 8.0), outside(p[1] - o.y, o.half_height), outside(p[2] - o.z, 8.0));
            (dx * dx + dy * dy + dz * dz).sqrt() < 4.0
        })
    }
}

#[cfg(test)]
#[path = "blend_tests.rs"]
mod tests;
