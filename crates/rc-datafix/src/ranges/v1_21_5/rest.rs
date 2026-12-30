//! The other rules 4420 to 4769. Those of the client's options (4651, 4661) are not written: nothing
//! imports the official client's options.

use crate::ranges::v1_18::chunks::drop_light;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4420, 0, Kind::Entity, rename_cloud_particle).layouts(&[Kind::Entity]),
    rule(4424, 0, Kind::LevelSummary, |level, _| remove_feature_flags(level, &["minecraft:locator_bar"])),
    rule(4424, 0, Kind::Player, locator_bar_icon_style).nth(1),
    rule(4424, 0, Kind::Entity, locator_bar_icon_style).nth(2),
    rule(4535, 0, Kind::Entity, weather_state_to_text),
    rule(4537, 0, Kind::Chunk, drop_light),
    rule(4541, 0, Kind::BlockName, |name, _| rename_id(name, CHAIN)),
    rule(4541, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", CHAIN)),
    rule(4541, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, CHAIN)),
    rule(4541, 0, Kind::ItemName, |name, _| rename_id(name, CHAIN)).nth(1),
    rule(4649, 0, Kind::DataComponents, rename_trident_use_animation),
    rule(4650, 0, Kind::DebugProfile, rename_overlay_status),
    rule(4763, 0, Kind::DebugProfile, rename_looking_at_entries),
    rule(4763, 0, Kind::Entity, villager_data_is_final).nth(1),
    rule(4769, 0, Kind::Recipe, |name, _| rename_id(name, STONECUTTER_RECIPES)),
    fallible_rule(4769, 0, Kind::Advancements, |file, _| rename_advancements(file, STONECUTTER_ADVANCEMENTS)).nth(1),
];

// ---- Entities and players ----

/// 4420: an area effect cloud's `Particle` becomes `custom_particle`.
fn rename_cloud_particle(cloud: &mut Nbt, _: &Step<'_>) {
    if text_or(cloud, "id", "") != "minecraft:area_effect_cloud" {
        return;
    }
    if cloud.get("Particle").is_none() {
        // The map lists the new name from now on, but this one was never read.
        set_aside(cloud, "custom_particle");
    }
    rename(cloud, "Particle", "custom_particle");
}

/// 4424: the locator bar icon of a player or an entity gets the default style.
fn locator_bar_icon_style(holder: &mut Nbt, _: &Step<'_>) {
    if let Some(icon) = field_mut(holder, "locator_bar_icon") {
        set(icon, "style", text("minecraft:default"));
    }
}

/// 4535: a copper golem's weather state, a number, becomes a name.
fn weather_state_to_text(golem: &mut Nbt, _: &Step<'_>) {
    if text_or(golem, "id", "") != "minecraft:copper_golem" {
        return;
    }
    if let Some(state) = field_mut(golem, "weather_state") {
        *state = text(match as_i32(state) {
            Some(1) => "exposed",
            Some(2) => "weathered",
            Some(3) => "oxidized",
            _ => "unaffected",
        });
    }
}

/// 4763: the profession of every villager and zombie villager saved before is settled (two rules of
/// the game, one after the other).
fn villager_data_is_final(villager: &mut Nbt, _: &Step<'_>) {
    if matches!(text_or(villager, "id", ""), "minecraft:villager" | "minecraft:zombie_villager") {
        set(villager, "VillagerDataFinalized", Nbt::Byte(1));
    }
}

// ---- World, chunks, blocks, items ----

/// 4541: the block and the item.
const CHAIN: Renames = &[("minecraft:chain", "minecraft:iron_chain")];

/// 4649: the `spear` animation of a consumable item is now `trident`.
fn rename_trident_use_animation(components: &mut Nbt, step: &Step<'_>) {
    step.rename_component(components, "minecraft:consumable", &["minecraft:consumable"], false);
    if let Some(animation) = field_mut(components, "minecraft:consumable").and_then(|c| field_mut(c, "animation"))
        && animation.as_str() == Some("spear")
    {
        *animation = text("trident");
    }
}

// ---- The debug screen ----

/// 4650: the entries of the custom debug profile shown `inF3` are now shown `inOverlay`.
fn rename_overlay_status(profile: &mut Nbt, _: &Step<'_>) {
    let Some(Nbt::Compound(entries)) = field_mut(profile, "custom") else { return };
    for (_, status) in entries.iter_mut().filter(|(_, status)| status.as_str() == Some("inF3")) {
        *status = text("inOverlay");
    }
}

/// 4763: the two "looking at" entries of the custom debug profile are now those of the states; an
/// entry already there under the new name stays.
fn rename_looking_at_entries(profile: &mut Nbt, _: &Step<'_>) {
    let Some(custom) = field_mut(profile, "custom") else { return };
    for (old, new) in [
        ("minecraft:looking_at_block", "minecraft:looking_at_block_state"),
        ("minecraft:looking_at_fluid", "minecraft:looking_at_fluid_state"),
    ] {
        if let Some(status) = remove(custom, old)
            && custom.get(new).is_none()
        {
            set(custom, new, status);
        }
    }
}

