//! Rules on the chunk's height, biomes and ticks: 2832 (second rule), 2838, 2841 to 2843.

use std::borrow::Cow;
use std::iter::repeat_n;

use crate::ranges::packed::{bits_for, pack_aligned, unpack_aligned};
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    fallible_rule(2832, 0, Kind::Chunk, new_height).nth(1).layouts(&[Kind::Chunk]),
    rule(2838, 0, Kind::Biome, |biome, _| rename_id(biome, BIOMES_OF_1_18)),
    rule(2841, 0, Kind::Chunk, ticks_of_unfinished_chunks),
    rule(2842, 0, Kind::Chunk, level_into_root).layouts(&[Kind::Chunk]),
    rule(2843, 0, Kind::Chunk, ticks_of_neighbors),
    rule(2843, 0, Kind::Biome, |biome, _| rename_id(biome, DEEP_WARM_OCEAN)).nth(1),
];

const AIR: &str = "minecraft:air";

// ---- Lists and numbers ----

/// The elements of a list, or of a number array; none for anything else.
fn elements(value: Option<&Nbt>) -> Cow<'_, [Nbt]> {
    match value {
        Some(Nbt::List(items)) => Cow::Borrowed(items),
        Some(array @ (Nbt::ByteArray(_) | Nbt::IntArray(_) | Nbt::LongArray(_))) => {
            let mut list = array.clone();
            array_to_list(&mut list);
            if let Nbt::List(items) = list { Cow::Owned(items) } else { Cow::Owned(Vec::new()) }
        }
        _ => Cow::Owned(Vec::new()),
    }
}

/// The numbers of an array, or of a list of nothing else; `None` for anything else.
fn longs(value: &Nbt) -> Option<Cow<'_, [i64]>> {
    let items = match value {
        Nbt::LongArray(words) => return Some(Cow::Borrowed(words)),
        Nbt::List(_) | Nbt::ByteArray(_) | Nbt::IntArray(_) => elements(Some(value)),
        _ => return None,
    };
    items.iter().map(as_i64).collect::<Option<Vec<i64>>>().map(Cow::Owned)
}

// ---- 2832: the height ----

/// 2832: the overworld gets 4 sections under its lowest one and 4 above its highest, and what is
/// counted in sections or in blocks from the bottom moves up; every section holds its own biomes,
/// and its blocks in a container. In a world of the normal generator, a chunk with bedrock at its
/// old bottom goes back to the first status, its underground being still to make.
fn new_height(chunk: &mut Nbt, step: &Step<'_>) -> Fixed {
    let path = &["Level", "Sections"];
    step.write_out(Kind::Chunk, chunk, path)?;
    let Some(level) = field_mut(chunk, "Level") else { return Ok(()) };
    let overworld = step.dimension == Some("minecraft:overworld");
    let (biomes, already_high) = biomes_by_section(level.get("Biomes"), overworld)?;
    remove(level, "Biomes");
    let lowest = if overworld { -4 } else { 0 };
    let sections = list_mut(level, "Sections");
    let old = sections.map(|sections| convert_sections(sections, lowest, &biomes)).unwrap_or_default();
    if overworld {
        correct_status(level, &old);
    }
    if overworld && !already_high {
        raise_height_maps(level);
        for lists in ["LiquidsToBeTicked", "PostProcessing", "ToBeTicked"] {
            pad_lists_by_section(level, lists);
        }
        move_carving_masks(level, 24, 4)?;
        move_upgrade_sections(level);
        if step.generator == Some("minecraft:noise") {
            prepare_blending(level, old.bottom.as_ref());
        }
    } else {
        move_carving_masks(level, biomes.len(), 0)?;
    }
    step.read_again(Kind::Chunk, chunk, path)
}

