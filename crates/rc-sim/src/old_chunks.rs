//! Chunks made by an older version around what the generation thread makes (spec
//! `docs/specs/generation-terrain.md` § 11): found on the disk, read with the blocks the players
//! left there, and kept as the few columns the new terrain blends into. The chunks of this version
//! are looked at too, in every dimension, for the structure starts they recorded: the generator
//! does not draw those of a chunk that is on the disk.
//!
//! A position is looked at once: a chunk of this version never becomes an old one. A world without
//! old chunks costs one search in the bytes of each saved chunk near the ones being made, the
//! reading of those that hold structure starts or where the seed may place one, and its chunks are made by the ordinary generator.

use std::sync::Arc;

use hashbrown::HashMap;
use rayon::prelude::*;

use rc_proto::nbt::Nbt;
use rc_worldgen::blend::{AROUND, EdgeBlocks, NewSides, OldChunk, OldStage, OldTerrain, REACH_CHUNKS};
use rc_worldgen::chunkgen::{OldNeighbour, OldSurroundings};
use rc_worldgen::decor_region::DecoChunk;
use rc_worldgen::structure::DrawnStarts;
use rc_worldgen::terrain::BiomeCache;

use super::{Out, Slot, Stage, Worker};
use crate::chunk::Skip;
use crate::generation_nbt::{RANK_FEATURES, RANK_FULL, RANK_TERRAIN, is_below_zero, status_rank};

/// Old chunks that count for a new one: its surface reads the biomes of its neighbours, which the
/// old chunks in reach of them bend.
pub(super) const COUNTED: i32 = REACH_CHUNKS + 1;
/// Chunks looked at: an old one is described by the sides where its neighbours are new.
const LOOKED_AT: i32 = COUNTED + 1;
/// Old chunks kept described (about 7 KiB each), read again beyond that.
const KEPT: usize = 4096;

/// An old chunk and the heights of its 16 edge columns (the largest float: not read yet).
pub(crate) type OldHeights = ((i32, i32), [f32; 16]);

/// Set of chunks, one bit each, by region.
#[derive(Default)]
struct ChunkSet(HashMap<(i32, i32), [u32; 32]>);

impl ChunkSet {
    /// The rows of the square of chunks around `p`: region, row, bits.
    fn rows((x, z): (i32, i32), reach: i32) -> impl Iterator<Item = ((i32, i32), usize, u32)> {
        (z - reach..=z + reach).flat_map(move |z| {
            ((x - reach) >> 5..=(x + reach) >> 5).map(move |rx| {
                let (from, to) = ((x - reach).max(rx << 5) & 31, (x + reach).min((rx << 5) + 31) & 31);
                ((rx, z >> 5), (z & 31) as usize, (u32::MAX >> (31 - (to - from))) << from)
            })
        })
    }

    fn insert_around(&mut self, p: (i32, i32), reach: i32) {
        for (region, row, bits) in Self::rows(p, reach) {
            self.0.entry(region).or_insert([0; 32])[row] |= bits;
        }
    }

    fn holds_around(&self, p: (i32, i32), reach: i32) -> bool {
        Self::rows(p, reach).all(|(region, row, bits)| self.0.get(&region).is_some_and(|r| r[row] & bits == bits))
    }

    fn contains(&self, p: (i32, i32)) -> bool {
        self.holds_around(p, 0)
    }

    fn iter(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.0.iter().flat_map(|(&(rx, rz), rows)| {
            (0..1024).filter(|i| rows[i / 32] >> (i % 32) & 1 != 0).map(move |i| {
                ((rx << 5) + (i % 32) as i32, (rz << 5) + (i / 32) as i32)
            })
        })
    }
}

/// The old chunks met by a generation thread.
pub(super) struct OldChunks {
    blocks: EdgeBlocks,
    /// Looked at: nothing saved there, or made by this version (the generator knows its starts).
    new: ChunkSet,
    old: HashMap<(i32, i32), Old>,
}

struct Old {
    /// Its terrain is old: its neighbours do not count it as a new side.
    terrain: bool,
    /// Described once all its neighbours are known.
    seen: Option<Arc<OldNeighbour>>,
}

/// An old chunk just read.
struct Found {
    /// `None`: the thread holds it.
    chunk: Option<Box<DecoChunk>>,
    terrain: Option<OldTerrain>,
    /// Those it was left with before its terrain was made.
    biomes: Option<Vec<u16>>,
    stage: OldStage,
    without_band: bool,
}

/// `None`: `chunk` is not an old one.
fn describe(chunk: &DecoChunk, stage: OldStage, without_band: bool) -> Option<Found> {
    let kept = |key: &str| chunk.keep.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    let terrain = kept("blending_data").and_then(OldTerrain::read);
    if terrain.is_none() && chunk.retro.is_none() {
        return None;
    }
    Some(Found { chunk: None, terrain, biomes: None, stage, without_band })
}

impl OldChunks {
    pub(super) fn new(blocks: &rc_worldgen::decor_blocks::Blocks) -> Self {
        OldChunks { blocks: EdgeBlocks::new(blocks), new: ChunkSet::default(), old: HashMap::new() }
    }

