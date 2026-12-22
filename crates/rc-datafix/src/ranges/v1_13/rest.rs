//! The other rules 1624 to 1948: trapped chests, renames, lore, cats, chunk statuses, banners.
//!
//! The game's rules of 1801, 1906, 1909, 1929 and 1931, the first ones of 1800 and 1904 and the
//! second one of 1920 only make identifiers known: they are in the map. The one of 1936 is on the
//! client's options, which nothing imports.

use std::collections::BTreeSet;

use crate::SavedData;
use crate::ranges::packed::{bits_for, unpack_straddling};
use crate::ranges::v1_21_2::json::Json;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    fallible_rule(1624, 0, Kind::Chunk, name_trapped_chests),
    rule(1800, 0, Kind::ItemName, |name, _| rename_id(name, DYES)).nth(1),
    // No block state is written as a text before 1909.
    rule(1802, 0, Kind::BlockName, |name, _| rename_id(name, SIGN_AND_SLAB_BLOCKS)),
    rule(1802, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", SIGN_AND_SLAB_BLOCKS)),
    rule(1802, 0, Kind::ItemName, |name, _| rename_id(name, SIGN_AND_SLAB_ITEMS)).nth(1),
    rule(1803, 0, Kind::ItemStack, lore_to_components),
    rule(1904, 0, Kind::Entity, tamed_ocelot_to_cat).nth(1),
    rule(1905, 0, Kind::Chunk, rename_last_status),
    rule(1911, 0, Kind::Chunk, rename_statuses),
    rule(1917, 0, Kind::Entity, renumber_cat),
    rule(1925, 0, Kind::SavedData(SavedData::MapIndex), wrap_map_index),
    rule(1928, 0, Kind::Entity, |entity, _| rename_id_in(entity, "id", RAVAGER)).layouts(&[Kind::Entity]),
    rule(1928, 0, Kind::EntityName, |name, _| rename_id(name, RAVAGER)),
    rule(1928, 0, Kind::ItemName, |name, _| rename_id(name, RAVAGER_EGG)).nth(1),
    fallible_rule(1948, 0, Kind::ItemStack, name_ominous_banner),
];

// ---- Trapped chests ----

/// The block entities laid out like a chest. The game cannot write any other one as a trapped
/// chest, save a command block without a name.
const LAID_OUT_LIKE_A_CHEST: [&str; 8] = [
    "minecraft:brewing_stand",
    "minecraft:chest",
    "minecraft:dispenser",
    "minecraft:dropper",
    "minecraft:furnace",
    "minecraft:hopper",
    "minecraft:shulker_box",
    "minecraft:trapped_chest",
];

/// 1624: the block entity of a trapped chest, a `minecraft:chest` until then, gets an identifier
/// of its own. Cells are compared without checking that the position is in the chunk, like in the
/// game: a chest 32 blocks further can be taken for the one of a trapped chest.
fn name_trapped_chests(chunk: &mut Nbt, _: &Step<'_>) -> Fixed {
    let Some(level) = field_mut(chunk, "Level") else { return Ok(()) };
    let mut trapped_chests = BTreeSet::new();
    if let Some(Nbt::List(sections)) = level.get("Sections") {
        for section in sections {
            let Some(Nbt::List(palette)) = section.get("Palette") else { continue };
            let is_trapped_chest = |state: &Nbt| text_or(state, "Name", "") == "minecraft:trapped_chest";
            // The blocks of the other sections are not looked at, whatever their length.
            if !palette.iter().any(is_trapped_chest) {
                continue;
            }
            let bits = bits_for(palette.len(), 4);
            let words = section.get("BlockStates").map(longs).unwrap_or_default();
            if words.len() != 64 * bits as usize {
                return Err("block data of the wrong length");
            }
            let section_cells = int_or(section, "Y", 0) << 12;
            for (cell, state) in (0..4096).zip(unpack_straddling(&words, bits, 4096)) {
                if palette.get(state as usize).is_some_and(is_trapped_chest) {
                    trapped_chests.insert(section_cells | cell);
                }
            }
        }
    }
    let (chunk_x, chunk_z) = (int_or(level, "xPos", 0) << 4, int_or(level, "zPos", 0) << 4);
    for block_entity in list_mut(level, "TileEntities").into_iter().flatten() {
        let at = |axis: &str| int_or(block_entity, axis, 0);
        let (x, z) = (at("x").wrapping_sub(chunk_x), at("z").wrapping_sub(chunk_z));
        let cell = (at("y") << 8) | (z << 4) | x;
        if left_alone(block_entity) || !trapped_chests.contains(&cell) {
            continue;
        }
        // What is no compound was kept as it is, and has no identifier.
        let Some(id) = block_entity.get("id").and_then(Nbt::as_str) else { continue };
        if id == "minecraft:command_block" && block_entity.get("CustomName").is_none() {
            // Two texts where a chest has its items and its name: the second one becomes the name.
            if let Some(output) = block_entity.get("LastOutput").cloned() {
                set(block_entity, "CustomName", output);
            }
            // Not read as items in a command block, and the game does not read them again.
            set_aside(block_entity, "Items");
        } else if !LAID_OUT_LIKE_A_CHEST.contains(&id) {
            return Err("a trapped chest with the block entity of another block");
        }
        set(block_entity, "id", text("minecraft:trapped_chest"));
    }
    Ok(())
}

