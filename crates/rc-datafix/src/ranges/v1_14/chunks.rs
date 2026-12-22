//! Rules on chunks and blocks: 1961, 2202, 2211, 2503, 2518, 2527, 2531.

use crate::ranges::packed::{bits_for, pack_aligned, unpack_straddling};
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(1961, 0, Kind::Chunk, light_to_compute_again),
    rule(2202, 0, Kind::Chunk, biomes_in_three_dimensions),
    rule(2211, 0, Kind::StructureFeature, at_least_one_reference),
    rule(2503, 0, Kind::BlockState, wall_heights),
    fallible_rule(2503, 0, Kind::Advancements, rename_composter_advancement).nth(1),
    rule(2518, 0, Kind::BlockEntity, jigsaw_names),
    rule(2518, 0, Kind::BlockState, jigsaw_orientation).nth(1),
    rule(2527, 0, Kind::Chunk, align_packed_values),
    rule(2531, 0, Kind::BlockState, redstone_wire_shape),
];

/// The numbers of an array, or of a list of nothing else; `None` for anything else.
fn numbers<T>(value: &Nbt, read: fn(&Nbt) -> Option<T>) -> Option<Vec<T>> {
    let mut list = value.clone();
    array_to_list(&mut list);
    let Nbt::List(items) = list else { return None };
    items.iter().map(read).collect()
}

// ---- Chunks ----

/// 1961: the light saved in a chunk no longer counts as finished.
fn light_to_compute_again(chunk: &mut Nbt, _: &Step<'_>) {
    if let Some(level) = field_mut(chunk, "Level") {
        remove(level, "isLightOn");
    }
}

/// 2202: one biome per column of blocks becomes one per cube of 4 blocks, the same at every
/// height: the biome of one column among the cube's sixteen.
fn biomes_in_three_dimensions(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(biomes) = field_mut(chunk, "Level").and_then(|level| field_mut(level, "Biomes")) else { return };
    let Some(columns) = numbers(biomes, as_i32).filter(|columns| columns.len() == 256) else { return };
    let layer: Vec<i32> = (0..16usize).map(|cell| columns[(cell / 4 * 4 + 2) * 16 + cell % 4 * 4 + 2]).collect();
    *biomes = Nbt::IntArray(layer.repeat(64));
}

/// 2211: a structure start is referenced once at least.
fn at_least_one_reference(start: &mut Nbt, _: &Step<'_>) {
    if let Some(references) = field_mut(start, "references") {
        *references = Nbt::Int(as_i32(references).unwrap_or(1).max(1));
    }
}

/// 2527: no packed value straddles two words any more, in the blocks of the sections and in the
/// height maps.
fn align_packed_values(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(level) = field_mut(chunk, "Level") else { return };
    for section in list_mut(level, "Sections").into_iter().flatten() {
        let Some(Nbt::List(palette)) = section.get("Palette") else { continue };
        let bits = bits_for(palette.len(), 4);
        // Words that hold a whole number of values are the same both ways.
        if !bits.is_power_of_two()
            && let Some(states) = field_mut(section, "BlockStates")
        {
            align(states, bits, 4096);
        }
    }
    if let Some(Nbt::Compound(maps)) = field_mut(level, "Heightmaps") {
        maps.iter_mut().for_each(|(_, heights)| align(heights, 9, 256));
    }
}

/// Packs `count` values again. What holds no numbers becomes an empty array.
fn align(words: &mut Nbt, bits: u32, count: usize) {
    let old = numbers(words, as_i64).unwrap_or_default();
    let values = if old.is_empty() { Vec::new() } else { unpack_straddling(&old, bits, count) };
    *words = Nbt::LongArray(pack_aligned(&values, bits));
}

// ---- Block states ----