/// The biomes of each section of the new height, from the lowest one, and whether the chunk had
/// that height already (from a snapshot).
fn biomes_by_section(old: Option<&Nbt>, overworld: bool) -> Result<(Vec<Nbt>, bool), &'static str> {
    // Only the low 8 bits of a number count.
    let old: Vec<u8> = old.and_then(longs).unwrap_or_default().iter().map(|&number| number as u8).collect();
    match (old.len(), overworld) {
        (1536, true) => Ok((old.chunks(64).map(biome_container).collect(), true)),
        (1536, false) => Err("biomes for 24 sections in a dimension of 16"),
        (1024, false) => Ok((old.chunks(64).map(biome_container).collect(), false)),
        (1024, true) => {
            // The lowest layer of biomes, then the highest one, over a whole section each.
            let below = biome_container(&old[..16].repeat(4));
            let above = biome_container(&old[1008..].repeat(4));
            let kept = old.chunks(64).map(biome_container);
            Ok((repeat_n(below, 4).chain(kept).chain(repeat_n(above, 4)).collect(), false))
        }
        _ => {
            let plains = compound([("palette", Nbt::List(vec![text("minecraft:plains")]))]);
            Ok((vec![plains; if overworld { 24 } else { 16 }], false))
        }
    }
}

/// A section's biomes from its 64 old numbers: one entry per number, even when two of them have
/// the same name.
fn biome_container(numbers: &[u8]) -> Nbt {
    let mut palette: Vec<u8> = Vec::new();
    let mut indices: Vec<u32> = Vec::with_capacity(numbers.len());
    for number in numbers {
        let at = palette.iter().position(|known| known == number).unwrap_or(palette.len());
        if at == palette.len() {
            palette.push(*number);
        }
        indices.push(at as u32);
    }
    let names = palette.iter().map(|&number| text(format!("minecraft:{}", biome_of_number(number)))).collect();
    let mut container = compound([("palette", Nbt::List(names))]);
    if palette.len() > 1 {
        set(&mut container, "data", Nbt::LongArray(pack_aligned(&indices, bits_for(palette.len(), 0))));
    }
    container
}

fn biome_of_number(number: u8) -> &'static str {
    let known = BIOME_NUMBERS.binary_search_by_key(&number, |&(known, _)| known);
    known.map_or("plains", |at| BIOME_NUMBERS[at].1)
}

/// What the chunk's old sections tell of how far it was generated.
#[derive(Default)]
struct OldBlocks {
    /// There is a block other than air.
    ground: bool,
    /// There is a block that the bare ground is not made of.
    decoration: bool,
    /// The lowest layer of the old height.
    bottom: Option<BottomLayer>,
}

/// Converts the sections of a chunk and adds the missing ones, from `lowest` up.
fn convert_sections(sections: &mut Vec<Nbt>, lowest: i32, biomes: &[Nbt]) -> OldBlocks {
    let air_container = || compound([("palette", Nbt::List(vec![air()]))]);
    let mut old = OldBlocks::default();
    let mut present = Vec::with_capacity(sections.len());
    for section in sections.iter_mut() {
        let y = int_or(section, "Y", 0);
        let (palette, data) = (remove(section, "Palette"), remove(section, "BlockStates"));
        for state in elements(palette.as_ref()).iter() {
            let name = text_or(state, "Name", AIR);
            old.ground |= name != AIR;
            old.decoration |= !BARE_GROUND.contains(&name);
        }
        let blocks = match (palette, data) {
            (Some(palette), Some(data)) => block_container(palette, data),
            _ => air_container(),
        };
        if int_or(section, "Y", i32::MAX) == 0 {
            old.bottom = Some(BottomLayer::of(&blocks));
        }
        // A section out of the height holds light only.
        if let Some(biomes) = usize::try_from(y.wrapping_sub(lowest)).ok().and_then(|at| biomes.get(at)) {
            set(section, "biomes", biomes.clone());
        }
        set(section, "block_states", blocks);
        present.push(y);
    }
    for (y, biomes) in (lowest..).zip(biomes) {
        if !present.contains(&y) {
            let fields = [("Y", Nbt::Int(y)), ("block_states", air_container()), ("biomes", biomes.clone())];
            sections.push(compound(fields));
        }
    }
    old
}

