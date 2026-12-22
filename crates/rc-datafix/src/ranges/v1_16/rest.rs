//! The other rules 2679 to 2846: renames, cauldrons, arrows, spawners.
//!
//! The game's rules of 2568, 2571, 2684, 2686, 2688, 2704 and the first one of 2707 only make
//! identifiers known: they are in the map.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(2679, 0, Kind::BlockState, split_cauldrons),
    rule(2680, 0, Kind::ItemName, |name, _| rename_id(name, DIRT_PATH)),
    rule(2680, 0, Kind::BlockName, |name, _| rename_id(name, DIRT_PATH)).nth(1),
    rule(2680, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", DIRT_PATH)).nth(1),
    rule(2680, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, DIRT_PATH)).nth(1),
    rule(2690, 0, Kind::ItemName, |name, _| rename_id(name, OXIDIZED_COPPER)),
    rule(2690, 0, Kind::BlockName, |name, _| rename_id(name, OXIDIZED_COPPER)).nth(1),
    rule(2690, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", OXIDIZED_COPPER)).nth(1),
    rule(2690, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, OXIDIZED_COPPER)).nth(1),
    rule(2691, 0, Kind::ItemName, |name, _| rename_id(name, COPPER_BLOCKS)),
    rule(2691, 0, Kind::BlockName, |name, _| rename_id(name, COPPER_BLOCKS)).nth(1),
    rule(2691, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", COPPER_BLOCKS)).nth(1),
    rule(2691, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, COPPER_BLOCKS)).nth(1),
    rule(2696, 0, Kind::ItemName, |name, _| rename_id(name, DEEPSLATE)),
    rule(2696, 0, Kind::BlockName, |name, _| rename_id(name, DEEPSLATE)).nth(1),
    rule(2696, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", DEEPSLATE)).nth(1),
    rule(2696, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, DEEPSLATE)).nth(1),
    rule(2700, 0, Kind::BlockName, |name, _| rename_id(name, CAVE_VINES)),
    rule(2700, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", CAVE_VINES)),
    rule(2700, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, CAVE_VINES)),
    rule(2702, 0, Kind::Entity, arrows_say_who_picks_them_up),
    rule(2710, 0, Kind::Stats, |file, _| rename_statistics(file, PLAY_TIME)),
    rule(2710, 0, Kind::Objective, |objective, _| rename_statistic_criterion(objective, PLAY_TIME)),
    rule(2717, 0, Kind::ItemName, |name, _| rename_id(name, FLOWERING_AZALEA)),
    rule(2717, 0, Kind::BlockName, |name, _| rename_id(name, FLOWERING_AZALEA)).nth(1),
    rule(2717, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", FLOWERING_AZALEA)).nth(1),
    rule(2717, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, FLOWERING_AZALEA)).nth(1),
    rule(2831, 0, Kind::UntaggedSpawner, wrap_spawned_entities).layouts(&[Kind::UntaggedSpawner]),
    fallible_rule(2846, 0, Kind::Advancements, |file, _| rename_advancements(file, ADVANCEMENTS_OF_1_18)),
];

// ---- Blocks and items ----

/// 2679: a cauldron with something in it is a block of its own, and the empty one has no
/// properties. The name is compared as it is written, without completing it.
fn split_cauldrons(state: &mut Nbt, _: &Step<'_>) {
    if text_or(state, "Name", "") != "minecraft:cauldron" {
        return;
    }
    let level = state.get("Properties").map_or("0", |properties| text_or(properties, "level", "0"));
    if level == "0" {
        remove(state, "Properties");
    } else {
        set(state, "Name", text("minecraft:water_cauldron"));
    }
}

/// 2680, of items and blocks.
const DIRT_PATH: Renames = &[("minecraft:grass_path", "minecraft:dirt_path")];

