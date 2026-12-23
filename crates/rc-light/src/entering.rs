//! Full light of a chunk whose neighbours already have theirs. Only the light computed since the
//! chunks were loaded crosses the borders: what a neighbour was saved with stays on its side, which
//! leaves a dark seam until a block changes there (`docs/specs/anvil-world.md`, § 4.4).
//!
//! The chunk starts dark. Its own sources and what enters from its neighbours spread through the
//! nine chunks, and stop at a cell that already has as much light.

use std::sync::Arc;

use rc_world::{LIGHT_BYTES, LightLayer};

use crate::full::{sky_from_above, sky_source_height};
use crate::{LightSheets, LightTables, STEP, nibble, set_nibble};

/// Side of the nine chunks.
const W: i32 = 48;
/// The chunk to light, among the nine (same order as [`crate::Columns`]).
const MIDDLE: usize = 4;

/// A chunk that has its light.
#[derive(Clone, Copy)]
pub struct Lit<'a> {
    /// States, as in [`crate::Columns`].
    pub blocks: &'a [u32],
    pub sky: &'a [LightLayer],
    pub block: &'a [LightLayer],
    /// Sky and block sheets it was read with: only what it has above them leaves it. `None`: all
    /// its light was computed since it was loaded.
    pub read: Option<(&'a [LightLayer], &'a [LightLayer])>,
}

/// Lights the chunk of states `blocks` among `around` (order of [`crate::Columns`], the middle one
/// ignored, `None`: absent or not lit yet). Returns the sheets of the chunk (index 4) and of the
/// neighbours it brightens.
pub fn light_chunk_among(
    t: &LightTables,
    blocks: &[u32],
    around: &[Option<Lit>; 9],
    height: i32,
    has_sky: bool,
) -> Vec<(usize, LightSheets)> {
    let mut states = around.map(|n| n.map(|n| n.blocks));
    states[MIDDLE] = Some(blocks);
    let solve = |sky: bool| {
        let layers = |n: Lit<'_>| (if sky { n.sky } else { n.block }).to_vec();
        let mut spread = Spread {
            t,
            states,
            height,
            sky,
            sheets: around.map(|n| n.map(layers).unwrap_or_default()),
            changed: [false; 9],
            buckets: Default::default(),
        };
        spread.sheets[MIDDLE] = vec![Some(rc_world::zero_layer()); height as usize / 16 + 2];
        if sky {
            spread.sky_sources();
        } else {
            spread.block_sources(blocks);
        }
        spread.enter(around);
        spread.run();
        spread
    };
    let block = solve(false);
    let sky = has_sky.then(|| solve(true));
    (0..9)
        .filter(|&i| i == MIDDLE || block.changed[i] || sky.as_ref().is_some_and(|s| s.changed[i]))
        .map(|i| {
            let mut sheets = match &sky {
                Some(s) => (s.sheets[i].clone(), block.sheets[i].clone()),
                None if i == MIDDLE => (vec![None; height as usize / 16 + 2], block.sheets[i].clone()),
                None => (around[i].map(|n| n.sky.to_vec()).unwrap_or_default(), block.sheets[i].clone()),
            };
            if i == MIDDLE {
                as_full_light(&mut sheets);
            }
            (i, sheets)
        })
        .collect()
}

/// The sheets the full light leaves out: dark ones for the blocks, those of the open sky.
fn as_full_light((sky, block): &mut LightSheets) {
    for sheet in sky.iter_mut().chain(block.iter_mut()) {
        if let Some(shared) = sheet.as_ref().and_then(|s| rc_world::shared_layer_equal_to(s)) {
            *sheet = Some(shared);
        }
    }
    let n = sky.len();
    if let Some(over) = sky.last_mut() {
        *over = None;
    }
    for sheet in sky.iter_mut().take(n.saturating_sub(1)).rev() {
        if sheet.as_ref().is_some_and(|s| !Arc::ptr_eq(s, &rc_world::full_layer())) {
            break;
        }
        *sheet = None;
    }
    if let Some(under) = sky.first_mut() {
        *under = None;
    }
    for sheet in block {
        sheet.take_if(|s| Arc::ptr_eq(s, &rc_world::zero_layer()));
    }
}

/// Light of a cell of `sheets`. A missing sheet reads as the game reads it: dark for the blocks'
/// light; for the sky's, the lowest plane of the sheet above, or the open sky.
fn level(sheets: &[LightLayer], sheet: usize, [x, y, z]: [usize; 3], sky: bool) -> u8 {
    match &sheets[sheet] {
        Some(s) => nibble(s, x, y, z),
        None if sky => sheets[sheet + 1..].iter().flatten().next().map_or(15, |above| nibble(above, x, 0, z)),
        None => 0,
    }
}

struct Spread<'a> {
    t: &'a LightTables,
    states: crate::Columns<'a>,
    height: i32,
    sky: bool,
    sheets: [Vec<LightLayer>; 9],
    changed: [bool; 9],
    /// Cells to spread, per level.
    buckets: [Vec<[i32; 3]>; 16],
}