fn air() -> Nbt {
    compound([("Name", text(AIR))])
}

/// A section's block states and their data in one container. The new format finds the width of the
/// indices from the size of the palette: air is added to one too small for its data.
fn block_container(mut palette: Nbt, data: Nbt) -> Nbt {
    let len = if let Nbt::List(states) = &palette { states.len() } else { 0 };
    if len == 1 {
        return compound([("palette", palette)]);
    }
    let bits = longs(&data).map_or(0, |words| words.len() / 64);
    // No section was ever saved with more than 12 bits. The game has no limit, here 16: each bit
    // more doubles the palette, and a few thousand words would fill the memory.
    if bits > bits_for(len, 0) as usize && bits <= 16 {
        let mut states = if let Nbt::List(states) = palette { states } else { Vec::new() };
        states.resize((1 << (bits - 1)) + 1, air());
        palette = Nbt::List(states);
    }
    compound([("palette", palette), ("data", data)])
}

/// The blocks of a section's container, to look some up.
struct Blocks<'a> {
    palette: &'a [Nbt],
    data: Cow<'a, [i64]>,
}

impl<'a> Blocks<'a> {
    fn of(container: &'a Nbt) -> Blocks<'a> {
        let palette: &[Nbt] = if let Some(Nbt::List(states)) = container.get("palette") { states } else { &[] };
        Blocks { palette, data: container.get("data").and_then(longs).unwrap_or_default() }
    }

    /// The state of the block at `y * 256 + z * 16 + x`, if there is one.
    fn at(&self, index: usize) -> Option<&'a Nbt> {
        if self.palette.len() < 2 {
            return self.palette.first();
        }
        let bits = bits_for(self.palette.len(), 4) as usize;
        let per_word = 64 / bits;
        let word = *self.data.get(index / per_word)? as u64;
        self.palette.get((word >> (index % per_word * bits)) as usize & ((1 << bits) - 1))
    }
}

/// The lowest layer of blocks of the old height.
struct BottomLayer {
    /// A bit per column (`z * 16 + x`), set where the block is air.
    air: [i64; 4],
    bedrock: bool,
}

impl BottomLayer {
    fn of(container: &Nbt) -> BottomLayer {
        let blocks = Blocks::of(container);
        let mut layer = BottomLayer { air: [0; 4], bedrock: false };
        for column in 0..256 {
            match blocks.at(column).map(|state| text_or(state, "Name", "")) {
                Some(AIR) => layer.air[column / 64] |= 1 << (column % 64),
                Some("minecraft:bedrock") => layer.bedrock = true,
                _ => {}
            }
        }
        layer
    }
}

/// Before the surface step, the status is worked out again from the blocks there are.
fn correct_status(level: &mut Nbt, old: &OldBlocks) {
    let Some(status) = field_mut(level, "Status") else { return };
    let name = status.as_str().unwrap_or("empty");
    if SURFACE_AND_LATER.contains(&name) {
        return;
    }
    let corrected = if old.decoration {
        "liquid_carvers"
    } else if name == "noise" || old.ground {
        "noise"
    } else if name == "biomes" {
        "structure_references"
    } else {
        return;
    };
    *status = text(corrected);
}

/// Heights are counted from the new bottom, 64 blocks lower.
fn raise_height_maps(level: &mut Nbt) {
    let Some(maps) = field_mut(level, "Heightmaps") else { return };
    for name in HEIGHT_MAPS {
        if let Some(map) = field_mut(maps, name) {
            *map = raised(map);
        }
    }
}

/// A height map, 7 heights of 9 bits per word, with 64 blocks more under it. 0 is no height.
fn raised(map: &Nbt) -> Nbt {
    let words = longs(map).unwrap_or_default();
    let mut heights = unpack_aligned(&words, 9, words.len() * 7);
    for height in heights.iter_mut().filter(|height| **height != 0) {
        *height = (*height + 64).min(511);
    }
    Nbt::LongArray(pack_aligned(&heights, 9))
}

