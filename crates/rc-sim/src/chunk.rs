//! Block chunk (`anvil-world.md` § 4): disk NBT → palettized sections with global
//! identifiers, light, height maps, block entities. The compound read is kept for
//! rewriting (unknown keys copied as they are, § 7), less what memory holds (`chunk_disk`).

use std::sync::Arc;

use rc_data::VersionData;
use rc_proto::nbt::Nbt;
use rc_world::{Container, LIGHT_BYTES, LightLayer, SECTION_BIOMES, SECTION_BLOCKS, Section, longs_for};

use crate::chunk_disk::{self, DiskKeeping, DiskSection, KeptLight, SectionForm, SectionWrite};
use crate::nbtio::{int, list};
use crate::states::States;

/// Data version of 26.3.
pub const DATA_VERSION: i32 = 5023;

/// Height maps: disk name ↔ network identifier.
pub const HEIGHTMAPS: [(&str, i32); 6] = [
    ("WORLD_SURFACE_WG", 0),
    ("WORLD_SURFACE", 1),
    ("OCEAN_FLOOR_WG", 2),
    ("OCEAN_FLOOR", 3),
    ("MOTION_BLOCKING", 4),
    ("MOTION_BLOCKING_NO_LEAVES", 5),
];

// Rule bits and live maps: shared with the client (`rc_world::heightmap`).
pub use rc_world::heightmap::{HM_MATERIAL_MOTION, HM_MOTION, HM_MOTION_NO_LEAVES, HM_NOT_AIR};
use rc_world::heightmap::LIVE_HEIGHTMAPS;

/// Per-state rules from the resolved block tags (sorted block identifiers).
pub fn heightmap_rules(data: &VersionData, block_tags: &hashbrown::HashMap<String, Vec<u32>>) -> Vec<u8> {
    let tag = |n: &str| block_tags.get(n).map(Vec::as_slice).unwrap_or(&[]);
    let (motion, motion_nl) =
        (tag("minecraft:blocks_motion_in_heightmap"), tag("minecraft:blocks_motion_in_heightmap_no_leaves"));
    let air: Vec<u16> = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .iter()
        .filter_map(|n| data.blocks.iter().position(|b| b.name == *n).map(|i| i as u16))
        .collect();
    data.states
        .iter()
        .map(|s| {
            let fluid = data.fluids.get(s.fluid as usize).is_some_and(|f| f != "minecraft:empty");
            let b = u32::from(s.block);
            let mut r = 0;
            if !air.contains(&s.block) {
                r |= HM_NOT_AIR;
            }
            if motion.binary_search(&b).is_ok() {
                r |= HM_MATERIAL_MOTION | HM_MOTION;
            }
            if fluid {
                r |= HM_MOTION | HM_MOTION_NO_LEAVES;
            }
            if motion_nl.binary_search(&b).is_ok() {
                r |= HM_MOTION_NO_LEAVES;
            }
            r
        })
        .collect()
}

/// Width of a height map value (ceiling of log2(height + 1)).
fn heightmap_bits(h: Height) -> usize {
    let n = h.sections as u32 * 16;
    (32 - n.leading_zeros()) as usize
}

fn heightmap_longs(h: Height) -> usize {
    let bits = heightmap_bits(h);
    256usize.div_ceil(64 / bits)
}

use rc_world::heightmap::{get as hm_get, set as hm_set};

/// Height of a dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Height {
    pub min_y: i32,
    pub sections: usize,
}

impl Height {
    pub fn min_section(&self) -> i32 {
        self.min_y >> 4
    }

    /// Bottom and number of blocks, as the generators take them.
    pub(crate) fn bottom_and_blocks(&self) -> (i32, i32) {
        (self.min_y, self.sections as i32 * 16)
    }
}

#[derive(Debug, Clone)]
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    pub sections: Vec<Section>,
    /// `sections + 2` positions (one below the world, one above).
    pub sky: Vec<LightLayer>,
    pub block: Vec<LightLayer>,
    pub light_on: bool,
    /// Its light is the one it was saved with: it does not enter a neighbour saved without light
    /// (`relight_on_load.rs`).
    pub light_read: bool,
    /// With `light_read`: what is left of the light as read, once a neighbour has brightened it or a
    /// block changed next to a chunk still to be lit.
    pub light_before: Option<Box<rc_light::LightSheets>>,
    /// Network identifier and longs (disk format = network format).
    pub heightmaps: Vec<(i32, Box<[i64]>)>,
    pub block_entities: Vec<Nbt>,
    /// Inhabited time (`InhabitedTime`): +1 per tick as long as the chunk is within a player's
    /// spawn range; feeds the local difficulty.
    pub inhabited_time: i64,
    /// Compound read (then last written), kept for rewriting. With `disk_sections`, its
    /// `sections`, `block_entities` and complete `Heightmaps` are left empty: memory holds them.
    pub root: Nbt,
    /// Per light index (`sections + 2`), what the save rewrites of each section besides memory.
    /// Empty: the sections stay in `root` (`RUSTCRAFT_OPT_SLIM_DISK_COMPOUND=0`).
    pub disk_sections: Vec<DiskSection>,
    /// An unknown identifier was replaced: this chunk is never rewritten.
    pub lossy: bool,
    /// Sections whose blocks changed since the read (re-encoded on write).
    pub changed: Vec<bool>,
    /// Sections whose biomes changed since the read (`/fillbiome`; re-encoded on write).
    pub biomes_changed: Vec<bool>,
    /// Modified since the last save.
    pub dirty: bool,
}

/// Why a present chunk is not loaded (what becomes of it: `Load::is_made_again`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// Status other than `full` (unfinished generation).
    NotFull(String),
    OldVersion(i64),
    Corrupt(String),
}

impl std::fmt::Display for Skip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Skip::NotFull(s) => write!(f, "status '{s}'"),
            Skip::OldVersion(v) => write!(f, "data version {v}"),
            Skip::Corrupt(e) => write!(f, "corrupt: {e}"),
        }
    }
}

fn bits_for(n: usize) -> u8 {
    (usize::BITS - (n.max(1) - 1).leading_zeros()) as u8
}

/// A disk container (§ 4.3) with its palette resolved to global identifiers, before its indices
/// are checked.
enum DiskContainer {
    Single(u32),
    Packed { ids: Box<[u32]>, bits: u8, data: Box<[u64]> },
}

/// Width of a disk container's packed indices for a palette of `entries` (§ 4.3): at least 4 bits
/// for blocks.
pub(crate) fn disk_bits(entries: usize, blocks: bool) -> u8 {
    let k = bits_for(entries);
    if blocks && k <= 4 { 4 } else { k }
}

/// How a container's packed words reach memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Words {
    /// Copied: the compound keeps them.
    Copied,
    /// Moved out of the compound, [`chunk_disk::moved_words`] left in their place (the compound is
    /// not kept whole).
    Moved,
}

/// Palette resolved and `data` read and sized. `lossy`: an unknown entry was replaced by `fallback`.
fn read_container(
    c: Option<&mut Nbt>,
    entries: usize,
    blocks: bool,
    fallback: u32,
    mut resolve: impl FnMut(&Nbt) -> Option<u32>,
    lossy: &mut bool,
    words: Words,
) -> Result<DiskContainer, String> {
    let Some(c) = c else { return Ok(DiskContainer::Single(fallback)) };
    let palette = list(c.get("palette"));
    if palette.is_empty() {
        return Err("empty palette".into());
    }
    let ids: Box<[u32]> = palette
        .iter()
        .map(|e| {
            resolve(e).unwrap_or_else(|| {
                *lossy = true;
                fallback
            })
        })
        .collect();
    if ids.len() == 1 {
        return Ok(DiskContainer::Single(ids[0]));
    }
    let bits = disk_bits(ids.len(), blocks);
    let data: Box<[u64]> = match (crate::nbtio::get_mut(c, "data"), words) {
        (Some(slot @ Nbt::LongArray(_)), Words::Moved) => {
            let Nbt::LongArray(d) = std::mem::replace(slot, chunk_disk::moved_words()) else { unreachable!() };
            // Same size and alignment: the words are reinterpreted in their own allocation.
            d.into_iter().map(|v| v as u64).collect()
        }
        (Some(Nbt::LongArray(d)), Words::Copied) => d.iter().map(|&v| v as u64).collect(),
        _ => return Err("data missing".into()),
    };
    if data.len() != longs_for(entries, bits) {
        return Err(format!("{} longs for {bits} bits", data.len()));
    }
    Ok(DiskContainer::Packed { ids, bits, data })
}

/// Calls `visit` with each of the first `entries` packed indices, stopping at its first error.
fn for_each_index(
    data: &[u64],
    entries: usize,
    bits: u8,
    mut visit: impl FnMut(usize) -> Result<(), String>,
) -> Result<(), String> {
    let (vpl, mask) = (64 / bits as usize, (1u64 << bits) - 1);
    for (w, word) in data.iter().enumerate() {
        for j in 0..vpl.min(entries - (w * vpl).min(entries)) {
            visit(((word >> (j * bits as usize)) & mask) as usize)?;
        }
    }
    Ok(())
}

fn outside_palette() -> String {
    "index outside the palette".into()
}

/// Disk container (§ 4.3) → memory container with global identifiers. `lossy`: an unknown
/// entry was replaced by `fallback`.
pub(crate) fn read_disk_container(
    c: Option<&mut Nbt>,
    entries: usize,
    blocks: bool,
    fallback: u32,
    resolve: impl FnMut(&Nbt) -> Option<u32>,
    lossy: &mut bool,
    words: Words,
) -> Result<Container, String> {
    match read_container(c, entries, blocks, fallback, resolve, lossy, words)? {
        DiskContainer::Single(v) => Ok(Container::Single(v)),
        DiskContainer::Packed { ids, bits, data } => {
            // Indices outside the palette: corrupt.
            let n = ids.len();
            for_each_index(&data, entries, bits, |i| if i >= n { Err(outside_palette()) } else { Ok(()) })?;
            Container::packed(entries, bits, Some(ids), data).ok_or_else(|| "container".into())
        }
    }
}

/// Block container of a section and its number of non-empty blocks, the indices checked and
/// counted in the same walk (`RUSTCRAFT_OPT_SECTION_ONE_PASS_COUNT`) instead of a check, then an
/// unpacking of the 4,096 states and a lookup of each.
pub(crate) fn block_container_counted(
    c: Option<&mut Nbt>,
    fallback: u32,
    resolve: impl FnMut(&Nbt) -> Option<u32>,
    lossy: &mut bool,
    states: &States,
    words: Words,
) -> Result<(Container, i16), String> {
    match read_container(c, SECTION_BLOCKS, true, fallback, resolve, lossy, words)? {
        DiskContainer::Single(v) => {
            let c = Container::Single(v);
            let n = count_non_empty(&c, states);
            Ok((c, n))
        }
        DiskContainer::Packed { ids, bits, data } => {
            let n = check_and_count(&data, bits, &ids, states)?;
            Ok((Container::packed(SECTION_BLOCKS, bits, Some(ids), data).ok_or_else(|| "container".to_owned())?, n))
        }
    }
}