/// 2690: the stages of copper take the names of 1.17. An old name can be the new one of another
/// stage: a name is looked up once.
const OXIDIZED_COPPER: Renames = &[
    ("minecraft:weathered_copper_block", "minecraft:oxidized_copper_block"),
    ("minecraft:semi_weathered_copper_block", "minecraft:weathered_copper_block"),
    ("minecraft:lightly_weathered_copper_block", "minecraft:exposed_copper_block"),
    ("minecraft:weathered_cut_copper", "minecraft:oxidized_cut_copper"),
    ("minecraft:semi_weathered_cut_copper", "minecraft:weathered_cut_copper"),
    ("minecraft:lightly_weathered_cut_copper", "minecraft:exposed_cut_copper"),
    ("minecraft:weathered_cut_copper_stairs", "minecraft:oxidized_cut_copper_stairs"),
    ("minecraft:semi_weathered_cut_copper_stairs", "minecraft:weathered_cut_copper_stairs"),
    ("minecraft:lightly_weathered_cut_copper_stairs", "minecraft:exposed_cut_copper_stairs"),
    ("minecraft:weathered_cut_copper_slab", "minecraft:oxidized_cut_copper_slab"),
    ("minecraft:semi_weathered_cut_copper_slab", "minecraft:weathered_cut_copper_slab"),
    ("minecraft:lightly_weathered_cut_copper_slab", "minecraft:exposed_cut_copper_slab"),
    ("minecraft:waxed_semi_weathered_copper", "minecraft:waxed_weathered_copper"),
    ("minecraft:waxed_lightly_weathered_copper", "minecraft:waxed_exposed_copper"),
    ("minecraft:waxed_semi_weathered_cut_copper", "minecraft:waxed_weathered_cut_copper"),
    ("minecraft:waxed_lightly_weathered_cut_copper", "minecraft:waxed_exposed_cut_copper"),
    ("minecraft:waxed_semi_weathered_cut_copper_stairs", "minecraft:waxed_weathered_cut_copper_stairs"),
    ("minecraft:waxed_lightly_weathered_cut_copper_stairs", "minecraft:waxed_exposed_cut_copper_stairs"),
    ("minecraft:waxed_semi_weathered_cut_copper_slab", "minecraft:waxed_weathered_cut_copper_slab"),
    ("minecraft:waxed_lightly_weathered_cut_copper_slab", "minecraft:waxed_exposed_cut_copper_slab"),
];

/// 2691: only the first stage keeps `_block` in its name, waxed or not.
const COPPER_BLOCKS: Renames = &[
    ("minecraft:waxed_copper", "minecraft:waxed_copper_block"),
    ("minecraft:oxidized_copper_block", "minecraft:oxidized_copper"),
    ("minecraft:weathered_copper_block", "minecraft:weathered_copper"),
    ("minecraft:exposed_copper_block", "minecraft:exposed_copper"),
];

/// 2696, of items and blocks.
const DEEPSLATE: Renames = &[
    ("minecraft:grimstone", "minecraft:deepslate"),
    ("minecraft:grimstone_slab", "minecraft:cobbled_deepslate_slab"),
    ("minecraft:grimstone_stairs", "minecraft:cobbled_deepslate_stairs"),
    ("minecraft:grimstone_wall", "minecraft:cobbled_deepslate_wall"),
    ("minecraft:polished_grimstone", "minecraft:polished_deepslate"),
    ("minecraft:polished_grimstone_slab", "minecraft:polished_deepslate_slab"),
    ("minecraft:polished_grimstone_stairs", "minecraft:polished_deepslate_stairs"),
    ("minecraft:polished_grimstone_wall", "minecraft:polished_deepslate_wall"),
    ("minecraft:grimstone_tiles", "minecraft:deepslate_tiles"),
    ("minecraft:grimstone_tile_slab", "minecraft:deepslate_tile_slab"),
    ("minecraft:grimstone_tile_stairs", "minecraft:deepslate_tile_stairs"),
    ("minecraft:grimstone_tile_wall", "minecraft:deepslate_tile_wall"),
    ("minecraft:grimstone_bricks", "minecraft:deepslate_bricks"),
    ("minecraft:grimstone_brick_slab", "minecraft:deepslate_brick_slab"),
    ("minecraft:grimstone_brick_stairs", "minecraft:deepslate_brick_stairs"),
    ("minecraft:grimstone_brick_wall", "minecraft:deepslate_brick_wall"),
    ("minecraft:chiseled_grimstone", "minecraft:chiseled_deepslate"),
];