/// A field with one list per section gets 4 empty ones before and after, unless it has the 24
/// already; it is created when missing.
fn pad_lists_by_section(level: &mut Nbt, name: &str) {
    let lists = elements(level.get(name));
    if lists.len() == 24 {
        return;
    }
    let empty = || repeat_n(Nbt::List(Vec::new()), 4);
    let padded = empty().chain(lists.into_owned()).chain(empty()).collect();
    set(level, name, Nbt::List(padded));
}

/// Carving masks, a bit per block, go from bytes to words: 64 per section, for `sections` of them,
/// `below` of which are under what the mask had. The compound is created when missing.
fn move_carving_masks(level: &mut Nbt, sections: usize, below: usize) -> Fixed {
    let Some(Nbt::Compound(masks)) = child_mut(level, "CarvingMasks") else { return Ok(()) };
    let word = |bytes: &[i64]| bytes.iter().rev().fold(0i64, |word, &byte| (word << 8) | (byte & 0xFF));
    for (_, mask) in masks {
        let old: Vec<i64> = longs(mask).unwrap_or_default().chunks(8).map(word).collect();
        let len = old.iter().rposition(|&word| word != 0).map_or(0, |last| last + 1);
        let mut new = vec![0i64; 64 * sections];
        let place = new.get_mut(64 * below..64 * below + len).ok_or("a carving mask higher than its chunk")?;
        place.copy_from_slice(&old[..len]);
        *mask = Nbt::LongArray(new);
    }
    Ok(())
}

/// The sections whose blocks an older conversion left to update are counted from the new bottom.
fn move_upgrade_sections(level: &mut Nbt) {
    let Some(indices) = field_mut(level, "UpgradeData").and_then(|data| field_mut(data, "Indices")) else { return };
    let mut moved = compound([]);
    if let Nbt::Compound(entries) = indices {
        for (key, blocks) in entries.drain(..) {
            if let Ok(section) = key.parse::<i32>() {
                set(&mut moved, &section.wrapping_add(4).to_string(), blocks);
            }
        }
    }
    *indices = moved;
}

/// The new terrain around the chunk is to blend with its own, and the chunk itself to be generated
/// again under its old bottom, up to the status it had, when it has bedrock there.
fn prepare_blending(level: &mut Nbt, bottom: Option<&BottomLayer>) {
    let Some(status) = level.get("Status").cloned() else { return };
    let name = status.as_str().unwrap_or("");
    if name == "empty" {
        return;
    }
    let noise = name == "noise";
    let has_terrain = noise || SURFACE_AND_LATER.contains(&name);
    set(level, "blending_data", compound([("old_noise", Nbt::Byte(i8::from(has_terrain)))]));
    let Some(bottom) = bottom else { return };
    if (noise || bottom.bedrock) && bottom.air != [-1; 4] {
        let target = if name == "full" { text("heightmaps") } else { status.clone() };
        let len = bottom.air.iter().rposition(|&word| word != 0).map_or(0, |last| last + 1);
        let missing = Nbt::LongArray(bottom.air[..len].to_vec());
        set(level, "below_zero_retrogen", compound([("target_status", target), ("missing_bedrock", missing)]));
        set(level, "Status", text("empty"));
    }
    set(level, "isLightOn", Nbt::Byte(0));
}

const HEIGHT_MAPS: [&str; 7] = [
    "WORLD_SURFACE_WG",
    "WORLD_SURFACE",
    "WORLD_SURFACE_IGNORE_SNOW",
    "OCEAN_FLOOR_WG",
    "OCEAN_FLOOR",
    "MOTION_BLOCKING",
    "MOTION_BLOCKING_NO_LEAVES",
];

/// The statuses of a chunk whose surface is made. As in the files of the time, without namespace.
const SURFACE_AND_LATER: &[&str] =
    &["surface", "carvers", "liquid_carvers", "features", "light", "spawn", "heightmaps", "full"];