/// Checks that every packed index points into the palette while counting the non-empty blocks.
/// No walk at all when no index can fall outside (palette of `2^bits` entries) and the palette is
/// all air or has none.
fn check_and_count(data: &[u64], bits: u8, ids: &[u32], states: &States) -> Result<i16, String> {
    let air_entries = ids.iter().filter(|&&s| states.is_air(s)).count();
    let every_index_valid = ids.len() == 1usize << bits;
    if every_index_valid && air_entries == 0 {
        return Ok(SECTION_BLOCKS as i16);
    }
    if every_index_valid && air_entries == ids.len() {
        return Ok(0);
    }
    // 1 per palette entry that is not air: the count is a sum of table reads.
    let mut small = [0u8; 256];
    let mut large = Vec::new();
    let solid: &mut [u8] = if ids.len() <= small.len() {
        &mut small[..ids.len()]
    } else {
        large.resize(ids.len(), 0);
        &mut large
    };
    for (flag, &s) in solid.iter_mut().zip(ids) {
        *flag = u8::from(!states.is_air(s));
    }
    let mut count = 0i16;
    for_each_index(data, SECTION_BLOCKS, bits, |i| {
        count += i16::from(*solid.get(i).ok_or_else(outside_palette)?);
        Ok(())
    })?;
    Ok(count)
}

/// `RUSTCRAFT_OPT_SECTION_ONE_PASS_COUNT=0`: old block read (check, then a separate count).
fn section_one_pass_count() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_SECTION_ONE_PASS_COUNT")
}

fn read_light_layer(v: Option<&Nbt>) -> Result<LightLayer, String> {
    read_light_layer_with(v, rc_light::uniform_light_interned(), light_read_in_one_copy())
}

/// `RUSTCRAFT_OPT_READ_WITHOUT_COPIES=0`: a saved light layer copied twice (into a stack array,
/// then into its heap sheet) instead of once.
fn light_read_in_one_copy() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_READ_WITHOUT_COPIES")
}

/// [`read_light_layer`] with the switches given: an all-0 or all-15 saved layer (sky under the
/// terrain) becomes the shared one instead of its own 2 KB.
pub(crate) fn read_light_layer_with(v: Option<&Nbt>, intern_uniform: bool, one_copy: bool) -> Result<LightLayer, String> {
    let bytes: &[u8; LIGHT_BYTES] = match v {
        None => return Ok(None),
        Some(Nbt::ByteArray(b)) => b.as_slice().try_into().map_err(|_| "light layer of invalid size")?,
        Some(_) => return Err("light layer of invalid size".into()),
    };
    let shared = if intern_uniform { rc_world::shared_layer_equal_to(bytes) } else { None };
    Ok(Some(match shared {
        Some(s) => s,
        // The sheet built straight from the saved bytes: no stack copy on the way.
        None if one_copy => Arc::<[u8]>::from(&bytes[..]).try_into().expect("layer of LIGHT_BYTES"),
        None => Arc::new(*bytes),
    }))
}

/// `RUSTCRAFT_OPT_COUNT_BLOCKS_BY_HISTOGRAM=0`: non-empty blocks counted on the 4,096 unpacked
/// states instead of a histogram of the packed indices (one test per palette entry).
fn count_by_histogram() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_COUNT_BLOCKS_BY_HISTOGRAM")
}

/// Number of non-empty blocks of a section.
pub fn count_non_empty(blocks: &Container, states: &States) -> i16 {
    count_non_empty_with(blocks, states, count_by_histogram())
}

/// [`count_non_empty`] with the switch given.
pub(crate) fn count_non_empty_with(blocks: &Container, states: &States, by_histogram: bool) -> i16 {
    if by_histogram {
        return blocks.count_where(SECTION_BLOCKS, |s| !states.is_air(s)) as i16;
    }
    match blocks {
        Container::Single(v) => {
            if states.is_air(*v) {
                0
            } else {
                SECTION_BLOCKS as i16
            }
        }
        c => {
            let mut v = [0u32; SECTION_BLOCKS];
            c.unpack_into(&mut v);
            v.iter().filter(|&&s| !states.is_air(s)).count() as i16
        }
    }
}

/// Memory container → disk `{ palette, data? }` (§ 4.3): palette recompacted in order
/// of first appearance, width according to the disk rules.
fn encode_container(c: &Container, entries: usize, blocks: bool, entry: impl Fn(u32) -> Nbt) -> Nbt {
    if disk_remap() {
        encode_container_remap(c, entries, blocks, entry)
    } else {
        encode_container_reference(c, entries, blocks, entry)
    }
}

/// `RUSTCRAFT_OPT_DISKREMAP=0`: old disk encoder (unfolding, fresh hash table per
/// container). Default: canonical palette derived from the raw indices, same bytes.
fn disk_remap() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| rc_data::env_str!("RUSTCRAFT_OPT_DISKREMAP") != Some("0"))
}

/// Same bytes as [`encode_container_reference`], without unfolding or hash table as long as the
/// canonical palette fits in 256 entries (beyond: old path).
fn encode_container_remap(c: &Container, entries: usize, blocks: bool, entry: impl Fn(u32) -> Nbt) -> Nbt {
    let mut palette = [0u32; 256];
    let mut idx = [0u8; SECTION_BLOCKS];
    let Some(n) = c.first_seen_indices(entries, 256, 16, &mut palette, &mut idx) else {
        return encode_container_reference(c, entries, blocks, entry);
    };
    let entries_nbt: Vec<Nbt> = palette[..n].iter().map(|&v| entry(v)).collect();
    let mut out = vec![("palette".to_owned(), Nbt::List(entries_nbt))];
    if n > 1 {
        let k = bits_for(n);
        let b = if blocks && k <= 4 { 4 } else { k };
        let vpl = 64 / b as usize;
        let data: Vec<i64> = idx[..entries]
            .chunks(vpl)
            .map(|chunk| {
                let mut acc = 0u64;
                for (j, &r) in chunk.iter().enumerate() {
                    acc |= u64::from(r) << (j * b as usize);
                }
                acc as i64
            })
            .collect();
        out.push(("data".to_owned(), Nbt::LongArray(data)));
    }
    Nbt::Compound(out)
}

/// Old disk encoder (reference of the proofs and `RUSTCRAFT_OPT_DISKREMAP=0`).
fn encode_container_reference(c: &Container, entries: usize, blocks: bool, entry: impl Fn(u32) -> Nbt) -> Nbt {
    let mut values = vec![0u32; entries];
    c.unpack_into(&mut values);
    let mut palette: Vec<u32> = Vec::new();
    let mut index: hashbrown::HashMap<u32, u64> = hashbrown::HashMap::new();
    let raw: Vec<u64> = values
        .iter()
        .map(|v| {
            *index.entry(*v).or_insert_with(|| {
                palette.push(*v);
                (palette.len() - 1) as u64
            })
        })
        .collect();
    // Mixed palette (strings and compounds): binary writing wraps the strings `{ "": … }` (§ 1).
    let entries_nbt: Vec<Nbt> = palette.iter().map(|&v| entry(v)).collect();
    let mut out = vec![("palette".to_owned(), Nbt::List(entries_nbt))];
    if palette.len() > 1 {
        let k = bits_for(palette.len());
        let b = if blocks && k <= 4 { 4 } else { k };
        let vpl = 64 / b as usize;
        let mut data = vec![0i64; longs_for(entries, b)];
        for (i, r) in raw.iter().enumerate() {
            data[i / vpl] |= (r << ((i % vpl) * b as usize)) as i64;
        }
        out.push(("data".to_owned(), Nbt::LongArray(data)));
    }
    Nbt::Compound(out)
}

/// Block container in disk format.
pub fn encode_blocks(c: &Container, data: &VersionData, states: &States) -> Nbt {
    encode_container(c, SECTION_BLOCKS, true, |v| states.palette_entry(data, v))
}

/// Biome container in disk format.
pub fn encode_biomes(c: &Container, states: &States) -> Nbt {
    encode_container(c, SECTION_BIOMES, false, |v| Nbt::String(chunk_disk::biome_name(states, v).to_owned()))
}

/// For a container freshly built by [`Container::pack`] (palette in order of first appearance,
/// no unused entry): is its disk encoding exactly what memory holds? Only the width may differ,
/// or the palette be missing (direct values beyond 8 bits).
pub(crate) fn fresh_pack_is_disk_encoding(c: &Container, blocks: bool) -> bool {
    match c {
        Container::Single(_) => true,
        Container::Packed { bits, palette: Some(p), .. } => *bits == disk_bits(p.len(), blocks),
        Container::Packed { palette: None, .. } => false,
    }
}

/// Placement without notification in a chunk of the list (flag 2 of the game): height maps
/// kept up to date, block entity of the old state removed. False outside the given chunks.
fn set_in(
    chunks: &mut [Chunk],
    p: [i32; 3],
    state: u32,
    data: &VersionData,
    states: &States,
    rules: &[u8],
    h: Height,
) -> bool {
    let ly = p[1] - h.min_y;
    let Some(c) = chunks.iter_mut().find(|c| (c.x, c.z) == (p[0] >> 4, p[2] >> 4)) else { return false };
    let Some(si) = usize::try_from(ly >> 4).ok().filter(|&i| i < c.sections.len()) else { return false };
    let idx = rc_world::block_index((p[0] & 15) as usize, (ly & 15) as usize, (p[2] & 15) as usize);
    if c.sections[si].blocks.get(idx) == state {
        return true;
    }
    c.sections[si].set_blocks(&[(idx as u16, state)], data.state_bits() as u8, |s| states.is_air(s));
    c.update_heightmaps((p[0] & 15) as usize, p[1], (p[2] & 15) as usize, state, rules, h);
    c.changed[si] = true;
    c.dirty = true;
    c.block_entities.retain(|b| [int(b, "x"), int(b, "y"), int(b, "z")] != p.map(|v| Some(i64::from(v))));
    true
}

fn get_in(chunks: &[Chunk], p: [i32; 3], h: Height) -> Option<u32> {
    let ly = p[1] - h.min_y;
    let c = chunks.iter().find(|c| (c.x, c.z) == (p[0] >> 4, p[2] >> 4))?;
    let s = c.sections.get(usize::try_from(ly >> 4).ok()?)?;
    Some(s.blocks.get(rc_world::block_index((p[0] & 15) as usize, (ly & 15) as usize, (p[2] & 15) as usize)))
}