/// A list or an array of numbers, as longs; nothing when it is anything else.
fn longs(value: &Nbt) -> Vec<i64> {
    let mut list = value.clone();
    array_to_list(&mut list);
    let Nbt::List(items) = list else { return Vec::new() };
    items.iter().map(as_i64).collect::<Option<Vec<i64>>>().unwrap_or_default()
}

// ---- Items and blocks ----

/// 1800, of items.
const DYES: Renames = &[
    ("minecraft:cactus_green", "minecraft:green_dye"),
    ("minecraft:rose_red", "minecraft:red_dye"),
    ("minecraft:dandelion_yellow", "minecraft:yellow_dye"),
];

/// 1802, of blocks: there are signs of other woods, and slabs of rough stone.
const SIGN_AND_SLAB_BLOCKS: Renames = &[
    ("minecraft:stone_slab", "minecraft:smooth_stone_slab"),
    ("minecraft:sign", "minecraft:oak_sign"),
    ("minecraft:wall_sign", "minecraft:oak_wall_sign"),
];

/// 1802, of items.
const SIGN_AND_SLAB_ITEMS: Renames =
    &[("minecraft:stone_slab", "minecraft:smooth_stone_slab"), ("minecraft:sign", "minecraft:oak_sign")];

/// 1803: the lines of an item's lore, plain texts until then, become text components.
fn lore_to_components(stack: &mut Nbt, _: &Step<'_>) {
    let display = ["tag", "display"].into_iter().try_fold(stack, field_mut);
    let lore = display.and_then(|display| list_mut(display, "Lore"));
    lore.into_iter().flatten().for_each(plain_text_to_component);
}

/// A plain text as a text component, JSON in a text: also what 1514 does to the names of
/// objectives and teams. A text that is JSON already is a plain text like another.
pub(crate) fn plain_text_to_component(value: &mut Nbt) {
    if let Nbt::String(plain) = value {
        let content = Json::Text(std::mem::take(plain));
        *plain = Json::Object(vec![("text".to_owned(), content)]).write(true);
    }
}

/// 1948: the name of the ominous banner, an item. The game reads the `tag` of every white banner
/// again, whatever its name.
fn name_ominous_banner(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    if text_or(stack, "id", "") != "minecraft:white_banner" {
        return Ok(());
    }
    step.write_out(Kind::ItemStack, stack, &["tag"])?;
    if let Some(name) = ["tag", "display", "Name"].into_iter().try_fold(&mut *stack, field_mut) {
        rename_illager_banner(name);
    }
    step.read_again(Kind::ItemStack, stack, &["tag"])
}

/// The banner of illagers becomes the ominous one in a name, a text component: also what 1953 does
/// to the banners that are placed. The game replaces text, it does not read the JSON: a space after
/// the colon is enough for the name to stay.
pub(crate) fn rename_illager_banner(name: &mut Nbt) {
    if let Nbt::String(name) = name {
        *name = name.replace(
            r#""translate":"block.minecraft.illager_banner""#,
            r#""translate":"block.minecraft.ominous_banner""#,
        );
    }
}