// ---- Stonecutter recipes ----

/// 4769: recipes made at the stonecutter are named after what they are cut from.
#[rustfmt::skip]
const STONECUTTER_RECIPES: Renames = &[
    ("minecraft:chiseled_stone_bricks_stone_from_stonecutting", "minecraft:chiseled_stone_bricks_from_stone_stonecutting"),
    ("minecraft:end_stone_brick_slab_from_end_stone_brick_stonecutting", "minecraft:end_stone_brick_slab_from_end_stone_bricks_stonecutting"),
    ("minecraft:end_stone_brick_stairs_from_end_stone_brick_stonecutting", "minecraft:end_stone_brick_stairs_from_end_stone_bricks_stonecutting"),
    ("minecraft:end_stone_brick_wall_from_end_stone_brick_stonecutting", "minecraft:end_stone_brick_wall_from_end_stone_bricks_stonecutting"),
    ("minecraft:mossy_stone_brick_slab_from_mossy_stone_brick_stonecutting", "minecraft:mossy_stone_brick_slab_from_mossy_stone_bricks_stonecutting"),
    ("minecraft:mossy_stone_brick_stairs_from_mossy_stone_brick_stonecutting", "minecraft:mossy_stone_brick_stairs_from_mossy_stone_bricks_stonecutting"),
    ("minecraft:mossy_stone_brick_wall_from_mossy_stone_brick_stonecutting", "minecraft:mossy_stone_brick_wall_from_mossy_stone_bricks_stonecutting"),
    ("minecraft:prismarine_brick_slab_from_prismarine_stonecutting", "minecraft:prismarine_brick_slab_from_prismarine_bricks_stonecutting"),
    ("minecraft:prismarine_brick_stairs_from_prismarine_stonecutting", "minecraft:prismarine_brick_stairs_from_prismarine_bricks_stonecutting"),
    ("minecraft:quartz_slab_from_stonecutting", "minecraft:quartz_slab_from_quartz_block_stonecutting"),
    ("minecraft:stone_brick_walls_from_stone_stonecutting", "minecraft:stone_brick_wall_from_stone_stonecutting"),
];

/// Their advancements, by folder and recipe, both under `minecraft:recipes/`. The mossy wall also
/// changes folder, and is only looked for in the old one.
#[rustfmt::skip]
const STONECUTTER_ADVANCEMENTS: Renames = &[
    ("minecraft:recipes/building_blocks/chiseled_stone_bricks_stone_from_stonecutting", "minecraft:recipes/building_blocks/chiseled_stone_bricks_from_stone_stonecutting"),
    ("minecraft:recipes/building_blocks/end_stone_brick_slab_from_end_stone_brick_stonecutting", "minecraft:recipes/building_blocks/end_stone_brick_slab_from_end_stone_bricks_stonecutting"),
    ("minecraft:recipes/building_blocks/end_stone_brick_stairs_from_end_stone_brick_stonecutting", "minecraft:recipes/building_blocks/end_stone_brick_stairs_from_end_stone_bricks_stonecutting"),
    ("minecraft:recipes/decorations/end_stone_brick_wall_from_end_stone_brick_stonecutting", "minecraft:recipes/decorations/end_stone_brick_wall_from_end_stone_bricks_stonecutting"),
    ("minecraft:recipes/building_blocks/mossy_stone_brick_slab_from_mossy_stone_brick_stonecutting", "minecraft:recipes/building_blocks/mossy_stone_brick_slab_from_mossy_stone_bricks_stonecutting"),
    ("minecraft:recipes/building_blocks/mossy_stone_brick_stairs_from_mossy_stone_brick_stonecutting", "minecraft:recipes/building_blocks/mossy_stone_brick_stairs_from_mossy_stone_bricks_stonecutting"),
    ("minecraft:recipes/building_blocks/mossy_stone_brick_wall_from_mossy_stone_brick_stonecutting", "minecraft:recipes/decorations/mossy_stone_brick_wall_from_mossy_stone_bricks_stonecutting"),
    ("minecraft:recipes/building_blocks/prismarine_brick_slab_from_prismarine_stonecutting", "minecraft:recipes/building_blocks/prismarine_brick_slab_from_prismarine_bricks_stonecutting"),
    ("minecraft:recipes/building_blocks/prismarine_brick_stairs_from_prismarine_stonecutting", "minecraft:recipes/building_blocks/prismarine_brick_stairs_from_prismarine_bricks_stonecutting"),
    ("minecraft:recipes/building_blocks/quartz_slab_from_stonecutting", "minecraft:recipes/building_blocks/quartz_slab_from_quartz_block_stonecutting"),
    ("minecraft:recipes/decorations/stone_brick_walls_from_stone_stonecutting", "minecraft:recipes/decorations/stone_brick_wall_from_stone_stonecutting"),
];