/// The walls of the time, named in full: a name without its namespace is not one of them.
const WALLS: &[&str] = &[
    "minecraft:andesite_wall",
    "minecraft:brick_wall",
    "minecraft:cobblestone_wall",
    "minecraft:diorite_wall",
    "minecraft:end_stone_brick_wall",
    "minecraft:granite_wall",
    "minecraft:mossy_cobblestone_wall",
    "minecraft:mossy_stone_brick_wall",
    "minecraft:nether_brick_wall",
    "minecraft:prismarine_wall",
    "minecraft:red_nether_brick_wall",
    "minecraft:red_sandstone_wall",
    "minecraft:sandstone_wall",
    "minecraft:stone_brick_wall",
];

/// 2503: each side of a wall has a height, and no longer says whether it is there.
fn wall_heights(state: &mut Nbt, _: &Step<'_>) {
    if !WALLS.contains(&text_or(state, "Name", "")) {
        return;
    }
    let Some(properties) = field_mut(state, "Properties") else { return };
    for side in ["east", "west", "north", "south"] {
        if let Some(Nbt::String(height)) = field_mut(properties, side) {
            let new = if *height == "true" { "low" } else { "none" };
            *height = new.to_owned();
        }
    }
}

/// 2518: a jigsaw block's direction also tells which way its top is.
fn jigsaw_orientation(state: &mut Nbt, _: &Step<'_>) {
    if namespaced_id(text_or(state, "Name", "")) != "minecraft:jigsaw" {
        return;
    }
    let Some(properties) = field_mut(state, "Properties") else { return };
    let facing = remove(properties, "facing");
    let orientation = match facing.as_ref().and_then(Nbt::as_str).unwrap_or("north") {
        "down" => "down_south",
        "up" => "up_north",
        "north" => "north_up",
        "south" => "south_up",
        "west" => "west_up",
        "east" => "east_up",
        other => other,
    };
    set(properties, "orientation", text(orientation));
}

/// 2531: a side a redstone wire is not connected on is saved as connected when it is drawn so: the
/// wire goes straight on from the opposite side, or makes a cross when it has no connection.
fn redstone_wire_shape(state: &mut Nbt, _: &Step<'_>) {
    if text_or(state, "Name", "") != "minecraft:redstone_wire" {
        return;
    }
    let Some(properties) = field_mut(state, "Properties") else { return };
    let connected = |side: &str| text_or(properties, side, "none") != "none";
    let east_west = connected("east") || connected("west");
    let north_south = connected("north") || connected("south");
    for (side, across) in [("east", north_south), ("west", north_south), ("north", east_west), ("south", east_west)] {
        if let Some(connection) = field_mut(properties, side) {
            let old = connection.as_str().unwrap_or("none");
            let new = if old == "none" && !across { "side" } else { old };
            *connection = text(new);
        }
    }
}

// ---- Block entities, advancements ----

/// 2518: what a jigsaw block attaches to is both its name and its target, and `target_pool` is now
/// `pool`. The three are always written.
fn jigsaw_names(block_entity: &mut Nbt, _: &Step<'_>) {
    if text_or(block_entity, "id", "") != "minecraft:jigsaw" {
        return;
    }
    let mut take = |field: &str| match remove(block_entity, field) {
        Some(Nbt::String(id)) => id,
        _ => "minecraft:empty".to_owned(),
    };
    let name = take("attachement_type");
    let pool = take("target_pool");
    set(block_entity, "name", text(name.clone()));
    set(block_entity, "target", text(name));
    set(block_entity, "pool", text(pool));
}

const COMPOSTER_ADVANCEMENT: Renames =
    &[("minecraft:recipes/misc/composter", "minecraft:recipes/decorations/composter")];

/// 2503: the advancement of the composter's recipe changes folder. Fails when it is there under
/// both names.
fn rename_composter_advancement(file: &mut Nbt, _: &Step<'_>) -> Fixed {
    if let Nbt::Compound(entries) = file {
        // The game also renames one written without its namespace, which `rename_keys` leaves.
        for (name, _) in entries.iter_mut().filter(|(name, _)| renamed(name, COMPOSTER_ADVANCEMENT).is_some()) {
            *name = namespaced_id(name).into_owned();
        }
    }
    rename_keys(file, COMPOSTER_ADVANCEMENT)
}
