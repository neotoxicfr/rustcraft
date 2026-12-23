//! Rules on villages, villagers and points of interest, among 1624 to 1948: 1914, 1918, 1920, 1946.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(1914, 0, Kind::BlockEntity, rename_weaponsmith_loot),
    // Two rules of the game, one per identifier.
    rule(1918, 0, Kind::Entity, describe_villager),
    rule(1920, 0, Kind::Chunk, keep_new_villages),
    rule(1920, 0, Kind::StructureFeature, |start, _| rename_id_in(start, "id", NEW_VILLAGE)),
    rule(1946, 0, Kind::PoiChunk, group_by_section),
];

/// 1914: the loot of the weaponsmith's chest takes the name of the new villages. Both the block
/// entity and the table are compared as they are written.
fn rename_weaponsmith_loot(block_entity: &mut Nbt, _: &Step<'_>) {
    if text_or(block_entity, "id", "") == "minecraft:chest"
        && text_or(block_entity, "LootTable", "") == "minecraft:chests/village_blacksmith"
    {
        set(block_entity, "LootTable", text("minecraft:chests/village/village_weaponsmith"));
    }
}

/// 1918: the profession and the career of a villager, two numbers, become one profession with a
/// name, next to its level, kept as it is written, and to the look of its biome.
fn describe_villager(entity: &mut Nbt, _: &Step<'_>) {
    if !matches!(text_or(entity, "id", ""), "minecraft:villager" | "minecraft:zombie_villager") {
        return;
    }
    let profession = match (int_or(entity, "Profession", 0), int_or(entity, "Career", 0)) {
        (0, 2) => "minecraft:fisherman",
        (0, 3) => "minecraft:shepherd",
        (0, 4) => "minecraft:fletcher",
        (0, _) => "minecraft:farmer",
        (1, 2) => "minecraft:cartographer",
        (1, _) => "minecraft:librarian",
        (2, _) => "minecraft:cleric",
        (3, 2) => "minecraft:weaponsmith",
        (3, 3) => "minecraft:toolsmith",
        (3, _) => "minecraft:armorer",
        (4, 2) => "minecraft:leatherworker",
        (4, _) => "minecraft:butcher",
        (5, _) => "minecraft:nitwit",
        _ => "minecraft:none",
    };
    remove(entity, "Profession");
    remove(entity, "Career");
    let level = remove(entity, "CareerLevel").unwrap_or(Nbt::Int(1));
    let data = [("type", text("minecraft:plains")), ("profession", text(profession)), ("level", level)];
    set(entity, "VillagerData", compound(data));
}

/// 1920, of the start of a structure, whatever the key it is under.
const NEW_VILLAGE: Renames = &[("minecraft:new_village", "minecraft:village")];

/// 1920: a chunk forgets its old villages, and the new ones take their name. No reference to a
/// village stays, not even to a new one: the game loses them.
fn keep_new_villages(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(structures) = ["Level", "Structures"].into_iter().try_fold(chunk, field_mut) else { return };
    if let Some(starts) = field_mut(structures, "Starts") {
        remove(starts, "Village");
        rename(starts, "New_Village", "Village");
    }
    if let Some(references) = field_mut(structures, "References") {
        remove(references, "Village");
        remove(references, "New_Village");
    }
}

/// 1946: the points of interest of each section, from 0 to 15, go under `Sections`, which replaces
/// any other.
fn group_by_section(chunk: &mut Nbt, _: &Step<'_>) {
    let mut sections = compound([]);
    for section in 0..16 {
        let name = section.to_string();
        if let Some(records) = remove(chunk, &name) {
            set(&mut sections, &name, compound([("Records", records)]));
        }
    }
    set(chunk, "Sections", sections);
}