/// Bonus chest of world creation (`bonus_chest` feature, placed once by the server at the
/// spawn point): columns x then z of the chunk shuffled, first free top of the "motion
/// blocking, no leaves" map (air or no collision); loot chest
/// `chests/spawn_bonus_chest` (seed drawn), torches to the north, east, south and west where
/// they hold (central support below). Returns the touched chunks (empty: nothing placed).
/// `Err(chunk)`: a torch would fall into a neighbouring chunk absent from `chunks` (the game
/// generates it up to the full status to place it); the caller adds it and starts again with the same
/// seed, with nothing having been placed. `unavailable`: neighbours that could not be produced
/// (no torch on that side).
pub fn place_bonus_chest(
    chunks: &mut [Chunk],
    spawn: [i32; 3],
    data: &VersionData,
    states: &States,
    (rules, unavailable): (&[u8], &[(i32, i32)]),
    h: Height,
    rng: &mut crate::rng::Rng,
) -> Result<Vec<(i32, i32)>, (i32, i32)> {
    let (cx, cz) = (spawn[0] >> 4, spawn[2] >> 4);
    let Some(ci) = chunks.iter().position(|c| (c.x, c.z) == (cx, cz)) else { return Ok(Vec::new()) };
    let mut shuffled = |base: i32| {
        let mut v: Vec<i32> = (base..base + 16).collect();
        for i in (2..=v.len()).rev() {
            let j = rng.next_int_bound(i as i32) as usize;
            v.swap(i - 1, j);
        }
        v
    };
    let (xs, zs) = (shuffled(cx * 16), shuffled(cz * 16));
    let id = |n: &str| data.blocks.iter().find(|b| b.name == n).map(|b| b.default_state);
    let (Some(chest), Some(torch)) = (id("minecraft:chest"), id("minecraft:torch")) else { return Ok(Vec::new()) };
    let bits = heightmap_bits(h);
    let top_y = h.min_y + h.sections as i32 * 16;
    for &x in &xs {
        for &z in &zs {
            let c = &chunks[ci];
            let Some((_, longs)) = c.heightmaps.iter().find(|(k, _)| *k == 5) else { return Ok(Vec::new()) };
            let y = hm_get(longs, ((z & 15) * 16 + (x & 15)) as usize, bits) + h.min_y;
            let pos = [x, y, z];
            let cur = if y < top_y { get_in(chunks, pos, h).unwrap_or(states.air_state) } else { states.air_state };
            let free =
                states.is_air(cur) || data.states.get(cur as usize).is_none_or(|s| data.shape(s.collision).is_empty());
            if !free {
                continue;
            }
            for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                let q = ((x + dx) >> 4, (z + dz) >> 4);
                if !chunks.iter().any(|c| (c.x, c.z) == q) && !unavailable.contains(&q) {
                    return Err(q);
                }
            }
            let mut touched = vec![(cx, cz)];
            if !set_in(chunks, pos, chest, data, states, rules, h) {
                // Above the world: the game places nothing there either, and stops there.
                return Ok(Vec::new());
            }
            let seed = rng.next_long();
            chunks[ci].block_entities.push(Nbt::Compound(vec![
                ("id".into(), Nbt::String("minecraft:chest".into())),
                ("x".into(), Nbt::Int(x)),
                ("y".into(), Nbt::Int(y)),
                ("z".into(), Nbt::Int(z)),
                ("keepPacked".into(), Nbt::Byte(0)),
                ("LootTable".into(), Nbt::String("minecraft:chests/spawn_bonus_chest".into())),
                ("LootTableSeed".into(), Nbt::Long(seed)),
            ]));
            for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                let tp = [x + dx, y, z + dz];
                let support = get_in(chunks, [tp[0], y - 1, tp[2]], h)
                    .is_some_and(|b| data.sim.get(b as usize).is_some_and(|v| v & rc_data::sim_bits::CENTER_UP != 0));
                if support
                    && set_in(chunks, tp, torch, data, states, rules, h)
                    && !touched.contains(&(tp[0] >> 4, tp[2] >> 4))
                {
                    touched.push((tp[0] >> 4, tp[2] >> 4));
                }
            }
            return Ok(touched);
        }
    }
    Ok(Vec::new())
}

impl Chunk {
    fn state_at(&self, lx: usize, ly: usize, lz: usize) -> u32 {
        self.sections[ly >> 4].blocks.get(rc_world::block_index(lx, ly & 15, lz))
    }

    /// All blocks, sections from bottom to top (same order as the light columns).
    pub fn unpack_blocks(&self) -> Vec<u32> {
        let mut out = vec![0u32; self.sections.len() * SECTION_BLOCKS];
        for (i, s) in self.sections.iter().enumerate() {
            s.blocks.unpack_into(&mut out[i * SECTION_BLOCKS..(i + 1) * SECTION_BLOCKS]);
        }
        out
    }

    /// Primes the missing or wrongly sized live maps: sweep of each column
    /// from the top of the highest non-empty section, skipping pure air.
    pub fn prime_heightmaps(&mut self, rules: &[u8], air: u32, h: Height) {
        if rules.is_empty() {
            return;
        }
        let want = heightmap_longs(h);
        let missing: Vec<(i32, u8)> = LIVE_HEIGHTMAPS
            .iter()
            .copied()
            .filter(|(id, _)| !self.heightmaps.iter().any(|(k, l)| k == id && l.len() == want))
            .collect();
        if missing.is_empty() {
            return;
        }
        self.heightmaps.retain(|(k, _)| !missing.iter().any(|(id, _)| id == k));
        let bits = heightmap_bits(h);
        let top = self.sections.iter().rposition(|s| !s.is_empty()).map_or(0, |i| (i + 1) * 16);
        let mut maps: Vec<(i32, u8, Vec<i64>)> = missing.iter().map(|&(id, r)| (id, r, vec![0i64; want])).collect();
        for z in 0..16 {
            for x in 0..16 {
                let mut left: u8 = missing.iter().fold(0, |a, &(_, r)| a | r);
                let mut done = 0usize;
                for ly in (0..top).rev() {
                    let s = self.state_at(x, ly, z);
                    if s == air {
                        continue;
                    }
                    let r = rules.get(s as usize).copied().unwrap_or(0);
                    for m in maps.iter_mut() {
                        if left & m.1 != 0 && r & m.1 != 0 {
                            hm_set(&mut m.2, z * 16 + x, bits, ly as i32 + 1);
                            left &= !m.1;
                            done += 1;
                        }
                    }
                    if done == maps.len() {
                        break;
                    }
                }
            }
        }
        for (id, _, l) in maps {
            self.heightmaps.push((id, l.into_boxed_slice()));
        }
    }

    /// Update of the live maps after the placement of `state` at (lx, y, lz) (world y
    /// coordinate), in the order of the game: motion blocking, no leaves, ocean floor, surface.
    pub fn update_heightmaps(&mut self, lx: usize, y: i32, lz: usize, state: u32, rules: &[u8], h: Height) {
        if rules.is_empty() {
            return;
        }
        let bits = heightmap_bits(h);
        let i = lz * 16 + lx;
        let r = rules.get(state as usize).copied().unwrap_or(0);
        for (id, rule) in LIVE_HEIGHTMAPS {
            let Some(k) = self.heightmaps.iter().position(|(m, l)| *m == id && l.len() == heightmap_longs(h)) else {
                continue;
            };
            let mut longs = std::mem::take(&mut self.heightmaps[k].1);
            rc_world::heightmap::update(&mut longs, bits, i, y, h.min_y, r & rule != 0, |yy| {
                let s = self.state_at(lx, (yy - h.min_y) as usize, lz);
                rules.get(s as usize).copied().unwrap_or(0) & rule != 0
            });
            self.heightmaps[k].1 = longs;
        }
    }

    /// The live height maps are all there with the right length (the save then writes them all).
    pub(crate) fn live_heightmaps(&self, h: Height) -> bool {
        LIVE_HEIGHTMAPS
            .iter()
            .all(|(id, _)| self.heightmaps.iter().any(|(k, l)| k == id && l.len() == heightmap_longs(h)))
    }

    /// Compound to write (§ 7): the compound read, with the changed sections re-encoded, the current light,
    /// the current block entities, `LastUpdate`, the current height maps (without up-to-date
    /// live maps, those of a modified chunk are removed to be recomputed).
    /// `None`: chunk never to be rewritten (unknown identifier replaced).
    pub fn encode(&self, data: &VersionData, states: &States, h: Height, time: i64) -> Option<Nbt> {
        if self.lossy {
            return None;
        }
        let without_copies = chunk_disk::encode_without_copies();
        let (root, _) = self.assemble(self.root.clone(), self.block_entities.clone(), without_copies, data, states, h, time);
        Some(root)
    }

    /// The save's [`Chunk::encode`]: the compound is handed to `write`, then the chunk keeps what it
    /// wrote, less what memory holds. `None`: never rewritten (unknown identifier replaced).
    pub fn encode_for_save<R>(
        &mut self,
        data: &VersionData,
        states: &States,
        h: Height,
        time: i64,
        write: impl FnOnce(&Nbt) -> R,
    ) -> Option<R> {
        let without_copies = chunk_disk::encode_without_copies();
        self.encode_for_save_with(without_copies, DiskKeeping::from_switches(), (data, states, h, time), write)
    }

    /// [`Chunk::encode_for_save`] with the switches given. `without_copies`: the kept parts are
    /// moved into the written compound and back instead of copied.
    pub(crate) fn encode_for_save_with<R>(
        &mut self,
        without_copies: bool,
        keeping: DiskKeeping,
        (data, states, h, time): (&VersionData, &States, Height, i64),
        write: impl FnOnce(&Nbt) -> R,
    ) -> Option<R> {
        if self.lossy {
            return None;
        }
        let (root, block_entities) = if without_copies {
            (std::mem::replace(&mut self.root, Nbt::Compound(Vec::new())), std::mem::take(&mut self.block_entities))
        } else {
            (self.root.clone(), self.block_entities.clone())
        };
        // Written in the game's form, which may leave some out; those in memory still wait.
        let marks = root.get(crate::upgrade_data::FIELD).cloned();
        let (mut written, writes) = self.assemble(root, block_entities, without_copies, data, states, h, time);
        let out = write(&written);
        self.keep_after_save(&mut written, &writes, without_copies, keeping, h);
        self.root = written;
        if let Some(marks) = marks {
            crate::nbtio::set(&mut self.root, crate::upgrade_data::FIELD, marks);
        }
        Some(out)
    }

    /// What the chunk keeps of the compound it just wrote: all of it with the sections in the root
    /// compound, otherwise only what memory cannot give back (sections per height, see
    /// [`DiskSection`]); the block entities in memory only with `no_duplicate_block_entities`.
    fn keep_after_save(&mut self, written: &mut Nbt, writes: &[SectionWrite], without_copies: bool, keeping: DiskKeeping, h: Height) {
        if without_copies {
            // Moved into the written compound: back into memory.
            self.block_entities = chunk_disk::take_list(written, "block_entities");
            if !keeping.no_duplicate_block_entities {
                crate::nbtio::set(written, "block_entities", Nbt::List(self.block_entities.clone()));
            }
        } else if keeping.no_duplicate_block_entities {
            chunk_disk::take_list(written, "block_entities");
        }
        if self.disk_sections.is_empty() {
            return;
        }
        chunk_disk::take_list(written, "sections");
        if self.live_heightmaps(h) {
            chunk_disk::empty_compound(written, "Heightmaps");
        }
        let min = h.min_section();
        for (li, w) in writes.iter().enumerate() {
            let d = &mut self.disk_sections[li];
            d.form = chunk_disk::form_after_save(std::mem::take(&mut d.form), min - 1 + li as i32, *w, keeping.drop_rebuildable);
            // Written: memory's layer when it has one, the kept one otherwise.
            for (kept, layer) in [(&mut d.sky, &self.sky[li]), (&mut d.block, &self.block[li])] {
                if layer.is_some() {
                    *kept = KeptLight::of(layer);
                }
            }
        }
    }