/// Chunk of the column `(x, z)`, both from -16 to 31, and cell in it.
fn split([x, y, z]: [i32; 3]) -> (usize, usize, [usize; 3]) {
    let chunk = ((z >> 4) + 1) * 3 + (x >> 4) + 1;
    (chunk as usize, (y >> 4) as usize + 1, [(x & 15) as usize, (y & 15) as usize, (z & 15) as usize])
}

impl Spread<'_> {
    /// State of a cell; `None` outside the chunks that are there.
    fn state(&self, p: [i32; 3]) -> Option<u32> {
        let inside = |v: i32| (-16..W - 16).contains(&v);
        if !inside(p[0]) || !inside(p[2]) || !(0..self.height).contains(&p[1]) {
            return None;
        }
        let blocks = self.states[split(p).0]?;
        blocks.get(((p[1] << 8) | ((p[2] & 15) << 4) | (p[0] & 15)) as usize).copied()
    }

    /// Raises a cell to `level`, to be spread from there.
    fn raise(&mut self, p: [i32; 3], to: u8) {
        let (chunk, sheet, cell) = split(p);
        let sheets = &mut self.sheets[chunk];
        if to <= level(sheets, sheet, cell, self.sky) {
            return;
        }
        if sheets[sheet].is_none() {
            let mut bytes = [0; LIGHT_BYTES];
            if self.sky {
                for i in 0..16 * 256 {
                    let cell = [i & 15, i >> 8, i >> 4 & 15];
                    set_nibble(&mut bytes, cell[0], cell[1], cell[2], level(sheets, sheet, cell, true));
                }
            }
            sheets[sheet] = Some(Arc::new(bytes));
        }
        if let Some(s) = &mut sheets[sheet] {
            set_nibble(Arc::make_mut(s), cell[0], cell[1], cell[2], to);
        }
        self.changed[chunk] = true;
        if to > 1 {
            self.buckets[to as usize].push(p);
        }
    }

    fn block_sources(&mut self, blocks: &[u32]) {
        for (i, &state) in blocks.iter().enumerate() {
            let emission = self.t.emission_of(state);
            if emission > 0 {
                let i = i as i32;
                self.raise([i & 15, i >> 8, i >> 4 & 15], emission);
            }
        }
    }

    fn sky_sources(&mut self) {
        // Lowest cell of each column that the open sky reaches from straight above (`height`: none),
        // 0 where there is no chunk.
        let from = |x: i32, z: i32| {
            let blocks = self.states[split([x, 0, z]).0];
            blocks.map_or(0, |b| sky_source_height(self.t, b, self.height, x & 15, z & 15))
        };
        let from: Vec<i32> = (0..18 * 18).map(|i| from(i % 18 - 1, i / 18 - 1)).collect();
        for (x, z) in (0..256).map(|i| (i & 15, i >> 4)) {
            let i = ((z + 1) * 18 + x + 1) as usize;
            if from[i] == self.height {
                // Nothing open in the column: the sky above the world still enters its top cell.
                let top = [x, self.height - 1, z];
                self.raise(top, sky_from_above(self.t, self.state(top).unwrap_or(0)));
            }
            let beside = from[i - 1].max(from[i + 1]).max(from[i - 18]).max(from[i + 18]);
            for y in from[i]..self.height {
                if let Some(s) = &mut self.sheets[MIDDLE][(y >> 4) as usize + 1] {
                    set_nibble(Arc::make_mut(s), x as usize, (y & 15) as usize, z as usize, 15);
                }
                if y == from[i] || y < beside {
                    self.buckets[15].push([x, y, z]);
                }
            }
        }
    }

    /// The light of the neighbours that enters: all of it, or what they have above the light they
    /// were read with.
    fn enter(&mut self, around: &[Option<Lit>; 9]) {
        // From x, from z, step along the side.
        for (chunk, x, z, dx, dz) in [(1, 0, -1, 1, 0), (3, -1, 0, 0, 1), (5, 16, 0, 0, 1), (7, 0, 16, 1, 0)] {
            let Some(lit) = around[chunk] else { continue };
            let read = lit.read.map(|(sky, block)| if self.sky { sky } else { block });
            for y in 0..self.height {
                let sheet = (y >> 4) as usize + 1;
                for side in 0..16 {
                    let p = [x + side * dx, y, z + side * dz];
                    let cell = split(p).2;
                    let has = level(&self.sheets[chunk], sheet, cell, self.sky);
                    if has > 1 && read.is_none_or(|read| has > level(read, sheet, cell, self.sky)) {
                        self.buckets[has as usize].push(p);
                    }
                }
            }
        }
    }

    fn run(&mut self) {
        for from in (2..16u8).rev() {
            while let Some(p) = self.buckets[from as usize].pop() {
                let (chunk, sheet, cell) = split(p);
                let Some(state) = self.state(p) else { continue };
                if level(&self.sheets[chunk], sheet, cell, self.sky) != from {
                    continue;
                }
                for (dir, s) in STEP.iter().enumerate() {
                    let q = [p[0] + s[0], p[1] + s[1], p[2] + s[2]];
                    let Some(next) = self.state(q) else { continue };
                    if !self.t.occluded(state, next, dir) {
                        self.raise(q, from.saturating_sub(self.t.opacity(next)));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests_ecarts_am3.rs"]
mod tests;
