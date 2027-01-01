//! Terrain proto-chunk (spec generation-terrain § 1, § 6): blocks of a 16 × 16 column over the
//! whole world height, generation height maps (`WORLD_SURFACE_WG`,
//! `OCEAN_FLOOR_WG`) kept at each placement, positions marked for fluid post-processing.

use std::cell::RefCell;

use crate::biome::SectionBiomes;
use crate::palette::{AIR, BlockId, BlockTable};

/// Height map: "first free y" per column (index `x + 16·z`).
pub type Heightmap = [i32; 256];

#[derive(Debug, Clone)]
pub struct ProtoTerrain {
    pub cx: i32,
    pub cz: i32,
    pub min_y: i32,
    pub height: i32,
    /// Index `((y − min_y)·16 + z)·16 + x`.
    pub blocks: Vec<BlockId>,
    /// Non-air blocks per section (bottom to top).
    pub section_counts: Vec<u16>,
    pub world_surface_wg: Heightmap,
    pub ocean_floor_wg: Heightmap,
    /// Post-processing marks: `(section index << 16) | (x | y << 4 | z << 8)`, once the terrain is
    /// done in the order of the game: section by section from the bottom, column by column in each
    /// (x major, z minor), from the top.
    pub post_processing: Vec<u32>,
    /// Biome of every block of the chunk, over its whole height, as the surface rules read it.
    pub block_biomes: Vec<SectionBiomes>,
}

#[inline]
fn col(x: i32, z: i32) -> usize {
    (x + z * 16) as usize
}

impl ProtoTerrain {
    pub fn new(cx: i32, cz: i32, min_y: i32, height: i32) -> Self {
        ProtoTerrain { blocks: vec![AIR; (256 * height) as usize], ..Self::empty(cx, cz, min_y, height) }
    }

    #[inline]
    pub fn max_y(&self) -> i32 {
        self.min_y + self.height - 1
    }

    #[inline]
    pub fn min_x(&self) -> i32 {
        self.cx * 16
    }

    #[inline]
    pub fn min_z(&self) -> i32 {
        self.cz * 16
    }

    #[inline]
    fn index(&self, x: i32, y: i32, z: i32) -> usize {
        ((((y - self.min_y) << 4) + z) * 16 + x) as usize
    }

    /// State in local coordinates x, z (0..16) and world y; air outside the height.
    #[inline]
    pub fn get(&self, x: i32, y: i32, z: i32) -> BlockId {
        if y < self.min_y || y > self.max_y() { AIR } else { self.blocks[self.index(x, y, z)] }
    }

    /// Raw placement into the section (without height maps), like the filling.
    #[inline]
    pub fn set_raw(&mut self, t: &BlockTable, x: i32, y: i32, z: i32, s: BlockId) -> BlockId {
        let i = self.index(x, y, z);
        let old = self.blocks[i];
        self.blocks[i] = s;
        let sec = ((y - self.min_y) >> 4) as usize;
        match (t.is_air(old), t.is_air(s)) {
            (true, false) => self.section_counts[sec] += 1,
            (false, true) => self.section_counts[sec] -= 1,
            _ => {}
        }
        old
    }

    #[inline]
    pub fn section_empty(&self, y: i32) -> bool {
        self.section_counts[((y - self.min_y) >> 4) as usize] == 0
    }

    /// Placement in a proto-chunk (§ 1): ignored outside the height or if air is placed in an
    /// empty section; otherwise generation maps updated.
    pub fn set(&mut self, t: &BlockTable, x: i32, y: i32, z: i32, s: BlockId) {
        if y < self.min_y || y > self.max_y() {
            return;
        }
        if s == AIR && self.section_empty(y) {
            return;
        }
        self.set_raw(t, x, y, z, s);
        self.update_heightmaps(t, x, y, z, s);
    }

    /// Overwrites a plain solid by another one in place (`RUSTCRAFT_OPT_DIRECT_SOLID_WRITE`), and
    /// says whether it did. Same result as [`ProtoTerrain::set`]: the old block already counts in the
    /// section and is at or below the top of both height maps, the new one counts in the same
    /// ones and carries no fluid, so no count, map or mark can change. `y` must be inside the height.
    #[inline]
    pub fn replace_plain_solid(&mut self, t: &BlockTable, x: i32, y: i32, z: i32, s: BlockId) -> bool {
        debug_assert!(y >= self.min_y && y <= self.max_y());
        let i = self.index(x, y, z);
        let replaceable = t.is_plain_solid(self.blocks[i]) && t.is_plain_solid(s);
        if replaceable {
            self.blocks[i] = s;
        }
        replaceable
    }

    /// The 256 states of the layer at world y (index `x + 16·z`), which must be inside the height.
    #[inline]
    pub fn layer_mut(&mut self, y: i32) -> &mut [BlockId] {
        let start = self.index(0, y, 0);
        &mut self.blocks[start..start + 256]
    }