    /// The compound to write: `root` (the kept one, moved or copied by the caller) completed from
    /// memory; also what the save did to each section.
    #[allow(clippy::too_many_arguments)]
    fn assemble(
        &self,
        mut root: Nbt,
        block_entities: Vec<Nbt>,
        without_copies: bool,
        data: &VersionData,
        states: &States,
        h: Height,
        time: i64,
    ) -> (Nbt, Vec<SectionWrite>) {
        let min = h.min_section();
        let mut in_root = self.disk_sections.is_empty().then(|| SectionsInRoot::take(&mut root, without_copies, h));
        let mut sections = Vec::new();
        let mut writes = Vec::with_capacity(self.sky.len());
        for li in 0..self.sky.len() {
            let y = min - 1 + li as i32;
            let i = usize::try_from(y - min).ok().filter(|&i| i < h.sections);
            let as_read = match &mut in_root {
                Some(kept) => kept.at(li, y),
                None => {
                    let reencoding = SectionWrite {
                        blocks_reencoded: i.is_some_and(|i| self.changed[i]),
                        biomes_reencoded: i.is_some_and(|i| self.biomes_changed[i]),
                        ..SectionWrite::default()
                    };
                    let section = i.map(|i| &self.sections[i]);
                    chunk_disk::section_as_read(&self.disk_sections[li].form, y, section, reencoding, data, states)
                }
            };
            let (s, w) = self.section_to_write(as_read, li, y, i, data, states);
            if w.written {
                sections.push(s);
            }
            writes.push(w);
        }
        crate::nbtio::set(&mut root, "sections", Nbt::List(sections));
        crate::nbtio::set(&mut root, "block_entities", Nbt::List(block_entities));
        crate::nbtio::set(&mut root, "LastUpdate", Nbt::Long(time));
        crate::nbtio::set(&mut root, "DataVersion", Nbt::Int(DATA_VERSION));
        self.write_heightmaps(&mut root, h);
        crate::nbtio::set(&mut root, "InhabitedTime", Nbt::Long(self.inhabited_time));
        crate::upgrade_data::to_disk(&mut root, h.sections);
        (root, writes)
    }

    /// Current height maps into `root` when the live ones are complete; without them, those of a
    /// modified chunk are removed (to be recomputed), the others kept as read.
    fn write_heightmaps(&self, root: &mut Nbt, h: Height) {
        if self.live_heightmaps(h) {
            let maps = HEIGHTMAPS
                .iter()
                .filter_map(|(name, id)| {
                    let (_, l) = self.heightmaps.iter().find(|(k, _)| k == id)?;
                    Some(((*name).to_owned(), Nbt::LongArray(l.to_vec())))
                })
                .collect();
            crate::nbtio::set(root, "Heightmaps", Nbt::Compound(maps));
        } else if self.changed.iter().any(|&c| c) {
            crate::nbtio::remove(root, "Heightmaps");
        }
    }

    /// One section compound to write, from the one read (`as_read`, `None`: none at this height):
    /// its changed containers re-encoded, its light the current one (or the kept one when memory
    /// has none).
    fn section_to_write(
        &self,
        as_read: Option<Nbt>,
        li: usize,
        y: i32,
        i: Option<usize>,
        data: &VersionData,
        states: &States,
    ) -> (Nbt, SectionWrite) {
        let existed = as_read.is_some();
        let mut s = as_read.unwrap_or_else(|| Nbt::Compound(vec![("Y".into(), Nbt::Byte(y as i8))]));
        let mut w = SectionWrite::default();
        if let Some(i) = i {
            let sec = &self.sections[i];
            w.blocks_reencoded = self.changed[i] || (!existed && !sec.is_empty());
            if w.blocks_reencoded {
                crate::nbtio::set(&mut s, "block_states", encode_blocks(&sec.blocks, data, states));
            }
            // Biomes changed in memory (`/fillbiome`) are written like the blocks; before, the
            // biomes read stayed on disk and the change was lost at the next opening.
            w.biomes_reencoded = self.biomes_changed[i] || (w.blocks_reencoded && s.get("biomes").is_none());
            if w.biomes_reencoded {
                crate::nbtio::set(&mut s, "biomes", encode_biomes(&sec.biomes, states));
            }
        }
        let kept = self.disk_sections.get(li);
        let none = KeptLight::None;
        let (kept_block, kept_sky) = (kept.map_or(&none, |d| &d.block), kept.map_or(&none, |d| &d.sky));
        for (key, layer, kept, written) in [
            ("BlockLight", &self.block[li], kept_block, &mut w.block_light),
            ("SkyLight", &self.sky[li], kept_sky, &mut w.sky_light),
        ] {
            if let Some(bytes) = layer.as_ref().map(|l| l.to_vec()).or_else(|| kept.bytes()) {
                crate::nbtio::set(&mut s, key, Nbt::ByteArray(bytes));
                *written = true;
            }
        }
        w.written = matches!(&s, Nbt::Compound(f) if f.len() > 1);
        (s, w)
    }
}

/// Exact height of a section compound (`Y` read as any integer, kept only when it fits).
fn section_y(s: &Nbt) -> Option<i32> {
    int(s, "Y").and_then(|y| i32::try_from(y).ok())
}

/// Light index of the height `y` (`None` outside the `sections + 2` of the chunk).
fn light_index(y: i32, h: Height) -> Option<usize> {
    usize::try_from(y - (h.min_section() - 1)).ok().filter(|&li| li < h.sections + 2)
}

/// Sections of the old representation, still in the root compound.
enum SectionsInRoot {
    /// The list copied, each section found by height and copied again (old save,
    /// `RUSTCRAFT_OPT_ENCODE_WITHOUT_COPIES=0`).
    Copied(Vec<Nbt>),
    /// Taken out of the list, one per light index (the first at its height, like the search).
    ByHeight(Vec<Option<Nbt>>),
}

impl SectionsInRoot {
    fn take(root: &mut Nbt, without_copies: bool, h: Height) -> Self {
        if !without_copies {
            return Self::Copied(list(root.get("sections")).to_vec());
        }
        let mut by_height = vec![None; h.sections + 2];
        for s in chunk_disk::take_list(root, "sections") {
            if let Some(li) = section_y(&s).and_then(|y| light_index(y, h))
                && by_height[li].is_none()
            {
                by_height[li] = Some(s);
            }
        }
        Self::ByHeight(by_height)
    }

    /// The section read at light index `li` (height `y`).
    fn at(&mut self, li: usize, y: i32) -> Option<Nbt> {
        match self {
            Self::Copied(old) => old.iter().find(|s| int(s, "Y") == Some(i64::from(y))).cloned(),
            Self::ByHeight(by_height) => by_height[li].take(),
        }
    }
}

/// Brings a chunk read from disk in dimension `dimension`, whose generator is of type `generator`,
/// to the current data version, as the game does at every read: true when it was converted (to be
/// written back). A chunk older than the conversion covers is refused before anything else is
/// looked at (`Skip::OldVersion`), so it is neither read as unfinished nor empty: never generated
/// again, never rewritten.
pub fn upgrade(root: &mut Nbt, dimension: &str, generator: Option<&str>) -> Result<bool, Skip> {
    let context = rc_datafix::Context { dimension: Some(dimension), generator };
    let converted = match crate::nbtio::upgrade(rc_datafix::FileKind::Chunk, root, &context) {
        rc_datafix::Outcome::Current | rc_datafix::Outcome::Newer(_) => false,
        rc_datafix::Outcome::Upgraded(_) => true,
        rc_datafix::Outcome::TooOld(version) => return Err(Skip::OldVersion(i64::from(version))),
        // Not to be told apart from damaged data: the game treats both the same way.
        rc_datafix::Outcome::Failed(failure) => return Err(Skip::Corrupt(failure.to_string())),
    };
    settle_sections(root)?;
    Ok(converted)
}

/// First version whose chunks say themselves that their terrain is an older one (`blending_data`):
/// the conversion marks every chunk made before.
const OLD_TERRAIN_MARKED: i32 = 4997;

/// Can the chunk with these bytes (NBT) hold the terrain of an older version, or a part still to be
/// made under it? Decided without parsing it.
pub(crate) fn may_be_old(bytes: &[u8]) -> bool {
    let version = find(bytes, b"\x03\x00\x0bDataVersion").and_then(|at| bytes.get(at + 14..at + 18)?.try_into().ok());
    version.is_none_or(|v| i32::from_be_bytes(v) < OLD_TERRAIN_MARKED)
        || find(bytes, b"blending_data").is_some()
        || find(bytes, b"below_zero_retrogen").is_some()
}

/// Do these bytes (NBT) of a chunk hold a structure start? Decided without parsing them.
pub(crate) fn holds_starts(bytes: &[u8]) -> bool {
    find(bytes, b"\x09\x00\x08Children").is_some()
}

/// Position of `word` in `bytes`, reading about one byte in `word.len()`.
fn find(bytes: &[u8], word: &[u8]) -> Option<usize> {
    let last = word.len() - 1;
    let mut skip = [word.len(); 256];
    for (i, &b) in word[..last].iter().enumerate() {
        skip[usize::from(b)] = last - i;
    }
    let mut at = 0;
    while let Some(&end) = bytes.get(at + last) {
        if bytes[at..=at + last] == *word {
            return Some(at);
        }
        at += skip[usize::from(end)];
    }
    None
}

/// What a chunk read from disk records of its structure starts (`structures.starts`), at the current
/// data version. Like the game, a chunk of an older version has that part alone converted. `None`:
/// the conversion fails, and the chunk is as good as absent. One older than the conversion covers
/// records nothing we can read.
pub(crate) fn stored_starts(root: Nbt, dimension: &str, generator: Option<&str>) -> Option<Nbt> {
    let kind = rc_datafix::FileKind::Chunk;
    let from = rc_datafix::data_version(&root, kind);
    if from >= rc_datafix::CURRENT_VERSION {
        return Some(root);
    }
    let holding = |path: &[&str], inner: &Nbt| {
        path.iter().rev().fold(inner.clone(), |inner, name| Nbt::Compound(vec![((*name).to_owned(), inner)]))
    };
    let mut part = Nbt::Compound(vec![("DataVersion".into(), Nbt::Int(from))]);
    if let Some(starts) = root.get("Level").and_then(|l| l.get("Structures")?.get("Starts")) {
        crate::nbtio::set(&mut part, "Level", holding(&["Structures", "Starts"], starts));
    }
    if let Some(starts) = root.get("structures").and_then(|s| s.get("starts")) {
        crate::nbtio::set(&mut part, "structures", holding(&["starts"], starts));
    }
    #[cfg(test)]
    if let Some(wanted) = root.get(crate::nbtio::CONVERTS_FOR) {
        crate::nbtio::set(&mut part, crate::nbtio::CONVERTS_FOR, wanted.clone());
    }
    let context = rc_datafix::Context { dimension: Some(dimension), generator };
    match crate::nbtio::upgrade_or_unchanged(kind, &mut part, from, &context) {
        rc_datafix::Outcome::Current | rc_datafix::Outcome::Newer(_) | rc_datafix::Outcome::Upgraded(_) => Some(part),
        rc_datafix::Outcome::TooOld(_) => Some(Nbt::Compound(Vec::new())),
        rc_datafix::Outcome::Failed(failure) => {
            eprintln!("singleplayer: structure starts of a chunk not read: {failure}");
            None
        }
    }
}

/// The sections of a chunk as the game takes them before it looks at their blocks: what is not a
/// compound is skipped, a missing height is 0, a field of another type is a field left out. A light
/// layer of another size is damage, in any section.
fn settle_sections(root: &mut Nbt) -> Result<(), Skip> {
    let Some(Nbt::List(sections)) = crate::nbtio::get_mut(root, "sections") else { return Ok(()) };
    sections.retain(|s| matches!(s, Nbt::Compound(_)));
    for s in sections {
        let Nbt::Compound(fields) = s else { continue };
        let mut wrong_size = false;
        fields.retain(|(key, v)| match key.as_str() {
            "block_states" | "biomes" => matches!(v, Nbt::Compound(_)),
            "BlockLight" | "SkyLight" => {
                wrong_size |= matches!(v, Nbt::ByteArray(b) if b.len() != LIGHT_BYTES);
                matches!(v, Nbt::ByteArray(_))
            }
            _ => true,
        });
        if wrong_size {
            return Err(Skip::Corrupt("light layer of invalid size".into()));
        }
        if int(s, "Y").is_none() {
            crate::nbtio::set(s, "Y", Nbt::Byte(0));
        }
    }
    Ok(())
}