/// The blocks a chunk can have before anything is added to its ground.
const BARE_GROUND: &[&str] = &[
    AIR,
    "minecraft:basalt",
    "minecraft:bedrock",
    "minecraft:blackstone",
    "minecraft:calcite",
    "minecraft:cave_air",
    "minecraft:coarse_dirt",
    "minecraft:crimson_nylium",
    "minecraft:dirt",
    "minecraft:end_stone",
    "minecraft:grass_block",
    "minecraft:gravel",
    "minecraft:ice",
    "minecraft:lava",
    "minecraft:mycelium",
    "minecraft:nether_wart_block",
    "minecraft:netherrack",
    "minecraft:orange_terracotta",
    "minecraft:packed_ice",
    "minecraft:podzol",
    "minecraft:powder_snow",
    "minecraft:red_sand",
    "minecraft:red_sandstone",
    "minecraft:sand",
    "minecraft:sandstone",
    "minecraft:snow_block",
    "minecraft:soul_sand",
    "minecraft:soul_soil",
    "minecraft:stone",
    "minecraft:terracotta",
    "minecraft:warped_nylium",
    "minecraft:warped_wart_block",
    "minecraft:water",
    "minecraft:white_terracotta",
];

/// The number each biome had in the files, in order. Any other number is `plains`.
const BIOME_NUMBERS: &[(u8, &str)] = &[
    (0, "ocean"),
    (1, "plains"),
    (2, "desert"),
    (3, "mountains"),
    (4, "forest"),
    (5, "taiga"),
    (6, "swamp"),
    (7, "river"),
    (8, "nether_wastes"),
    (9, "the_end"),
    (10, "frozen_ocean"),
    (11, "frozen_river"),
    (12, "snowy_tundra"),
    (13, "snowy_mountains"),
    (14, "mushroom_fields"),
    (15, "mushroom_field_shore"),
    (16, "beach"),
    (17, "desert_hills"),
    (18, "wooded_hills"),
    (19, "taiga_hills"),
    (20, "mountain_edge"),
    (21, "jungle"),
    (22, "jungle_hills"),
    (23, "jungle_edge"),
    (24, "deep_ocean"),
    (25, "stone_shore"),
    (26, "snowy_beach"),
    (27, "birch_forest"),
    (28, "birch_forest_hills"),
    (29, "dark_forest"),
    (30, "snowy_taiga"),
    (31, "snowy_taiga_hills"),
    (32, "giant_tree_taiga"),
    (33, "giant_tree_taiga_hills"),
    (34, "wooded_mountains"),
    (35, "savanna"),
    (36, "savanna_plateau"),
    (37, "badlands"),
    (38, "wooded_badlands_plateau"),
    (39, "badlands_plateau"),
    (40, "small_end_islands"),
    (41, "end_midlands"),
    (42, "end_highlands"),
    (43, "end_barrens"),
    (44, "warm_ocean"),
    (45, "lukewarm_ocean"),
    (46, "cold_ocean"),
    (47, "deep_warm_ocean"),
    (48, "deep_lukewarm_ocean"),
    (49, "deep_cold_ocean"),
    (50, "deep_frozen_ocean"),
    (127, "the_void"),
    (129, "sunflower_plains"),
    (130, "desert_lakes"),
    (131, "gravelly_mountains"),
    (132, "flower_forest"),
    (133, "taiga_mountains"),
    (134, "swamp_hills"),
    (140, "ice_spikes"),
    (149, "modified_jungle"),
    (151, "modified_jungle_edge"),
    (155, "tall_birch_forest"),
    (156, "tall_birch_hills"),
    (157, "dark_forest_hills"),
    (158, "snowy_taiga_mountains"),
    (160, "giant_spruce_taiga"),
    (161, "giant_spruce_taiga_hills"),
    (162, "modified_gravelly_mountains"),
    (163, "shattered_savanna"),
    (164, "shattered_savanna_plateau"),
    (165, "eroded_badlands"),
    (166, "modified_wooded_badlands_plateau"),
    (167, "modified_badlands_plateau"),
    (168, "bamboo_jungle"),
    (169, "bamboo_jungle_hills"),
    (170, "soul_sand_valley"),
    (171, "crimson_forest"),
    (172, "warped_forest"),
    (173, "basalt_deltas"),
    (174, "dripstone_caves"),
    (175, "lush_caves"),
    (177, "meadow"),
    (178, "grove"),
    (179, "snowy_slopes"),
    (180, "snowcapped_peaks"),
    (181, "lofty_peaks"),
    (182, "stony_peaks"),
];