    /// The old chunk at `p`, `None` for a chunk of this version.
    pub(super) fn at(&self, p: (i32, i32)) -> Option<Arc<OldNeighbour>> {
        self.old.get(&p)?.seen.clone()
    }

    /// Does the chunk `p` depend on an old one?
    pub(super) fn near(&self, p: (i32, i32)) -> bool {
        !self.new.holds_around(p, COUNTED)
    }

    /// Too many are held: they are read again when they count again.
    fn forget(&mut self) {
        self.old.clear();
    }

    fn new_sides(&self, (x, z): (i32, i32)) -> NewSides {
        let is_new = |&(dx, dz): &(i32, i32)| self.old.get(&(x + dx, z + dz)).is_none_or(|o| !o.terrain);
        AROUND.iter().enumerate().filter(|(_, d)| is_new(d)).fold(0, |sides, (i, _)| sides | 1 << i)
    }
}

impl Worker {
    /// Finds the old chunks that count for the chunks `list`, about to be made, and tells the
    /// generator which structures they hold. `without_band`: the thread holds these, their part
    /// below 0 still to be made.
    pub(super) fn look_for_old_chunks(&mut self, list: &[(i32, i32)], without_band: &[(i32, i32)]) {
        let Some(mut old) = self.old_chunks.take() else { return };
        let heights = self.look_around(&mut old, list, without_band);
        self.old_chunks = Some(old);
        if heights.is_empty() {
            return;
        }
        // Those the thread holds and will hand over, then those the server holds.
        for (p, heights) in &heights {
            let data = self.map.get_mut(p).and_then(|s| s.c.keep.iter_mut().find(|(k, _)| k == "blending_data"));
            if let Some((_, data)) = data {
                set_heights(data, heights);
            }
        }
        let _ = self.out.send(Out::OldHeights(heights));
    }

    /// Returns the heights read on the edges of the chunks described.
    fn look_around(&self, old: &mut OldChunks, list: &[(i32, i32)], without_band: &[(i32, i32)]) -> Vec<OldHeights> {
        if old.old.len() > KEPT {
            old.forget();
        }
        let (mut looked_at, mut counted) = (ChunkSet::default(), ChunkSet::default());
        for &p in list.iter().filter(|&&p| !old.new.holds_around(p, LOOKED_AT)) {
            looked_at.insert_around(p, LOOKED_AT);
            counted.insert_around(p, COUNTED);
        }
        let unknown: Vec<(i32, i32)> =
            looked_at.iter().filter(|&p| !old.new.contains(p) && !old.old.contains_key(&p)).collect();
        let mut found: HashMap<(i32, i32), Found> = HashMap::new();
        for (p, read) in self.read_old_chunks(&unknown, without_band) {
            match read {
                Some(f) => {
                    old.old.insert(p, Old { terrain: f.terrain.is_some(), seen: None });
                    found.insert(p, f);
                }
                None => old.new.insert_around(p, 0),
            }
        }
        let described = |p: &(i32, i32)| old.old.get(p).is_none_or(|o| o.seen.is_some());
        let wanted: Vec<(i32, i32)> = counted.iter().filter(|p| !described(p)).collect();
        let again: Vec<(i32, i32)> = wanted.iter().copied().filter(|p| !found.contains_key(p)).collect();
        found.extend(self.read_old_chunks(&again, without_band).into_iter().filter_map(|(p, f)| Some((p, f?))));
        let b = &self.dg.blocks;
        let seen: Vec<((i32, i32), OldNeighbour)> = wanted
            .par_iter()
            .filter_map(|&p| {
                let f = found.get(&p)?;
                if let Some(biomes) = f.biomes.clone() {
                    return Some((p, OldNeighbour { edges: None, biomes, without_band: false }));
                }
                let c = match &f.chunk {
                    Some(c) => c,
                    None => &self.map.get(&p)?.c,
                };
                let edges = f.terrain.clone().map(|terrain| {
                    Arc::new(OldChunk::read(terrain, c, old.new_sides(p), f.stage, b, &old.blocks))
                });
                Some((p, OldNeighbour { edges, biomes: c.biomes.to_vec(), without_band: f.without_band }))
            })
            .collect();
        let mut heights = Vec::new();
        for (p, neighbour) in seen {
            heights.extend(neighbour.edges.as_ref().and_then(|e| e.heights()).map(|h| (p, h)));
            if let Some(o) = old.old.get_mut(&p) {
                o.seen = Some(Arc::new(neighbour));
            }
        }
        heights
    }