/// Reads a chunk (already at the current data version, see [`upgrade`]). Error: to be treated
/// as absent.
pub fn parse(root: Nbt, data: &VersionData, states: &States, h: Height) -> Result<Chunk, Skip> {
    parse_with(root, data, states, h, section_one_pass_count(), DiskKeeping::from_switches())
}

/// The compound of a chunk put at (`x`, `z`), where it was found, when it says it belongs elsewhere
/// (a position left out is 0): a region file renamed or copied by hand moves its terrain, the game
/// uses each chunk in the place it is stored at. Its block entities follow; its scheduled ticks,
/// which name blocks of the other place, are left out when they are read. The position it had, if
/// it is moved: one left out where it is 0 is only written in, or the readers would refuse the chunk.
pub(crate) fn settle_at(root: &mut Nbt, (x, z): (i32, i32)) -> Option<(i32, i32)> {
    let (x_pos, z_pos) = (int(root, "xPos"), int(root, "zPos"));
    let stored = (x_pos.unwrap_or(0) as i32, z_pos.unwrap_or(0) as i32);
    if stored != (x, z) || x_pos.is_none() || z_pos.is_none() {
        crate::nbtio::set(root, "xPos", Nbt::Int(x));
        crate::nbtio::set(root, "zPos", Nbt::Int(z));
    }
    if stored == (x, z) {
        return None;
    }
    if let Some(Nbt::List(entities)) = crate::nbtio::get_mut(root, "block_entities") {
        for e in entities {
            for (axis, chunk) in [("x", x), ("z", z)] {
                let inside = int(e, axis).unwrap_or(0) as i32 & 15;
                crate::nbtio::set(e, axis, Nbt::Int(chunk * 16 + inside));
            }
        }
    }
    Some(stored)
}

/// Biome (registry index) of cell `cell` of section `section_y` in the compound of a chunk as
/// saved, the same answer as a full [`parse`] read there, without converting the chunk: the
/// status and version are checked like a full read, then only that section's biome
/// container is resolved (the last section at that height, like the full read; a missing one
/// holds the default biome). `None` where the full read would skip the chunk: every section is
/// checked as the full read checks it, without resolving any palette.
pub(crate) fn saved_biome_cell(
    mut root: Nbt,
    section_y: i32,
    cell: usize,
    states: &States,
    h: Height,
    dimension: &str,
    generator: Option<&str>,
) -> Option<u32> {
    // Converted first when older, as the full read does.
    upgrade(&mut root, dimension, generator).ok()?;
    let status = root.get("Status").and_then(Nbt::as_str).unwrap_or("");
    if status.strip_prefix("minecraft:").unwrap_or(status) != "full" {
        return None;
    }
    let Some(Nbt::List(sections)) = crate::nbtio::get_mut(&mut root, "sections") else {
        return Some(states.default_biome);
    };
    if !sections.iter_mut().all(|s| section_read_would_succeed(s, h)) {
        return None;
    }
    // The full read takes `Y` cut to 32 bits, and the last section at a height wins.
    let Some(section) = sections.iter_mut().rev().find(|s| int(s, "Y").map(|y| y as i32) == Some(section_y)) else {
        return Some(states.default_biome);
    };
    let biomes = read_disk_container(
        crate::nbtio::get_mut(section, "biomes"),
        SECTION_BIOMES,
        false,
        states.default_biome,
        |e| e.as_str().and_then(|n| states.biomes.get(n).copied()),
        &mut false,
        Words::Copied,
    )
    .ok()?;
    Some(biomes.get(cell))
}

/// Whether the sections of the chunk `root`, at the current data version, can all be read. One that
/// cannot costs the whole chunk, what it recorded of its structures included: the game goes on as if
/// it had never been saved.
pub(crate) fn sections_are_readable(root: &mut Nbt, h: Height) -> bool {
    match crate::nbtio::get_mut(root, "sections") {
        Some(Nbt::List(sections)) => sections.iter_mut().all(|s| section_read_would_succeed(s, h)),
        _ => true,
    }
}

/// Whether the full read accepts this section compound (the checks of `read_section`, in the
/// same order of rejection), its palettes left unresolved: an unknown entry never rejects.
fn section_read_would_succeed(s: &mut Nbt, h: Height) -> bool {
    let (n, min) = (h.sections as i32, h.min_section());
    let Some(y) = int(s, "Y").map(|y| y as i32) else { return false };
    let light_fits = |v: Option<&Nbt>| match v {
        None => true,
        Some(Nbt::ByteArray(b)) => b.len() == LIGHT_BYTES,
        Some(_) => false,
    };
    if (0..n + 2).contains(&(y - (min - 1))) && !(light_fits(s.get("SkyLight")) && light_fits(s.get("BlockLight"))) {
        return false;
    }
    if !(0..n).contains(&(y - min)) {
        return true;
    }
    container_read_would_succeed(crate::nbtio::get_mut(s, "block_states"), SECTION_BLOCKS, true)
        && container_read_would_succeed(crate::nbtio::get_mut(s, "biomes"), SECTION_BIOMES, false)
}

/// Whether the full read accepts this container: its shape, and every packed index inside the
/// palette (no walk when a palette of `2^bits` entries leaves no index outside).
fn container_read_would_succeed(c: Option<&mut Nbt>, entries: usize, blocks: bool) -> bool {
    match read_container(c, entries, blocks, 0, |_| Some(0), &mut false, Words::Copied) {
        Err(_) => false,
        Ok(DiskContainer::Single(_)) => true,
        Ok(DiskContainer::Packed { ids, bits, data }) => {
            let n = ids.len();
            n == 1 << bits || for_each_index(&data, entries, bits, |i| if i < n { Ok(()) } else { Err(String::new()) }).is_ok()
        }
    }
}

/// Memory of a chunk being read: sections and light layers.
struct ReadChunk<'a> {
    data: &'a VersionData,
    states: &'a States,
    h: Height,
    one_pass_count: bool,
    sections: Vec<Section>,
    sky: Vec<LightLayer>,
    block: Vec<LightLayer>,
    lossy: bool,
}

impl<'a> ReadChunk<'a> {
    fn new(data: &'a VersionData, states: &'a States, h: Height, one_pass_count: bool) -> Self {
        let n = h.sections;
        ReadChunk {
            data,
            states,
            h,
            one_pass_count,
            sections: (0..n).map(|_| Section::empty(states.air_state, states.default_biome)).collect(),
            sky: vec![None; n + 2],
            block: vec![None; n + 2],
            lossy: false,
        }
    }

    /// Reads one section compound into memory (its light, and its containers within the world).
    /// Returns its height.
    fn read_section(&mut self, s: &mut Nbt, words: Words) -> Result<i32, Skip> {
        let corrupt = Skip::Corrupt;
        let (n, min) = (self.h.sections, self.h.min_section());
        let y = int(s, "Y").ok_or_else(|| corrupt("section without Y".into()))? as i32;
        let li = y - (min - 1);
        if (0..n as i32 + 2).contains(&li) {
            self.sky[li as usize] = read_light_layer(s.get("SkyLight")).map_err(corrupt)?;
            self.block[li as usize] = read_light_layer(s.get("BlockLight")).map_err(corrupt)?;
        }
        let i = y - min;
        if !(0..n as i32).contains(&i) {
            return Ok(y);
        }
        let (data, states) = (self.data, self.states);
        let resolve = |e: &Nbt| states.state_of(data, e);
        let block_states = crate::nbtio::get_mut(s, "block_states");
        let counted = if self.one_pass_count {
            block_container_counted(block_states, states.air_state, resolve, &mut self.lossy, states, words)
        } else {
            read_disk_container(block_states, SECTION_BLOCKS, true, states.air_state, resolve, &mut self.lossy, words)
                .map(|b| {
                    let n = count_non_empty(&b, states);
                    (b, n)
                })
        };
        let (blocks, non_empty) = counted.map_err(|e| corrupt(format!("section {y}, blocks: {e}")))?;
        let biomes = read_disk_container(
            crate::nbtio::get_mut(s, "biomes"),
            SECTION_BIOMES,
            false,
            states.default_biome,
            |e| e.as_str().and_then(|n| states.biomes.get(n).copied()),
            &mut self.lossy,
            words,
        )
        .map_err(|e| corrupt(format!("section {y}, biomes: {e}")))?;
        self.sections[i as usize] = Section { non_empty, blocks, biomes };
        Ok(y)
    }

    /// Reads the section list kept in the root compound (old representation).
    fn read_sections_in_root(&mut self, root: &mut Nbt) -> Result<(), Skip> {
        if let Some(Nbt::List(sections)) = crate::nbtio::get_mut(root, "sections") {
            for s in sections {
                self.read_section(s, Words::Copied)?;
            }
        }
        Ok(())
    }

    /// Reads the section list taken out of the root compound; each height keeps what the save
    /// needs besides memory ([`DiskSection`]). A height read twice keeps its first compound for
    /// the save (like the old save's search) while memory holds the last one: that first one
    /// keeps its packed words.
    fn read_sections_apart(&mut self, list: Vec<Nbt>, drop_rebuildable: bool) -> Result<Vec<DiskSection>, Skip> {
        let h = self.h;
        let ys: Vec<Option<i64>> = list.iter().map(|s| int(s, "Y")).collect();
        // Heights as the reading takes them (`Y` cut to 32 bits): two sections may land on one.
        let read_at = |y: Option<i64>| y.and_then(|y| light_index(y as i32, h));
        let mut at_height = vec![0u8; h.sections + 2];
        for li in ys.iter().filter_map(|&y| read_at(y)) {
            at_height[li] = at_height[li].saturating_add(1);
        }
        let mut disk = vec![DiskSection::default(); h.sections + 2];
        let mut kept = vec![false; h.sections + 2];
        for (mut s, y) in list.into_iter().zip(ys) {
            // The exact height, as the save looks a section up.
            let li = y.and_then(|y| i32::try_from(y).ok()).and_then(|y| light_index(y, h));
            let alone = li.is_some() && read_at(y).is_some_and(|li| at_height[li] == 1);
            self.read_section(&mut s, if alone { Words::Moved } else { Words::Copied })?;
            // Outside the chunk's heights the save drops the section, like the old one did.
            let Some(li) = li.filter(|&li| !std::mem::replace(&mut kept[li], true)) else { continue };
            let y = h.min_section() - 1 + li as i32;
            let section = usize::try_from(y - h.min_section()).ok().and_then(|i| self.sections.get(i));
            let form = if alone {
                chunk_disk::read_section_form(s, y, section, drop_rebuildable, self.data, self.states)
            } else {
                SectionForm::Kept(Box::new(chunk_disk::without_light(s)))
            };
            disk[li] = DiskSection { form, sky: KeptLight::of(&self.sky[li]), block: KeptLight::of(&self.block[li]) };
        }
        Ok(disk)
    }
}

