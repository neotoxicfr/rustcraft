//! The chunks of worlds older than 26.4 on their way back to where they were (`docs/specs/anvil-world.md`):
//! the conversion turns their biomes, one for 4 x 4 x 4 blocks, into those the biome of each block is
//! chosen from, and puts them back before the step that chooses, with a `retrogen` that says which step
//! to run again and where the chunk had come to. That step is run here, as the chunk is read: nothing
//! else of it changes, neither a block, nor its light, nor what waits in it.

use std::sync::{Arc, Mutex, PoisonError};

use hashbrown::HashMap;

use rc_proto::nbt::Nbt;
use rc_world::{Container, SECTION_BIOMES};
use rc_worldgen::biome::SectionBiomes;

use crate::chunk::{self, Height, Skip, Words};
use crate::generation_nbt::{RANK_FEATURES, RANK_TERRAIN, is_below_zero, status_name, status_rank};
use crate::nbtio::{get_mut, int, list, set};
use crate::region::{ReadPlan, Unreadable, local_index};
use crate::world::Dimension;

/// Ranks of the step that is run here and of the one before it.
const RANK_BIOMES: u8 = 4;
/// 4 x 4 x 4 cells of a section.
const SECTION_CELLS: usize = 64;
/// Chunks whose cells are kept for their neighbours (3 KiB each).
const KEPT: usize = 2048;
/// What the game reads where a chunk has no biome.
const DEFAULT_BIOME: &str = "minecraft:plains";

/// Cells of a chunk, from the bottom of the world ((y · 4 + z) · 4 + x), by number of [`Known::names`].
type Cells = Arc<[u16]>;

/// What a dimension needs to run the step: its seed, and the cells of the chunks read last.
#[derive(Default)]
pub(crate) struct BiomeRerun {
    zoom_seed: i64,
    known: Mutex<Known>,
}

#[derive(Default)]
struct Known {
    names: Vec<String>,
    numbers: HashMap<String, u16>,
    chunks: HashMap<(i32, i32), Cells>,
}

impl Known {
    /// `None`: more names than a chunk of any world has.
    fn number(&mut self, name: &str) -> Option<u16> {
        if let Some(&n) = self.numbers.get(name) {
            return Some(n);
        }
        let n = u16::try_from(self.names.len()).ok()?;
        self.names.push(name.to_owned());
        self.numbers.insert(name.to_owned(), n);
        Some(n)
    }
}