    /// Reads the chunks `list`: `None` for one that is not old. Those the disk may give later are
    /// left out. The generator is told the structure starts of those that are on the disk.
    fn read_old_chunks(&self, list: &[(i32, i32)], without_band: &[(i32, i32)]) -> Vec<((i32, i32), Option<Found>)> {
        let held = |p: &(i32, i32)| {
            let s: &Slot = self.map.get(p)?;
            let stage = match s.stage {
                Stage::Terrain => OldStage::Undecorated,
                Stage::Decorated => OldStage::Decorated,
                Stage::Full => OldStage::Full,
            };
            let found = describe(&s.c, stage, without_band.contains(p))?;
            let drawn = if s.c.retro.is_some() { DrawnStarts::BelowZero } else { DrawnStarts::Nothing };
            self.dg.limit_starts(*p, s.c.structures.as_ref(), drawn);
            Some((*p, Some(found)))
        };
        let mut read: Vec<_> = list.iter().filter_map(held).collect();
        let on_disk: Vec<(i32, i32)> = list.iter().copied().filter(|p| !read.iter().any(|(q, _)| q == p)).collect();
        if on_disk.is_empty() {
            return read;
        }
        let conv = self.conv();
        let convert = |p: (i32, i32), mut root: Nbt| {
            let newer = super::of_a_newer_version(&root);
            // Damaged: made again as if it had never been saved, its structures drawn again too.
            if !newer && !crate::chunk::sections_are_readable(&mut root, self.height) {
                return None;
            }
            let rank = status_rank(root.get("status")?.as_str()?);
            let band = is_below_zero(&root);
            let drawn = if band {
                DrawnStarts::BelowZero
            } else if rank == Some(0) || rank.is_none() && !newer {
                DrawnStarts::All
            } else {
                DrawnStarts::Nothing
            };
            self.dg.limit_starts(p, root.get("structures"), drawn);
            if !band && root.get("blending_data").is_none() {
                // Without terrain it still keeps its biomes, those of another noise in an older version.
                let biomes = Some(conv.biomes_before_terrain(&root)?);
                return Some(Found { chunk: None, terrain: None, biomes, stage: OldStage::Undecorated, without_band: false });
            }
            let (mut c, rank, _) = conv.from_nbt(&root).filter(|(c, _, _)| (c.cx, c.cz) == p)?;
            let stage = match rank {
                RANK_FULL.. => OldStage::Full,
                RANK_FEATURES.. => OldStage::Decorated,
                _ => OldStage::Undecorated,
            };
            let mut found = describe(&c, stage, c.retro.is_some() && rank < RANK_TERRAIN)?;
            self.server_changes_not_on_disk(p, &mut c.blocks);
            found.chunk = Some(Box::new(c));
            Some(found)
        };
        // Without any start, a chunk only matters where the seed may place one.
        let wanted = |p| self.dg.may_start_a_structure(p);
        read.par_extend(self.dim.read_maybe_old(&on_disk, wanted).into_par_iter().filter_map(|(p, raw)| match raw {
            Ok(None) => Some((p, None)),
            Ok(Some(mut root)) => match self.dim.upgrade_chunk(p, &mut root) {
                Ok(_) => Some((p, convert(p, root))),
                Err(Skip::BesideUnread(_)) => None,
                Err(_) => Some((p, None)),
            },
            Err(why) => (!why.may_pass()).then_some((p, None)),
        }));
        read
    }

    /// The biomes the chunks `list` and their neighbours really have, those of the source being in
    /// `self.biomes`.
    pub(super) fn biomes_near_old(&self, list: &[(i32, i32)]) -> BiomeCache {
        let mut near = BiomeCache::default();
        if let Some(old) = self.old_chunks.as_ref().filter(|_| !list.is_empty()) {
            self.dg.prepare_biomes_near_old(&mut near, &self.biomes, list, &|p| old.at(p));
        }
        near
    }

    /// Makes the missing parts of the old chunks `list`, just read
    /// ([`rc_worldgen::chunkgen::DimGen::retro_terrain`]).
    pub(super) fn complete_old_chunks(&mut self, list: &[(i32, i32)]) {
        if list.is_empty() {
            return;
        }
        self.look_for_old_chunks(list, list);
        self.dg.prepare_biomes(&mut self.biomes, list);
        let near = self.biomes_near_old(list);
        let look = |p: (i32, i32)| self.old_chunks.as_ref().and_then(|old| old.at(p));
        let made: Vec<Option<DecoChunk>> = list
            .par_iter()
            .map(|p| {
                // Nothing known of the chunk itself (a dimension that keeps no old terrain): made as
                // if it was alone.
                let around = look(*p).map(|_| OldSurroundings { old: &look, biomes: &near });
                self.dg.retro_terrain(&self.map.get(p)?.c, around)
            })
            .collect();
        for (p, made) in list.iter().zip(made) {
            if let (Some(c), Some(s)) = (made, self.map.get_mut(p)) {
                *s.c = c;
            }
        }
    }
}

/// The heights the blending read on the edges of old chunk `c`, written into it without marking it
/// to save, as the game does: they leave with its next save, and a later session blends into the
/// same relief whatever was built there since.
pub(crate) fn write_old_heights(c: &mut crate::chunk::Chunk, heights: &[f32; 16]) {
    if let Some(data) = crate::nbtio::get_mut(&mut c.root, "blending_data") {
        set_heights(data, heights);
    }
}

fn set_heights(old_terrain: &mut Nbt, heights: &[f32; 16]) {
    crate::nbtio::set(old_terrain, "heights", Nbt::List(heights.iter().map(|&h| Nbt::Float(h)).collect()));
}

#[cfg(test)]
#[path = "old_chunks_tests.rs"]
mod tests;