// ---- 2838 and 2843: biome names ----

/// 2838: the biomes 1.18 merged or renamed.
const BIOMES_OF_1_18: Renames = &[
    ("minecraft:badlands_plateau", "minecraft:badlands"),
    ("minecraft:bamboo_jungle_hills", "minecraft:bamboo_jungle"),
    ("minecraft:birch_forest_hills", "minecraft:birch_forest"),
    ("minecraft:dark_forest_hills", "minecraft:dark_forest"),
    ("minecraft:desert_hills", "minecraft:desert"),
    ("minecraft:desert_lakes", "minecraft:desert"),
    ("minecraft:giant_spruce_taiga_hills", "minecraft:old_growth_spruce_taiga"),
    ("minecraft:giant_spruce_taiga", "minecraft:old_growth_spruce_taiga"),
    ("minecraft:giant_tree_taiga_hills", "minecraft:old_growth_pine_taiga"),
    ("minecraft:giant_tree_taiga", "minecraft:old_growth_pine_taiga"),
    ("minecraft:gravelly_mountains", "minecraft:windswept_gravelly_hills"),
    ("minecraft:jungle_edge", "minecraft:sparse_jungle"),
    ("minecraft:jungle_hills", "minecraft:jungle"),
    ("minecraft:modified_badlands_plateau", "minecraft:badlands"),
    ("minecraft:modified_gravelly_mountains", "minecraft:windswept_gravelly_hills"),
    ("minecraft:modified_jungle_edge", "minecraft:sparse_jungle"),
    ("minecraft:modified_jungle", "minecraft:jungle"),
    ("minecraft:modified_wooded_badlands_plateau", "minecraft:wooded_badlands"),
    ("minecraft:mountain_edge", "minecraft:windswept_hills"),
    ("minecraft:mountains", "minecraft:windswept_hills"),
    ("minecraft:mushroom_field_shore", "minecraft:mushroom_fields"),
    ("minecraft:shattered_savanna", "minecraft:windswept_savanna"),
    ("minecraft:shattered_savanna_plateau", "minecraft:windswept_savanna"),
    ("minecraft:snowy_mountains", "minecraft:snowy_plains"),
    ("minecraft:snowy_taiga_hills", "minecraft:snowy_taiga"),
    ("minecraft:snowy_taiga_mountains", "minecraft:snowy_taiga"),
    ("minecraft:snowy_tundra", "minecraft:snowy_plains"),
    ("minecraft:stone_shore", "minecraft:stony_shore"),
    ("minecraft:swamp_hills", "minecraft:swamp"),
    ("minecraft:taiga_hills", "minecraft:taiga"),
    ("minecraft:taiga_mountains", "minecraft:taiga"),
    ("minecraft:tall_birch_forest", "minecraft:old_growth_birch_forest"),
    ("minecraft:tall_birch_hills", "minecraft:old_growth_birch_forest"),
    ("minecraft:wooded_badlands_plateau", "minecraft:wooded_badlands"),
    ("minecraft:wooded_hills", "minecraft:forest"),
    ("minecraft:wooded_mountains", "minecraft:windswept_forest"),
    ("minecraft:lofty_peaks", "minecraft:jagged_peaks"),
    ("minecraft:snowcapped_peaks", "minecraft:frozen_peaks"),
];

/// 2843: a biome 1.18 dropped.
const DEEP_WARM_OCEAN: Renames = &[("minecraft:deep_warm_ocean", "minecraft:warm_ocean")];