/// 2700, of blocks only: the vines had no item of these names.
const CAVE_VINES: Renames = &[
    ("minecraft:cave_vines_head", "minecraft:cave_vines"),
    ("minecraft:cave_vines_body", "minecraft:cave_vines_plant"),
];

/// 2717, of items and blocks.
const FLOWERING_AZALEA: Renames = &[("minecraft:azalea_leaves_flowers", "minecraft:flowering_azalea_leaves")];

// ---- Entities and spawners ----

/// 2702: an arrow or a trident that does not say who may pick it up can be by any player, unless
/// its field `player`, which goes, says that no player shot it.
fn arrows_say_who_picks_them_up(entity: &mut Nbt, _: &Step<'_>) {
    let arrow =
        matches!(text_or(entity, "id", ""), "minecraft:arrow" | "minecraft:spectral_arrow" | "minecraft:trident");
    if arrow && entity.get("pickup").is_none() {
        let from_player = bool_or(entity, "player", true);
        set(entity, "pickup", Nbt::Byte(from_player.into()));
        remove(entity, "player");
    }
}

/// 2831: the entity a spawner makes next is under `entity`, and so is each one it may make, in a
/// `data` that keeps what the potential spawn had beside its weight.
fn wrap_spawned_entities(spawner: &mut Nbt, _: &Step<'_>) {
    if let Some(entity) = remove(spawner, "SpawnData") {
        set(spawner, "SpawnData", compound([("entity", entity)]));
    }
    for potential in list_mut(spawner, "SpawnPotentials").into_iter().flatten() {
        let weight = int_or(potential, "Weight", 1);
        remove(potential, "Weight");
        rename(potential, "Entity", "entity");
        let data = std::mem::replace(potential, compound([]));
        *potential = compound([("weight", Nbt::Int(weight)), ("data", data)]);
    }
}

// ---- Statistics and advancements ----

/// 2710: the statistic of the time played.
const PLAY_TIME: Renames = &[("minecraft:play_one_minute", "minecraft:play_time")];

/// Renames the custom statistics of a player's file. Of two that become one, the last keeps its
/// value.
pub(crate) fn rename_statistics(file: &mut Nbt, table: Renames) {
    let custom = field_mut(file, "stats").and_then(|stats| field_mut(stats, "minecraft:custom"));
    let Some(Nbt::Compound(custom)) = custom else { return };
    for &(old, new) in table {
        let at = |name: &str| custom.iter().position(|(key, _)| key == name);
        let (Some(old), taken) = (at(old), at(new)) else { continue };
        custom[old].0 = new.to_owned();
        if let Some(taken) = taken {
            custom.remove(old.min(taken));
        }
    }
}

/// Renames the custom statistic a scoreboard objective counts.
pub(crate) fn rename_statistic_criterion(objective: &mut Nbt, table: Renames) {
    if let Some(criterion) = field_mut(objective, "CriteriaType")
        && text_or(criterion, "type", "") == "minecraft:custom"
    {
        rename_id_in(criterion, "id", table);
    }
}

/// 2846: advancements renamed, or moved to another tab.
const ADVANCEMENTS_OF_1_18: Renames = &[
    ("minecraft:husbandry/play_jukebox_in_meadows", "minecraft:adventure/play_jukebox_in_meadows"),
    ("minecraft:adventure/caves_and_cliff", "minecraft:adventure/fall_from_world_height"),
    ("minecraft:adventure/ride_strider_in_overworld_lava", "minecraft:nether/ride_strider_in_overworld_lava"),
];

/// Renames the advancements of a player's file, one written without its namespace too. Fails when
/// one is there twice, under both names or written in two ways.
pub(crate) fn rename_advancements(file: &mut Nbt, table: Renames) -> Fixed {
    if let Nbt::Compound(entries) = file {
        // `rename_keys` compares the keys as they are written.
        for (key, _) in entries.iter_mut().filter(|(key, _)| renamed(key, table).is_some()) {
            *key = namespaced_id(key).into_owned();
        }
    }
    rename_keys(file, table)
}