impl BiomeRerun {
    pub(crate) fn new(seed: i64) -> Self {
        BiomeRerun { zoom_seed: rc_worldgen::rng::biome_zoom_seed(seed), known: Mutex::default() }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn keep(&self, at: (i32, i32), cells: &Cells) {
        let mut known = self.known();
        if known.chunks.len() >= KEPT {
            known.chunks.clear();
        }
        known.chunks.insert(at, cells.clone());
    }

    /// The cells of a chunk at the current data version, and whether it still has its own: past the
    /// step, a cell is the biome of its lowest corner. `None`: the chunk has no biomes yet.
    fn cells(&self, root: &mut Nbt, h: Height) -> Result<Option<(Cells, bool)>, String> {
        let below_zero = is_below_zero(root);
        let rank = root.get("status").and_then(Nbt::as_str).and_then(status_rank).unwrap_or(0);
        if rank < RANK_BIOMES - 1 && !below_zero {
            return Ok(None);
        }
        let known = &mut *self.known();
        let mut number = |name: &str| known.number(name).ok_or("too many biomes");
        let default = number(DEFAULT_BIOME)?;
        let mut cells = vec![default; h.sections * SECTION_CELLS];
        let mut read = vec![false; h.sections];
        let own = list(root.get("sections")).iter().any(|s| s.get("noise_biomes").is_some());
        let (field, entries) = if own { ("noise_biomes", SECTION_CELLS) } else { ("biomes", SECTION_BIOMES) };
        if let Some(Nbt::List(sections)) = get_mut(root, "sections") {
            for s in sections {
                let Some(i) = int(s, "Y").and_then(|y| usize::try_from(y - i64::from(h.min_section())).ok()) else { continue };
                let container = get_mut(s, field);
                if i >= h.sections || container.is_none() {
                    continue;
                }
                let resolve = |e: &Nbt| e.as_str().and_then(|name| number(name).ok()).map(u32::from);
                let container = chunk::read_disk_container(
                    container,
                    entries,
                    false,
                    u32::from(default),
                    resolve,
                    &mut false,
                    Words::Copied,
                )?;
                for (cell, to) in cells[i * SECTION_CELLS..][..SECTION_CELLS].iter_mut().enumerate() {
                    let corner = (cell & 3) << 2 | (cell >> 2 & 3) << 6 | (cell >> 4) << 10;
                    *to = container.get(if own { cell } else { corner }) as u16;
                }
                read[i] = true;
            }
        }
        // The part under y = 0 of a chunk that never had one: the biomes of its columns at y = 0.
        if below_zero && let Ok(zero) = usize::try_from(-h.min_section()) && zero < h.sections {
            let bottom: [u16; 16] = std::array::from_fn(|i| cells[zero * SECTION_CELLS + i]);
            for i in (0..zero).filter(|&i| !read[i]) {
                for (cell, to) in cells[i * SECTION_CELLS..][..SECTION_CELLS].iter_mut().enumerate() {
                    *to = bottom[cell & 15];
                }
            }
        }
        Ok(Some((cells.into(), own)))
    }
}

/// Where a chunk goes once the step is run.
struct Resumed {
    rank: u8,
    /// It is as far as its old version had taken it.
    done: bool,
}

/// `None`: the step is not to be run on this chunk.
fn resumed(root: &Nbt) -> Option<Resumed> {
    let rank_of = |v: &Nbt| v.as_str().and_then(status_rank);
    if rank_of(root.get("status")?)? != RANK_BIOMES - 1 {
        return None;
    }
    let retrogen = root.get("retrogen")?;
    let target = rank_of(retrogen.get("target_status")?)?;
    let again: Vec<u8> = list(retrogen.get("statuses_to_rerun")).iter().filter_map(rank_of).collect();
    if target < RANK_BIOMES || !again.contains(&RANK_BIOMES) {
        return None;
    }
    // Only the chunks from before 1.18 have more to be made: up to the next step to run again.
    let below_zero = is_below_zero(root);
    let rank = (RANK_BIOMES..target).find(|rank| below_zero && again.contains(&(rank + 1))).unwrap_or(target);
    // Under its terrain, the part below y = 0 is made with the biomes of the cells.
    (!below_zero || rank >= RANK_TERRAIN).then_some(Resumed { rank, done: rank == target })
}

impl Dimension {
    /// Brings chunk `at`, read from the disk of this dimension, to the current data version
    /// ([`chunk::upgrade`]) and to the step its old version had taken it to. True: it is to be written
    /// back.
    pub(crate) fn upgrade_chunk(&self, at: (i32, i32), root: &mut Nbt) -> Result<bool, Skip> {
        let converted = chunk::upgrade(root, &self.name, self.generator.as_deref())?;
        let Some(resumed) = resumed(root) else { return Ok(converted) };
        let rerun = &*self.biome_rerun;
        let h = self.height;
        let (cells, own) = rerun
            .cells(root, h)
            .map_err(|e| Skip::Corrupt(format!("biomes: {e}")))?
            .ok_or_else(|| Skip::Corrupt("no biomes".into()))?;
        if own {
            rerun.keep(at, &cells);
        }
        let mut around: [Cells; 9] = std::array::from_fn(|_| cells.clone());
        for (i, around) in around.iter_mut().enumerate() {
            let (dx, dz) = (i as i32 % 3 - 1, i as i32 / 3 - 1);
            if (dx, dz) != (0, 0) {
                let read = self.cells_at((at.0 + dx, at.1 + dz)).map_err(Skip::BesideUnread)?;
                *around = read.unwrap_or_else(|| beside(&cells, (dx, dz)));
            }
        }
        let around = std::array::from_fn(|i| &around[i][..]);
        let of_blocks =
            rc_worldgen::biome::block_biomes(rerun.zoom_seed, at, h.min_y >> 2, h.sections as i32 * 4, around);
        self.write_biomes(root, &of_blocks, resumed.rank < RANK_FEATURES);
        set(root, "status", Nbt::String(status_name(resumed.rank)));
        if resumed.done {
            crate::nbtio::remove(root, "retrogen");
        }
        Ok(true)
    }

