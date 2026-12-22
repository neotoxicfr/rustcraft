//! The other rules 4420 to 4769. Those of the client's options (4651, 4661) are not written: nothing
//! imports the official client's options.

use crate::map::{self, Node, Schema};
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4420, 0, Kind::Entity, rename_cloud_particle).layouts(&[Kind::Entity]),
    rule(4424, 0, Kind::LevelSummary, |level, _| remove_feature_flags(level, &["minecraft:locator_bar"])),
    rule(4424, 0, Kind::Player, |player, _| icon_replaces_its_holder(player, Kind::Player)).nth(1),
    rule(4424, 0, Kind::Entity, |entity, _| icon_replaces_its_holder(entity, Kind::EntityTree)).nth(2),
    rule(4535, 0, Kind::Entity, weather_state_to_text),
    rule(4537, 0, Kind::Chunk, drop_saved_light),
    rule(4541, 0, Kind::BlockName, |name, _| rename_id(name, CHAIN)),
    rule(4541, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", CHAIN)),
    rule(4541, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, CHAIN)),
    rule(4541, 0, Kind::ItemName, |name, _| rename_id(name, CHAIN)).nth(1),
    rule(4649, 0, Kind::DataComponents, rename_trident_use_animation),
    rule(4650, 0, Kind::DebugProfile, rename_overlay_status),
    rule(4763, 0, Kind::DebugProfile, rename_looking_at_entries),
    rule(4763, 0, Kind::Entity, villager_data_is_final).nth(1),
    rule(4769, 0, Kind::Recipe, |name, _| rename_id(name, STONECUTTER_RECIPES)),
    fallible_rule(4769, 0, Kind::Advancements, rename_stonecutter_advancements).nth(1),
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

/// 4424: the locator bar icon of a player or an entity gets the default style, and then, the game's
/// oddity, takes the place of its holder: only the fields the map lists for the holder (of `kind`)
/// and that did read are left beside those of the icon. An icon that is no compound is all that is
/// left; an entity can then no longer be written, and the file stays as it was. The fields of the
/// icon were never read: those the map lists for the holder stay as they are.
fn icon_replaces_its_holder(holder: &mut Nbt, kind: Kind) {
    let Some(mut icon) = remove(holder, "locator_bar_icon") else { return };
    set(&mut icon, "style", text("minecraft:default"));
    let id = text_or(holder, "id", "").to_owned();
    if let Nbt::Compound(fields) = &icon {
        let names = fields.iter().map(|(name, _)| name);
        let listed: Vec<String> = names.filter(|name| lists(Node::Of(kind), &id, name)).cloned().collect();
        for name in &listed {
            set_aside(&mut icon, name);
        }
    }
    let Nbt::Compound(fields) = std::mem::replace(holder, icon) else { return };
    for (name, value) in fields {
        if lists(Node::Of(kind), &id, &name) {
            set(holder, &name, value);
        }
    }
}

/// At 4424, the map lists the field `name` at `node`, in data whose identifier is `id`.
fn lists(node: Node, id: &str, name: &str) -> bool {
    let schema = Schema::of_version(4424);
    match node {
        Node::Of(kind) => lists(map::shape(kind, schema), id, name),
        Node::Fields(fields) => fields.iter().any(|(field, _)| *field == name),
        Node::All(parts) => parts.iter().any(|part| lists(*part, id, name)),
        Node::Choice { key, namespaced, cases, plain } => {
            key == name || map::choice(id, namespaced, cases, plain, schema).is_some_and(|case| lists(case, id, name))
        }
        _ => false,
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

/// Moves the feature flags `flags` of a world from its enabled features to its removed ones, once
/// per entry. Removed features that are no list are only replaced when there is one to add.
pub(crate) fn remove_feature_flags(level: &mut Nbt, flags: &[&str]) {
    let mut removed = level.get("removed_features").cloned().unwrap_or(Nbt::List(Vec::new()));
    array_to_list(&mut removed);
    let mut removed = if let Nbt::List(removed) = removed { removed } else { Vec::new() };
    if let Some(enabled) = field_mut(level, "enabled_features") {
        array_to_list(enabled);
        if let Nbt::List(enabled) = enabled {
            removed.extend(enabled.extract_if(.., |flag| flag.as_str().is_some_and(|flag| flags.contains(&flag))));
        }
    }
    if !removed.is_empty() {
        set(level, "removed_features", Nbt::List(removed));
    }
}

/// 4537: the saved light goes, to be computed again.
fn drop_saved_light(chunk: &mut Nbt, _: &Step<'_>) {
    remove(chunk, "isLightOn");
    for section in list_mut(chunk, "sections").into_iter().flatten() {
        remove(section, "BlockLight");
        remove(section, "SkyLight");
    }
}

/// 4541: the block and the item.
const CHAIN: Renames = &[("minecraft:chain", "minecraft:iron_chain")];

/// 4649: the `spear` animation of a consumable item is now `trident`.
fn rename_trident_use_animation(components: &mut Nbt, _: &Step<'_>) {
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

/// 4769: a player's advancements take the names of those recipes. Fails when one is there under both.
fn rename_stonecutter_advancements(file: &mut Nbt, _: &Step<'_>) -> Fixed {
    if let Nbt::Compound(entries) = file {
        // The game also renames one written without its namespace, which `rename_keys` leaves.
        for (name, _) in entries.iter_mut().filter(|(name, _)| renamed(name, STONECUTTER_ADVANCEMENTS).is_some()) {
            *name = namespaced_id(name).into_owned();
        }
    }
    rename_keys(file, STONECUTTER_ADVANCEMENTS)
}