// ---- 2841 and 2843: ticks ----

/// 2841: the ticks of an unfinished chunk, places packed by section, are written like those of a
/// finished one, unless the chunk has some of these. `yPos` is the chunk's lowest section.
fn ticks_of_unfinished_chunks(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(level) = field_mut(chunk, "Level") else { return };
    rename(level, "LiquidTicks", "fluid_ticks");
    let lowest = lowest_section(level);
    if let Some(y) = field_mut(level, "yPos") {
        *y = Nbt::Byte(lowest);
    }
    if level.get("TileTicks").is_some() || level.get("fluid_ticks").is_some() {
        return;
    }
    let block_ticks = unpacked_ticks(level, "ToBeTicked", lowest.into(), block_to_tick);
    let fluid_ticks = unpacked_ticks(level, "LiquidsToBeTicked", lowest.into(), fluid_to_tick);
    remove(level, "ToBeTicked");
    remove(level, "LiquidsToBeTicked");
    set(level, "TileTicks", block_ticks);
    set(level, "fluid_ticks", fluid_ticks);
}

/// The lowest section with biomes, 0 at the highest. The game keeps it in a byte.
fn lowest_section(level: &Nbt) -> i8 {
    let sections = elements(level.get("Sections"));
    let with_biomes = sections.iter().filter(|section| section.get("biomes").is_some());
    with_biomes.filter_map(section_y).min().unwrap_or(0).min(0) as i8
}

fn section_y(section: &Nbt) -> Option<i32> {
    section.get("Y").and_then(as_i32)
}

/// The ticks of the field `name`, a list of packed places per section from `lowest` up. The game
/// loses a tick at the very first place of its section.
fn unpacked_ticks(level: &Nbt, name: &str, lowest: i32, name_of: fn(Option<&Nbt>) -> Cow<'_, str>) -> Nbt {
    let sections = elements(level.get("Sections"));
    let origin = |field: &str| int_or(level, field, 0).wrapping_mul(16);
    let (chunk_x, chunk_z) = (origin("xPos"), origin("zPos"));
    let mut ticks = Vec::new();
    for (places, y) in elements(level.get(name)).iter().zip(lowest..) {
        let mut same_y = sections.iter().filter(|section| section_y(section) == Some(y));
        let blocks = same_y.rfind(|section| section.get("block_states").is_some());
        let blocks = blocks.and_then(|section| section.get("block_states")).map(Blocks::of);
        for place in elements(Some(places)).iter().filter_map(as_i32) {
            let place = i32::from(place as i16);
            if place <= 0 {
                continue;
            }
            let [in_x, in_y, in_z] = [place & 15, (place >> 4) & 15, (place >> 8) & 15];
            let block = blocks.as_ref().and_then(|blocks| blocks.at((in_y * 256 + in_z * 16 + in_x) as usize));
            ticks.push(compound([
                ("i", text(name_of(block))),
                ("x", Nbt::Int(chunk_x.wrapping_add(in_x))),
                ("y", Nbt::Int(y * 16 + in_y)),
                ("z", Nbt::Int(chunk_z.wrapping_add(in_z))),
                ("t", Nbt::Int(0)),
                ("p", Nbt::Int(0)),
            ]));
        }
    }
    Nbt::List(ticks)
}

fn block_to_tick(block: Option<&Nbt>) -> Cow<'_, str> {
    namespaced_id(block.map_or(AIR, |state| text_or(state, "Name", AIR)))
}