/// Height maps read from the compound; moved out of it (an empty compound left in place) when
/// `move_out`, copied otherwise.
fn read_heightmaps(root: &mut Nbt, move_out: bool) -> Vec<(i32, Box<[i64]>)> {
    let id_of = |k: &str| HEIGHTMAPS.iter().find(|(name, _)| *name == k).map(|&(_, id)| id);
    match crate::nbtio::get_mut(root, "Heightmaps") {
        Some(Nbt::Compound(f)) if move_out => std::mem::take(f)
            .into_iter()
            .filter_map(|(k, v)| match v {
                Nbt::LongArray(a) => Some((id_of(&k)?, a.into_boxed_slice())),
                _ => None,
            })
            .collect(),
        Some(Nbt::Compound(f)) => f
            .iter()
            .filter_map(|(k, v)| match v {
                Nbt::LongArray(a) => Some((id_of(k)?, a.clone().into_boxed_slice())),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// [`parse`] with the switches given: the block count of the sections taken in the index check
/// (`one_pass_count`) or apart; what of the compound is left to memory (`keeping`).
pub(crate) fn parse_with(
    mut root: Nbt,
    data: &VersionData,
    states: &States,
    h: Height,
    one_pass_count: bool,
    keeping: DiskKeeping,
) -> Result<Chunk, Skip> {
    // The version before the status: an old chunk not converted (see [`upgrade`]) is never read
    // as unfinished, which would have it generated again over the player's terrain.
    let version = int(&root, "DataVersion").unwrap_or(-1);
    if version < i64::from(DATA_VERSION) {
        return Err(Skip::OldVersion(version));
    }
    let status = root.get("Status").and_then(Nbt::as_str).unwrap_or("");
    if status.strip_prefix("minecraft:").unwrap_or(status) != "full" {
        return Err(Skip::NotFull(status.to_owned()));
    }
    let corrupt = Skip::Corrupt;
    let x = int(&root, "xPos").ok_or_else(|| corrupt("xPos".into()))? as i32;
    let z = int(&root, "zPos").ok_or_else(|| corrupt("zPos".into()))? as i32;
    let n = h.sections;
    let mut read = ReadChunk::new(data, states, h, one_pass_count);
    let mut disk_sections = if keeping.slim {
        read.read_sections_apart(chunk_disk::take_list(&mut root, "sections"), keeping.drop_rebuildable)?
    } else {
        read.read_sections_in_root(&mut root)?;
        Vec::new()
    };
    if read.lossy {
        // Never rewritten: nothing to keep for the save.
        disk_sections.iter_mut().for_each(|d| *d = DiskSection::default());
    }
    // With height rules, the live maps are completed below and the save writes them all.
    let heightmaps = read_heightmaps(&mut root, keeping.slim && !states.heightmap_rules.is_empty());
    let mut block_entities = if keeping.no_duplicate_block_entities {
        chunk_disk::take_list(&mut root, "block_entities")
    } else {
        list(root.get("block_entities")).to_vec()
    };
    block_entities.iter_mut().for_each(crate::loot::be::settle_read);
    let light_on = int(&root, "isLightOn") == Some(1);
    let inhabited_time = int(&root, "InhabitedTime").unwrap_or(0);
    let mut c = Chunk {
        x,
        z,
        sections: read.sections,
        sky: read.sky,
        block: read.block,
        light_on,
        light_read: light_on,
        light_before: None,
        heightmaps,
        block_entities,
        inhabited_time,
        root,
        disk_sections,
        lossy: read.lossy,
        changed: vec![false; n],
        biomes_changed: vec![false; n],
        dirty: false,
    };
    c.prime_heightmaps(&states.heightmap_rules, states.air_state, h);
    if keeping.slim && c.live_heightmaps(h) {
        chunk_disk::empty_compound(&mut c.root, "Heightmaps");
    }
    Ok(c)
}

#[cfg(test)]
mod light_layer_tests {
    use super::*;

    /// A saved layer reads back with the same bytes either way; only all-0 and all-15 ones are
    /// shared, and only when interned.
    #[test]
    fn saved_layers_read_back_and_uniform_ones_shared() {
        let mut lit = vec![0u8; LIGHT_BYTES];
        lit[2047] = 0x10;
        for bytes in [vec![0u8; LIGHT_BYTES], vec![0xff; LIGHT_BYTES], lit, vec![0x5a; LIGHT_BYTES]] {
            let uniform = bytes.iter().all(|&b| b == bytes[0]) && (bytes[0] == 0 || bytes[0] == 0xff);
            let nbt = Nbt::ByteArray(bytes.clone());
            for (intern, one_copy) in [(false, false), (true, false), (false, true), (true, true)] {
                let got = read_light_layer_with(Some(&nbt), intern, one_copy).unwrap().unwrap();
                assert!(got[..] == bytes[..], "first byte {:#x}, interned {intern}: bytes changed", bytes[0]);
                let shared = Arc::ptr_eq(&got, &rc_world::zero_layer()) || Arc::ptr_eq(&got, &rc_world::full_layer());
                assert_eq!(shared, intern && uniform, "first byte {:#x}, interned {intern}", bytes[0]);
            }
        }
        for one_copy in [false, true] {
            assert_eq!(read_light_layer_with(None, true, one_copy), Ok(None));
            assert!(read_light_layer_with(Some(&Nbt::ByteArray(vec![0; 10])), true, one_copy).is_err());
        }
    }
}

#[cfg(test)]
mod saved_biome_cell_tests {
    use super::*;

    const H: Height = Height { min_y: -64, sections: 24 };

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    fn section(y: i8, biomes: Nbt) -> Nbt {
        Nbt::Compound(vec![("Y".into(), Nbt::Byte(y)), ("biomes".into(), biomes)])
    }

    fn single(name: &str) -> Nbt {
        Nbt::Compound(vec![("palette".into(), Nbt::List(vec![text(name)]))])
    }

    /// Two biomes, one bit per cell: the cells whose bit is set in `pattern` hold the second.
    fn two_biomes(first: &str, second: &str, pattern: i64) -> Nbt {
        Nbt::Compound(vec![
            ("palette".into(), Nbt::List(vec![text(first), text(second)])),
            ("data".into(), Nbt::LongArray(vec![pattern])),
        ])
    }

    fn chunk_root(status: &str, sections: Vec<Nbt>) -> Nbt {
        Nbt::Compound(vec![
            ("Status".into(), text(status)),
            ("DataVersion".into(), Nbt::Int(DATA_VERSION)),
            ("xPos".into(), Nbt::Int(3)),
            ("zPos".into(), Nbt::Int(-2)),
            ("sections".into(), Nbt::List(sections)),
        ])
    }

    /// The cell as the whole chunk read and converted gives it.
    fn whole_read(root: &Nbt, data: &VersionData, states: &States, section_y: i32, cell: usize) -> Option<u32> {
        let mut root = root.clone();
        upgrade(&mut root, "minecraft:overworld", None).ok()?;
        let chunk = parse(root, data, states, H).ok()?;
        Some(chunk.sections[(section_y - H.min_section()) as usize].biomes.get(cell))
    }

    /// Every cell of every height reads the same alone as from the whole chunk: packed and single
    /// containers, two sections at one height (the last wins), a missing section, an unknown biome,
    /// an unfinished chunk, a broken container, another chunk's position.
    #[test]
    fn a_cell_read_alone_matches_the_whole_chunk() {
        let Some(data) = rc_testdata::version_data() else { return };
        let biomes = ["minecraft:plains", "minecraft:desert", "minecraft:forest"].map(String::from).to_vec();
        let states = States::new(&data, biomes);
        let broken = Nbt::Compound(vec![
            ("palette".into(), Nbt::List(vec![text("minecraft:plains"), text("minecraft:desert")])),
            ("data".into(), Nbt::LongArray(vec![0, 0])),
        ]);
        let sections = vec![
            section(-4, single("minecraft:desert")),
            section(0, two_biomes("minecraft:plains", "minecraft:desert", 0x5a5a_0f0f_3c3c_ff00)),
            section(1, single("minecraft:desert")),
            section(1, single("minecraft:forest")),
            section(3, single("minecraft:unknown_biome")),
        ];
        // Faults elsewhere than the cell read: they make the full read skip the whole chunk.
        let with = |fault: Nbt| {
            let mut faulty = sections.clone();
            faulty.push(fault);
            chunk_root("minecraft:full", faulty)
        };
        let block = |name: &str| Nbt::Compound(vec![("Name".into(), text(name))]);
        let mut words = vec![0i64; 256];
        words[100] = 0xf; // index 15 of a palette of three
        let index_outside = Nbt::Compound(vec![
            (
                "palette".into(),
                Nbt::List(vec![block("minecraft:stone"), block("minecraft:dirt"), block("minecraft:air")]),
            ),
            ("data".into(), Nbt::LongArray(words)),
        ]);
        let cases = [
            ("complete", chunk_root("minecraft:full", sections.clone())),
            ("unfinished", chunk_root("minecraft:features", sections.clone())),
            ("broken biome container", with(section(0, broken.clone()))),
            ("section without Y", with(Nbt::Compound(vec![("biomes".into(), single("minecraft:desert"))]))),
            (
                "light of a wrong size",
                with(Nbt::Compound(vec![("Y".into(), Nbt::Byte(5)), ("SkyLight".into(), Nbt::ByteArray(vec![0; 10]))])),
            ),
            (
                "block index outside the palette",
                with(Nbt::Compound(vec![("Y".into(), Nbt::Byte(6)), ("block_states".into(), index_outside)])),
            ),
        ];
        let mut answers = std::collections::BTreeSet::new();
        for (label, root) in cases {
            for section_y in H.min_section()..H.min_section() + H.sections as i32 {
                for cell in 0..SECTION_BIOMES {
                    let alone = saved_biome_cell(root.clone(), section_y, cell, &states, H, "minecraft:overworld", None);
                    let whole = whole_read(&root, &data, &states, section_y, cell);
                    assert_eq!(alone, whole, "{label}, section {section_y}, cell {cell}");
                    answers.insert(alone);
                }
            }
        }
        assert!(answers.len() >= 4, "several biomes and no answer: {answers:?}");
        assert!(saved_biome_cell(with(section(0, broken.clone())), -4, 0, &states, H, "minecraft:overworld", None).is_none(), "skipped");
    }
}

#[cfg(test)]
mod heightmap_tests {
    use super::*;
    use crate::states::States;

    fn setup() -> Option<(VersionData, States)> {
        let data = rc_testdata::version_data()?;
        let regs = crate::registries::load(&crate::registries::client_jar(&data)?, &data).ok()?;
        let tags: hashbrown::HashMap<String, Vec<u32>> = regs
            .tags
            .iter()
            .find(|(r, _)| r == "minecraft:block")
            .map(|(_, t)| {
                t.iter()
                    .map(|(n, ids)| {
                        let mut v: Vec<u32> = ids.iter().map(|&i| i as u32).collect();
                        v.sort_unstable();
                        (n.clone(), v)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let states = States::new(&data, vec!["minecraft:plains".into()]).with_heightmap_rules(&data, &tags);
        Some((data, states))
    }

    const H: Height = Height { min_y: -64, sections: 24 };

    fn state(data: &VersionData, name: &str) -> u32 {
        data.blocks.iter().find(|b| b.name == name).unwrap().default_state
    }

    fn set(c: &mut Chunk, data: &VersionData, states: &States, x: usize, y: i32, z: usize, s: u32) {
        let ly = (y - H.min_y) as usize;
        let idx = rc_world::block_index(x, ly & 15, z) as u16;
        if c.sections[ly >> 4].blocks.get(idx as usize) == s {
            return;
        }
        c.sections[ly >> 4].set_blocks(&[(idx, s)], data.state_bits() as u8, |v| states.is_air(v));
        c.update_heightmaps(x, y, z, s, &states.heightmap_rules, H);
        c.changed[ly >> 4] = true;
    }

    fn flat(data: &VersionData, states: &States) -> Chunk {
        let mut c = Chunk {
            x: 0,
            z: 0,
            sections: (0..H.sections).map(|_| Section::empty(states.air_state, 0)).collect(),
            sky: vec![None; H.sections + 2],
            block: vec![None; H.sections + 2],
            light_on: true,
            light_read: false,
            light_before: None,
            heightmaps: Vec::new(),
            block_entities: Vec::new(),
            inhabited_time: 0,
            root: Nbt::Compound(vec![("Status".into(), Nbt::String("minecraft:full".into()))]),
            disk_sections: Vec::new(),
            lossy: false,
            changed: vec![false; H.sections],
            biomes_changed: vec![false; H.sections],
            dirty: false,
        };
        let layers =
            ["minecraft:bedrock", "minecraft:stone", "minecraft:stone", "minecraft:stone", "minecraft:grass_block"];
        for (i, n) in layers.iter().enumerate() {
            let s = state(data, n);
            for z in 0..16 {
                for x in 0..16 {
                    let ly = i;
                    let idx = rc_world::block_index(x, ly, z) as u16;
                    c.sections[0].set_blocks(&[(idx, s)], data.state_bits() as u8, |v| states.is_air(v));
                }
            }
        }
        c.prime_heightmaps(&states.heightmap_rules, states.air_state, H);
        c
    }

    fn height(c: &Chunk, id: i32, x: usize, z: usize) -> i32 {
        let (_, l) = c.heightmaps.iter().find(|(k, _)| *k == id).unwrap();
        hm_get(l, z * 16 + x, heightmap_bits(H)) + H.min_y
    }

    fn reprimed(c: &Chunk, states: &States) -> Vec<(i32, Box<[i64]>)> {
        let mut f = c.clone();
        f.heightmaps.clear();
        f.prime_heightmaps(&states.heightmap_rules, states.air_state, H);
        f.heightmaps.sort_by_key(|(k, _)| *k);
        f.heightmaps
    }

    /// The rules follow the tags and fluids of the game.
    #[test]
    fn rules_follow_tags_and_fluids() {
        let Some((data, states)) = setup() else { return };
        let r = |n: &str| states.heightmap_rules[state(&data, n) as usize];
        assert_eq!(r("minecraft:air"), 0);
        assert_eq!(r("minecraft:cave_air"), 0);
        assert_eq!(r("minecraft:stone"), HM_NOT_AIR | HM_MATERIAL_MOTION | HM_MOTION | HM_MOTION_NO_LEAVES);
        assert_eq!(r("minecraft:oak_leaves"), HM_NOT_AIR | HM_MATERIAL_MOTION | HM_MOTION);
        assert_eq!(r("minecraft:water"), HM_NOT_AIR | HM_MOTION | HM_MOTION_NO_LEAVES);
        assert_eq!(r("minecraft:torch"), HM_NOT_AIR);
    }

    /// Placement of a roof then removal: the maps follow like the game (the roof shelters, its removal
    /// goes back down to the highest "opaque" cell for each map).
    #[test]
    fn roof_updates_live_heightmaps() {
        let Some((data, states)) = setup() else { return };
        let mut c = flat(&data, &states);
        assert_eq!(height(&c, 4, 3, 3), -59);
        set(&mut c, &data, &states, 3, 10, 3, state(&data, "minecraft:oak_leaves"));
        assert_eq!(height(&c, 4, 3, 3), 11, "motion blocking");
        assert_eq!(height(&c, 5, 3, 3), -59, "no leaves");
        assert_eq!(height(&c, 1, 3, 3), 11, "surface");
        set(&mut c, &data, &states, 3, 20, 3, state(&data, "minecraft:torch"));
        assert_eq!(height(&c, 1, 3, 3), 21);
        assert_eq!(height(&c, 4, 3, 3), 11);
        set(&mut c, &data, &states, 3, 20, 3, states.air_state);
        assert_eq!(height(&c, 1, 3, 3), 11);
        set(&mut c, &data, &states, 3, 10, 3, states.air_state);
        assert_eq!(height(&c, 4, 3, 3), -59);
        assert_eq!(height(&c, 1, 3, 3), -59);
    }

    /// Sequence of random placements: the live maps equal a fresh priming.
    #[test]
    fn random_edits_match_fresh_priming() {
        let Some((data, states)) = setup() else { return };
        let mut c = flat(&data, &states);
        let palette = [
            "minecraft:stone",
            "minecraft:air",
            "minecraft:water",
            "minecraft:oak_leaves",
            "minecraft:torch",
            "minecraft:glass",
            "minecraft:cave_air",
            "minecraft:short_grass",
        ]
        .map(|n| state(&data, n));
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for step in 0..20_000 {
            // Columns grouped to multiply removals at the top.
            let (x, z) = (next(3) as usize, next(3) as usize);
            let y = -64 + next(40) as i32;
            let s = palette[next(palette.len() as u64) as usize];
            set(&mut c, &data, &states, x, y, z, s);
            if step % 500 == 0 {
                let mut live = c.heightmaps.clone();
                live.sort_by_key(|(k, _)| *k);
                assert_eq!(live, reprimed(&c, &states), "step {step}");
            }
        }
    }

    /// On write, a modified chunk keeps its current maps (no further recompute needed).
    #[test]
    fn encode_keeps_current_heightmaps() {
        let Some((data, states)) = setup() else { return };
        let mut c = flat(&data, &states);
        set(&mut c, &data, &states, 0, 5, 0, state(&data, "minecraft:stone"));
        let root = c.encode(&data, &states, H, 0).unwrap();
        let maps = root.get("Heightmaps").expect("maps written");
        for (name, id) in
            [("MOTION_BLOCKING", 4), ("WORLD_SURFACE", 1), ("OCEAN_FLOOR", 3), ("MOTION_BLOCKING_NO_LEAVES", 5)]
        {
            let Some(Nbt::LongArray(l)) = maps.get(name) else { panic!("{name}") };
            assert_eq!(hm_get(l, 0, heightmap_bits(H)) + H.min_y, 6, "{name}");
            let _ = id;
        }
    }

    /// Official world (`RUSTCRAFT_SOLO_WORLD`): priming gives back the maps recorded by
    /// the game, to the long, for all full chunks.
    #[test]
    fn priming_matches_official_world() {
        let Some(world) = crate::tests::test_world() else { return };
        let Some((data, states)) = setup() else { return };
        let mut n = 0;
        for name in crate::tests::DIMENSIONS {
            let dim = crate::world::Dimension::new(&world, name, crate::dimension_height(&data, name));
            let h = crate::dimension_height(&data, name);
            for (_, l) in dim.load_everything(&data, &states) {
                let crate::world::Load::Loaded(c) = l else { continue };
                let mut stored = c.heightmaps.clone();
                stored.retain(|(k, _)| LIVE_HEIGHTMAPS.iter().any(|(id, _)| id == k));
                stored.sort_by_key(|(k, _)| *k);
                let mut f = (*c).clone();
                f.heightmaps.clear();
                f.prime_heightmaps(&states.heightmap_rules, states.air_state, h);
                f.heightmaps.sort_by_key(|(k, _)| *k);
                assert_eq!(stored, f.heightmaps, "{name} ({}, {})", c.x, c.z);
                n += 1;
            }
        }
        eprintln!("{n} chunks: primed maps = maps of the game");
        assert!(n > 0);
    }

    /// Official world (`RUSTCRAFT_SOLO_WORLD`), read with the process's light switch: each
    /// light layer read keeps the saved bytes, and the light packets (empty mask or not) and the
    /// saved compound of each chunk are the same as those of a copy whose layers are all
    /// separate allocations. With interning on (default), uniform layers must be found shared.
    #[test]
    fn model_world_light_unchanged_by_shared_layers() {
        let Some(world) = crate::tests::test_world() else { return };
        let Some((data, states)) = setup() else { return };
        let (zero, full) = (rc_world::zero_layer(), rc_world::full_layer());
        let (mut chunks, mut layers, mut shared) = (0usize, 0usize, 0usize);
        for name in crate::tests::DIMENSIONS {
            let h = crate::dimension_height(&data, name);
            let dim = crate::world::Dimension::new(&world, name, h);
            for (rx, rz) in dim.regions() {
                let path = dim.region_dir().join(format!("r.{rx}.{rz}.mca"));
                let mut region = crate::region::RegionFile::open(&path, false).expect("region");
                let present: Vec<usize> = region.present().collect();
                for i in present {
                    let (x, z) = ((rx << 5) + (i & 31) as i32, (rz << 5) + (i >> 5) as i32);
                    let Ok(Some(bytes)) = region.read(i, x, z) else { continue };
                    let root = crate::nbtio::parse_root(&bytes).expect("chunk NBT");
                    let Ok(c) = parse(root.clone(), &data, &states, h) else { continue };
                    for s in list(root.get("sections")) {
                        let li = (int(s, "Y").unwrap() as i32 - (h.min_section() - 1)) as usize;
                        for (key, got) in [("SkyLight", &c.sky), ("BlockLight", &c.block)] {
                            let saved = match s.get(key) {
                                Some(Nbt::ByteArray(b)) => Some(&b[..]),
                                _ => None,
                            };
                            let read = got.get(li).and_then(|l| l.as_deref()).map(|l| &l[..]);
                            assert!(saved == read, "{name} ({x}, {z}) {key}: bytes changed");
                        }
                    }
                    let mut separate = c.clone();
                    for l in separate.sky.iter_mut().chain(separate.block.iter_mut()).flatten() {
                        layers += 1;
                        shared += usize::from(Arc::ptr_eq(l, &zero) || Arc::ptr_eq(l, &full));
                        *l = Arc::new(**l);
                    }
                    for empty_mask in [false, true] {
                        let sent = crate::server::light_data(&c.sky, &c.block, empty_mask);
                        let sent_separate = crate::server::light_data(&separate.sky, &separate.block, empty_mask);
                        assert!(sent == sent_separate, "{name} ({x}, {z}) light packet, empty mask {empty_mask}");
                    }
                    let saved = c.encode(&data, &states, h, 0);
                    assert!(saved == separate.encode(&data, &states, h, 0), "{name} ({x}, {z}) save");
                    chunks += 1;
                }
            }
        }
        eprintln!("{chunks} chunks, {layers} light layers, {shared} shared");
        assert!(chunks > 100, "{chunks} chunks read");
        if rc_light::uniform_light_interned() {
            assert!(shared > 0, "no uniform layer shared in {layers}");
        }
    }
}

#[cfg(test)]
mod bonus_tests {
    use std::sync::Arc;

    use rc_proto::nbt::Nbt;

    /// Demo worlds for the client captures (`RUSTCRAFT_W12_PREP=<saves folder>`):
    /// `w12-bonus` (gaze set on the bonus chest), `w12-debug`, `w12-void`.
    #[test]
    #[ignore = "capture preparation"]
    fn prep_capture_worlds() {
        let Some(saves) = rc_data::env_str!("RUSTCRAFT_W12_PREP") else { return };
        let saves = std::path::PathBuf::from(saves);
        let data = Arc::new(rc_testdata::version_data().expect("data"));
        let set_spawn = |dir: &std::path::Path, pos: [i32; 3], yaw: f32, pitch: f32| {
            let path = dir.join("level.dat");
            let mut root = crate::nbtio::read_dat(&path).expect("level.dat");
            let d = crate::nbtio::get_mut(&mut root, "Data").unwrap();
            let s = crate::nbtio::get_mut(d, "spawn").unwrap();
            crate::nbtio::set(s, "pos", Nbt::IntArray(pos.to_vec()));
            crate::nbtio::set(s, "yaw", Nbt::Float(yaw));
            crate::nbtio::set(s, "pitch", Nbt::Float(pitch));
            std::fs::write(&path, crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).unwrap();
        };
        let radius0 = vec![("minecraft:respawn_radius".to_owned(), Nbt::Int(0))];
        for (name, preset, mode) in [
            ("w12-bonus", crate::newworld::Preset::Normal, 1),
            ("w12-debug", crate::newworld::Preset::Debug, 3),
            ("w12-void", crate::newworld::Preset::Flat, 1),
        ] {
            let dir = saves.join(name);
            let _ = std::fs::remove_dir_all(&dir);
            let mut w = crate::newworld::NewWorld::new(name);
            w.seed = 7;
            w.preset = preset;
            w.game_mode = mode;
            w.game_rules = radius0.clone();
            w.bonus_chest = name == "w12-bonus";
            if name == "w12-void" {
                w.flat_settings = Some(Nbt::Compound(vec![
                    ("biome".into(), Nbt::String("minecraft:the_void".into())),
                    ("features".into(), Nbt::Byte(1)),
                    ("lakes".into(), Nbt::Byte(0)),
                    (
                        "layers".into(),
                        Nbt::List(vec![Nbt::Compound(vec![
                            ("block".into(), Nbt::String("minecraft:air".into())),
                            ("height".into(), Nbt::Int(1)),
                        ])]),
                    ),
                    ("structure_overrides".into(), Nbt::List(Vec::new())),
                ]));
            }
            crate::newworld::create_world(&dir, &data, &w).expect("creation");
            let level = crate::level::Level::read(&dir).unwrap();
            match name {
                "w12-bonus" => {
                    let h = crate::dimension_height(&data, "minecraft:overworld");
                    let dim = crate::world::Dimension::new(&dir, "minecraft:overworld", h);
                    let states = crate::states::States::new(&data, Vec::new());
                    let s = level.spawn_pos;
                    let loaded = dim.load(&[(s[0] >> 4, s[2] >> 4)], &data, &states);
                    let crate::world::Load::Loaded(c) = &loaded[0].1 else { panic!() };
                    let b = c.block_entities.iter().find(|b| b.get("LootTable").is_some()).unwrap();
                    let p = ["x", "y", "z"].map(|k| super::int(b, k).unwrap() as i32);
                    // Three blocks to the south, gaze towards the north and a bit downwards.
                    set_spawn(&dir, [p[0], p[1] + 1, p[2] + 3], 180.0, 30.0);
                }
                "w12-debug" => set_spawn(&dir, [0, 80, 0], -45.0, 35.0),
                _ => set_spawn(&dir, [8, -60, 20], 180.0, 25.0),
            }
            eprintln!("{name} ready: spawn {:?}", level.spawn_pos);
        }
    }

    /// World created with the bonus chest: a loot chest `spawn_bonus_chest` at the top of a
    /// column of the spawn chunk, torches placed around (central support), lit, and
    /// height maps that count the chest.
    #[test]
    fn bonus_chest_placed_at_spawn() {
        let Some(data) = rc_testdata::version_data() else { return };
        let data = Arc::new(data);
        if crate::registries::client_jar(&data).is_none() {
            return;
        }
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-bonus-{}", std::process::id())));
        let mut w = crate::newworld::NewWorld::new("bonus");
        w.seed = 7;
        w.bonus_chest = true;
        crate::newworld::create_world(&dir, &data, &w).expect("creation");
        let level = crate::level::Level::read(&dir).expect("level.dat");
        let s = level.spawn_pos;
        let h = crate::dimension_height(&data, "minecraft:overworld");
        let dim = crate::world::Dimension::new(&dir, "minecraft:overworld", h);
        let states = crate::states::States::new(&data, Vec::new());
        let col = (s[0] >> 4, s[2] >> 4);
        let loaded = dim.load(&[col], &data, &states);
        let crate::world::Load::Loaded(c) = &loaded[0].1 else { panic!("{:?}", loaded[0].1) };
        let chests: Vec<_> = c
            .block_entities
            .iter()
            .filter(|b| b.get("LootTable").and_then(super::Nbt::as_str) == Some("minecraft:chests/spawn_bonus_chest"))
            .collect();
        assert_eq!(chests.len(), 1, "a single bonus chest");
        let p = [
            super::int(chests[0], "x").unwrap() as i32,
            super::int(chests[0], "y").unwrap() as i32,
            super::int(chests[0], "z").unwrap() as i32,
        ];
        let name = |q: [i32; 3]| -> String {
            let ly = q[1] - h.min_y;
            let st = c.sections[(ly >> 4) as usize].blocks.get(rc_world::block_index(
                (q[0] & 15) as usize,
                (ly & 15) as usize,
                (q[2] & 15) as usize,
            ));
            data.block_of(st).unwrap().name.clone()
        };
        assert_eq!(name(p), "minecraft:chest");
        let (_, mb) = c.heightmaps.iter().find(|(k, _)| *k == 4).expect("map");
        assert_eq!(
            super::hm_get(mb, ((p[2] & 15) * 16 + (p[0] & 15)) as usize, super::heightmap_bits(h)) + h.min_y,
            p[1] + 1
        );
        let torches = [(0, -1), (1, 0), (0, 1), (-1, 0)]
            .iter()
            .filter(|(dx, dz)| (p[0] + dx) >> 4 == col.0 && (p[2] + dz) >> 4 == col.1)
            .filter(|(dx, dz)| name([p[0] + dx, p[1], p[2] + dz]) == "minecraft:torch")
            .count();
        assert!(torches > 0, "torches around the chest");
        let sec = ((p[1] - h.min_y) >> 4) as usize + 1;
        let ly = (p[1] - h.min_y) & 15;
        let bl = c.block[sec].as_ref().expect("block light");
        let i = rc_world::block_index((p[0] & 15) as usize, ly as usize, (p[2] & 15) as usize);
        let level_at = (bl[i / 2] >> ((i & 1) * 4)) & 15;
        assert!(level_at >= 13, "chest lit by the torches: {level_at}");
        // Edge column: the torch of the neighbouring side is placed too (the game generates the neighbour).
        for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            let (tx, tz) = (p[0] + dx, p[2] + dz);
            if (tx >> 4, tz >> 4) == col {
                continue;
            }
            let loaded = dim.load(&[(tx >> 4, tz >> 4)], &data, &states);
            let crate::world::Load::Loaded(n) = &loaded[0].1 else { panic!("neighbour not full at {tx},{tz}") };
            let at = |y: i32| {
                let ly = y - h.min_y;
                n.sections[(ly >> 4) as usize].blocks.get(rc_world::block_index(
                    (tx & 15) as usize,
                    (ly & 15) as usize,
                    (tz & 15) as usize,
                ))
            };
            let supports = data.sim.get(at(p[1] - 1) as usize).is_some_and(|v| v & rc_data::sim_bits::CENTER_UP != 0);
            if supports {
                assert_eq!(data.block_of(at(p[1])).unwrap().name, "minecraft:torch", "neighbouring torch at {tx},{tz}");
            }
        }
        eprintln!("bonus chest at {p:?}, {torches} torches, light {level_at}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod disk_encode_tests {
    use rc_proto::nbt::Nbt;
    use rc_world::{Container, SECTION_BIOMES, SECTION_BLOCKS};

    use crate::lan::encode::container_tests::{biome_sections, block_sections};

    fn entry(v: u32) -> Nbt {
        Nbt::Int(v as i32)
    }

    /// Disk encoder on raw indices: same NBT as the old one, on canonical palettes or
    /// not, indices outside the palette, direct, and beyond 256 values (fallback).
    #[test]
    fn remap_writes_the_reference_nbt() {
        for c in block_sections() {
            assert_eq!(
                super::encode_container_remap(&c, SECTION_BLOCKS, true, entry),
                super::encode_container_reference(&c, SECTION_BLOCKS, true, entry),
                "{c:?}"
            );
        }
        for c in biome_sections() {
            assert_eq!(
                super::encode_container_remap(&c, SECTION_BIOMES, false, entry),
                super::encode_container_reference(&c, SECTION_BIOMES, false, entry),
                "{c:?}"
            );
        }
    }

    /// Widening at repack (`REPACK_WIDEN`): the memory palette differs, the save does not.
    #[test]
    fn widen_keeps_disk_bytes() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut r = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut differed = 0;
        for distinct in [1u32, 3, 15, 16, 60, 200] {
            let values: Vec<u32> = (0..4096u32).map(|i| (i * 7919) % distinct).collect();
            let mut a = Container::pack_reference(&values, 4, 8, 15);
            let mut b = a.clone();
            for step in 0..3000 {
                let (i, v) = (r(4096) as usize, r(u64::from(distinct) * 2 + 30) as u32);
                a.set_with(i, v, 4, 8, 15, true, false);
                b.set_with(i, v, 4, 8, 15, true, true);
                if step % 100 == 0 {
                    differed += usize::from(a != b);
                    let reference = |c: &Container| super::encode_container_reference(c, SECTION_BLOCKS, true, entry);
                    let remap = |c: &Container| super::encode_container_remap(c, SECTION_BLOCKS, true, entry);
                    assert_eq!(reference(&a), reference(&b));
                    assert_eq!(remap(&a), remap(&b));
                    assert_eq!(remap(&b), reference(&a));
                }
            }
        }
        assert!(differed > 10, "widening was almost never used: {differed}");
    }

    /// Micro-bench (`cargo test --release -p rc-sim chunk::disk_encode_tests::bench -- --ignored
    /// --nocapture`): µs per block section, old disk encoder against raw indices,
    /// 1 thread then 2, 4… up to the number of logical cores.
    #[test]
    #[ignore = "micro-bench"]
    fn bench() {
        use std::hint::black_box;
        use std::time::Instant;
        let list = block_sections();
        type Enc = fn(&Container) -> Nbt;
        let encs: [(&str, Enc); 2] = [
            ("old", |c| super::encode_container_reference(c, SECTION_BLOCKS, true, entry)),
            ("remap", |c| super::encode_container_remap(c, SECTION_BLOCKS, true, entry)),
        ];
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        for (en, f) in encs {
            let mut line = format!("disk {en:7}");
            let mut threads = 1;
            while threads <= cores {
                let reps = 20usize;
                let mut best = f64::MAX;
                for _ in 0..5 {
                    let t = Instant::now();
                    std::thread::scope(|s| {
                        for _ in 0..threads {
                            s.spawn(|| {
                                for _ in 0..reps {
                                    for c in &list {
                                        black_box(f(c));
                                    }
                                }
                            });
                        }
                    });
                    best = best.min(t.elapsed().as_secs_f64() * 1e6 / (reps * list.len() * threads) as f64);
                }
                line += &format!("  {threads}t {best:.2}");
                threads *= 2;
            }
            eprintln!("{line} µs/section ({} sections)", list.len());
        }
    }
}