    /// Writes the biomes of the blocks into the sections; the cells stay while the generation still
    /// reads them (`keep_cells`).
    fn write_biomes(&self, root: &mut Nbt, of_blocks: &[SectionBiomes], keep_cells: bool) {
        let mut containers: Vec<Option<Nbt>> = {
            let known = self.biome_rerun.known();
            let encode = |b: &SectionBiomes| {
                let container = match b {
                    SectionBiomes::One(b) => Container::Single(u32::from(*b)),
                    SectionBiomes::Each(all) => {
                        let values: Vec<u32> = all.iter().map(|&b| u32::from(b)).collect();
                        Container::pack(&values, 1, 8, 16)
                    }
                };
                let name = |b: u32| Nbt::String(known.names[b as usize].clone());
                Some(chunk::encode_container(&container, SECTION_BIOMES, false, name))
            };
            of_blocks.iter().map(encode).collect()
        };
        if !matches!(root.get("sections"), Some(Nbt::List(_))) {
            set(root, "sections", Nbt::List(Vec::new()));
        }
        let Some(Nbt::List(sections)) = get_mut(root, "sections") else { return };
        let min = i64::from(self.height.min_section());
        for s in sections.iter_mut() {
            if !keep_cells {
                crate::nbtio::remove(s, "noise_biomes");
            }
            let i = int(s, "Y").and_then(|y| usize::try_from(y - min).ok());
            if let Some(container) = i.and_then(|i| containers.get_mut(i)?.take()) {
                set(s, "biomes", container);
            }
        }
        // Heights the file says nothing of.
        for (i, container) in containers.into_iter().enumerate() {
            if let Some(container) = container {
                let y = Nbt::Byte((min + i as i64) as i8);
                sections.push(Nbt::Compound(vec![("Y".into(), y), ("biomes".into(), container)]));
            }
        }
    }

    /// The cells of a neighbour, as the disk has it: `None` if it has none, or none that can ever be read.
    /// An error when the disk failed: what is made here is saved, so a neighbour that is only late must
    /// not be taken for one that is not there.
    fn cells_at(&self, (x, z): (i32, i32)) -> Result<Option<Cells>, Unreadable> {
        let rerun = &*self.biome_rerun;
        if let Some(cells) = rerun.known().chunks.get(&(x, z)) {
            return Ok(Some(cells.clone()));
        }
        let path = self.region_path("region", (x, z));
        let read = self.region_files.get(&path).and_then(|file| match file {
            Some(file) => file.read_then(local_index(x, z), x, z, ReadPlan::from_switches(), crate::nbtio::parse_root),
            None => Ok(None),
        });
        let root = match read {
            Ok(root) => root,
            Err(why) if why.may_pass() => {
                // Kept open on a drive that went away, it would stay dead once the drive is back.
                self.region_files.forget(&path);
                return Err(why);
            }
            Err(_) => None,
        };
        let Some(Ok(mut root)) = root else { return Ok(None) };
        if chunk::upgrade(&mut root, &self.name, self.generator.as_deref()).is_err() {
            return Ok(None);
        }
        let Ok(Some((cells, own))) = rerun.cells(&mut root, self.height) else { return Ok(None) };
        // Those of a chunk past the step may still change.
        if own {
            rerun.keep((x, z), &cells);
        }
        Ok(Some(cells))
    }
}

/// The cells taken for a neighbour the world does not have, on the side (`dx`, `dz`) of `cells`: those
/// of the edge go on. The game makes them there and then; around an old chunk its overworld bends new
/// biomes into the old ones, which gives these, and nothing further than 4 blocks inside reads them.
fn beside(cells: &[u16], (dx, dz): (i32, i32)) -> Cells {
    let edge = |i: usize, d: i32| match d {
        0 => i,
        -1 => 0,
        _ => 3,
    };
    (0..cells.len()).map(|i| cells[i & !15 | edge(i >> 2 & 3, dz) << 2 | edge(i & 3, dx)]).collect()
}

#[cfg(test)]
#[path = "biome_rerun_tests.rs"]
mod tests;