// ---- Entities ----

/// 1904: a tamed ocelot is a cat. The game means to have an ocelot without a type but with an
/// owner trust players, and does not write it.
fn tamed_ocelot_to_cat(entity: &mut Nbt, _: &Step<'_>) {
    let cat_type = int_or(entity, "CatType", 0);
    if text_or(entity, "id", "") != "minecraft:ocelot" || !(1..=3).contains(&cat_type) {
        return;
    }
    let owner = text(text_or(entity, "OwnerUUID", ""));
    set(entity, "id", text("minecraft:cat"));
    set(entity, "CatType", Nbt::Int(cat_type));
    set(entity, "OwnerUUID", owner);
}

/// 1917: the ninth look of cats is the tenth.
fn renumber_cat(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:cat" && int_or(entity, "CatType", 0) == 9 {
        set(entity, "CatType", Nbt::Int(10));
    }
}

/// 1928, of entities and of what counts them.
const RAVAGER: Renames = &[("minecraft:illager_beast", "minecraft:ravager")];

/// 1928, of items.
const RAVAGER_EGG: Renames = &[("minecraft:illager_beast_spawn_egg", "minecraft:ravager_spawn_egg")];

// ---- Files ----

/// 1905: the status of a finished chunk. Statuses are compared as they are written.
fn rename_last_status(chunk: &mut Nbt, _: &Step<'_>) {
    if let Some(level) = field_mut(chunk, "Level")
        && text_or(level, "Status", "") == "postprocessed"
    {
        set(level, "Status", text("fullchunk"));
    }
}

/// The statuses that 1911 renames.
const STATUSES: Renames = &[
    ("base", "surface"),
    ("carved", "carvers"),
    ("liquid_carved", "liquid_carvers"),
    ("decorated", "features"),
    ("lighted", "light"),
    ("mobs_spawned", "spawn"),
    ("finalized", "heightmaps"),
    ("fullchunk", "full"),
];

/// 1911: every other status, the new names among them, makes the chunk start again from nothing.
fn rename_statuses(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(level) = field_mut(chunk, "Level") else { return };
    let status = text_or(level, "Status", "empty");
    let new = STATUSES.iter().find(|(old, _)| *old == status).map_or("empty", |&(_, new)| new);
    if new != status {
        set(level, "Status", text(new));
    }
}

/// 1925: the whole index of the maps goes under `data`, even when it has a `data` already.
fn wrap_map_index(index: &mut Nbt, _: &Step<'_>) {
    let data = std::mem::replace(index, compound([]));
    *index = compound([("data", data)]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Context;
    use crate::chain::apply;
    use crate::tests::snbt::{nbt, sorted};

    /// Given by the game's converter: a command block in the place of a trapped chest gets its last
    /// output as a name, and makes the chunk fail when it has a name already. Items it had are left
    /// as they are by the rules that follow: no red dye at 1800.
    #[test]
    fn a_command_block_becomes_a_trapped_chest_when_it_has_no_name() {
        let blocks = format!("[L; 1{}]", ", 0".repeat(255));
        let chunk = |block_entity: &str| {
            nbt(&format!(
                r#"{{Level: {{Sections: [{{Palette: [{{Name: "minecraft:air"}}, {{Name: "minecraft:trapped_chest"}}],
                    BlockStates: {blocks}}}], TileEntities: [{block_entity}]}}}}"#
            ))
        };
        let mut unnamed = chunk(
            r#"{id: "minecraft:command_block", LastOutput: "o", Items: [{id: "minecraft:rose_red", Count: 1b}]}"#,
        );
        assert_eq!(apply(Kind::Chunk, &mut unnamed, 1623, 1800, &Context::default()), Ok(true));
        let chest = chunk(
            r#"{id: "minecraft:trapped_chest", LastOutput: "o", CustomName: "o",
                Items: [{id: "minecraft:rose_red", Count: 1b}]}"#,
        );
        assert_eq!(sorted(&unnamed), sorted(&chest));
        let mut named = chunk(r#"{id: "minecraft:command_block", CustomName: "n"}"#);
        assert!(apply(Kind::Chunk, &mut named, 1623, 1624, &Context::default()).is_err());
    }
}