    /// Update of the two generation maps for a placement (game order: seabed then surface).
    pub fn update_heightmaps(&mut self, t: &BlockTable, x: i32, y: i32, z: i32, s: BlockId) {
        let of = self.ocean_floor_wg[col(x, z)];
        if let Some(v) = self.updated(x, y, z, of, t.blocks_motion(s), |b| t.blocks_motion(b)) {
            self.ocean_floor_wg[col(x, z)] = v;
        }
        let ws = self.world_surface_wg[col(x, z)];
        if let Some(v) = self.updated(x, y, z, ws, !t.is_air(s), |b| !t.is_air(b)) {
            self.world_surface_wg[col(x, z)] = v;
        }
    }

    fn updated(&self, x: i32, y: i32, z: i32, first: i32, counts: bool, pred: impl Fn(BlockId) -> bool) -> Option<i32> {
        if y <= first - 2 {
            return None;
        }
        if counts {
            return (y >= first).then_some(y + 1);
        }
        if first - 1 == y {
            for yy in (self.min_y..y).rev() {
                if pred(self.blocks[self.index(x, yy, z)]) {
                    return Some(yy + 1);
                }
            }
            return Some(self.min_y);
        }
        None
    }

    /// `WORLD_SURFACE_WG` − 1: y of the highest non-air block (like the game's height read).
    #[inline]
    pub fn surface_height(&self, x: i32, z: i32) -> i32 {
        self.world_surface_wg[col(x, z)] - 1
    }

    /// Marks a position (local coordinates, world y) for post-processing.
    pub fn mark_post_processing(&mut self, x: i32, y: i32, z: i32) {
        let sec = ((y - self.min_y) >> 4) as u32;
        let packed = (x & 15) as u32 | (((y & 15) as u32) << 4) | (((z & 15) as u32) << 8);
        self.post_processing.push((sec << 16) | packed);
    }

    /// Puts the marks in the order of the game, which builds each column in one go.
    pub fn sort_post_processing(&mut self) {
        // Section, x, z, then y from the top.
        self.post_processing.sort_by_key(|m| (m >> 16, m & 15, m >> 8 & 15, 15 - (m >> 4 & 15)));
    }

    /// Index of the highest non-empty section (`None` if everything is empty).
    pub fn highest_filled_section(&self) -> Option<usize> {
        self.section_counts.iter().rposition(|c| *c != 0)
    }

    /// Index in [`Self::section_counts`] of the section holding world y.
    #[inline]
    pub fn section_index(&self, y: i32) -> usize {
        ((y - self.min_y) >> 4) as usize
    }

    /// Writes `s` into a cell nothing has written yet (still plain air), without reading the old
    /// block back nor touching the counts or the maps: the caller keeps them.
    #[inline]
    pub fn set_fresh(&mut self, x: i32, y: i32, z: i32, s: BlockId) {
        let i = self.index(x, y, z);
        debug_assert_eq!(self.blocks[i], AIR, "cell written twice");
        self.blocks[i] = s;
    }

    /// Both generation maps of column (x, z) from the y of its highest block that blocks motion
    /// and of its highest block that is not air (`None`: the world bottom).
    pub fn set_generation_heights(&mut self, x: i32, z: i32, blocks_motion: Option<i32>, not_air: Option<i32>) {
        self.ocean_floor_wg[col(x, z)] = blocks_motion.map_or(self.min_y, |y| y + 1);
        self.world_surface_wg[col(x, z)] = not_air.map_or(self.min_y, |y| y + 1);
    }

    /// Like [`Self::new`], with the block buffer this thread handed back through
    /// [`Self::recycle_blocks`] when it has one (cleared to air again) instead of a new one.
    pub fn with_spare_blocks(cx: i32, cz: i32, min_y: i32, height: i32) -> Self {
        let Some(mut blocks) = SPARE_BLOCKS.with(|slot| slot.borrow_mut().take()) else {
            return Self::new(cx, cz, min_y, height);
        };
        blocks.clear();
        blocks.resize((256 * height) as usize, AIR);
        ProtoTerrain { blocks, ..Self::empty(cx, cz, min_y, height) }
    }

    /// Hands the block buffer to the calling thread, for its next [`Self::with_spare_blocks`].
    pub fn recycle_blocks(self) {
        SPARE_BLOCKS.with(|slot| *slot.borrow_mut() = Some(self.blocks));
    }

    /// Chunk without block buffer (filled in by the constructors).
    fn empty(cx: i32, cz: i32, min_y: i32, height: i32) -> Self {
        ProtoTerrain {
            cx,
            cz,
            min_y,
            height,
            blocks: Vec::new(),
            section_counts: vec![0; (height >> 4) as usize],
            world_surface_wg: [min_y; 256],
            ocean_floor_wg: [min_y; 256],
            post_processing: Vec::new(),
            block_biomes: Vec::new(),
        }
    }
}

thread_local! {
    /// Block buffer of the last proto-chunk this thread converted (`RUSTCRAFT_OPT_REUSE_PROTO_BUFFER`):
    /// 196 KB in the main world, taken back by the next chunk generated on the thread.
    static SPARE_BLOCKS: RefCell<Option<Vec<BlockId>>> = const { RefCell::new(None) };
}