/// The fluid of a block. The game reads the properties as numbers while files have texts: water
/// that flows is taken for still water, and a waterlogged block has none.
fn fluid_to_tick(block: Option<&Nbt>) -> Cow<'_, str> {
    let Some(block) = block else { return Cow::Borrowed("minecraft:empty") };
    let properties = block.get("Properties");
    let still = properties.is_none_or(|properties| int_or(properties, "level", 0) == 0);
    let waterlogged = properties.is_some_and(|properties| bool_or(properties, "waterlogged", false));
    Cow::Borrowed(match text_or(block, "Name", "") {
        "minecraft:water" if still => "minecraft:water",
        "minecraft:water" => "minecraft:flowing_water",
        "minecraft:lava" if still => "minecraft:lava",
        "minecraft:lava" => "minecraft:flowing_lava",
        "minecraft:bubble_column"
        | "minecraft:kelp"
        | "minecraft:kelp_plant"
        | "minecraft:seagrass"
        | "minecraft:tall_seagrass" => "minecraft:water",
        _ if waterlogged => "minecraft:water",
        _ => "minecraft:empty",
    })
}

/// 2843: ticks saved with a chunk but of a block in one of the 8 around are left, copied, to the
/// update the chunk gets once these are loaded.
fn ticks_of_neighbors(chunk: &mut Nbt, _: &Step<'_>) {
    let (chunk_x, chunk_z) = (int_or(chunk, "xPos", 0), int_or(chunk, "zPos", 0));
    for (ticks, copied) in [("block_ticks", "neighbor_block_ticks"), ("fluid_ticks", "neighbor_fluid_ticks")] {
        let in_neighbor = |tick: &&Nbt| {
            let away = |field: &str, own: i32| own.wrapping_sub(int_or(tick, field, 0) >> 4).wrapping_abs();
            let (x, z) = (away("x", chunk_x), away("z", chunk_z));
            (x != 0 || z != 0) && x <= 1 && z <= 1
        };
        let copies: Vec<Nbt> = elements(chunk.get(ticks)).iter().filter(in_neighbor).cloned().collect();
        if !copies.is_empty()
            && let Some(upgrade) = child_mut(chunk, "UpgradeData")
        {
            set(upgrade, copied, Nbt::List(copies));
        }
    }
}

// ---- 2842: the inner compound ----

/// 2842: the fields of `Level` go to the root of the chunk, over those already there, and the ones
/// that hold other data are renamed.
fn level_into_root(chunk: &mut Nbt, _: &Step<'_>) {
    const NEW_NAMES: Renames = &[
        ("TileEntities", "block_entities"),
        ("TileTicks", "block_ticks"),
        ("Entities", "entities"),
        ("Sections", "sections"),
        ("Structures", "structures"),
    ];
    let Some(Nbt::Compound(fields)) = remove(chunk, "Level") else { return };
    for (old, _) in NEW_NAMES {
        remove(chunk, old);
    }
    for (name, value) in fields {
        set(chunk, &name, value);
    }
    remove(chunk, "Level");
    rename_what_reads(chunk, NEW_NAMES);
    if let Some(structures) = field_mut(chunk, "structures") {
        rename_what_reads(structures, &[("Starts", "starts")]);
    }
}

/// Renames fields the map lists. One that did not read is lost, and a field that had the new name
/// already, which the map did not list, does not read from now on.
fn rename_what_reads(value: &mut Nbt, table: Renames) {
    for (old, new) in table {
        remove_unread(value, old);
        set_aside(value, new);
        rename(value, old, new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::nbt;

    /// Air is added to a palette too small for its data, as the game's converter does it, even when
    /// it is no list. Past 16 bits, ours alone, it stays as it is.
    #[test]
    fn a_palette_gets_the_size_its_data_need() {
        let states = |palette: &str, words: usize| {
            let container = block_container(nbt(palette), Nbt::LongArray(vec![0; words]));
            elements(container.get("palette")).len()
        };
        let two = r#"[{Name: "minecraft:stone"}, {Name: "minecraft:dirt"}]"#;
        assert_eq!([127, 128, 256, 64 * 16, 64 * 17].map(|words| states(two, words)), [2, 3, 9, 32769, 2]);
        assert_eq!([63, 256].map(|words| states("\"x\"", words)), [0, 9]);
        assert_eq!(states(r#"[{Name: "minecraft:stone"}]"#, 256), 1);
    }
}
