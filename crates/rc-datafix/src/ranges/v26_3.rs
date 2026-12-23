//! Rules 4996 to 5016, for the worlds of 26.2.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4996, 0, Kind::DataComponents, pot_decorations_to_sides).layouts(&[Kind::DataComponents]).whole(),
    fallible_rule(4996, 1, Kind::BlockEntity, pot_sherds_to_sides).layouts(&[Kind::BlockEntity]),
    rule(4997, 0, Kind::Chunk, recreate_blending_data),
    rule(5001, 0, Kind::DebugProfile, rename_post_effect_entry),
    rule(5002, 0, Kind::BlockEntity, signs_allow_op_features),
    rule(5006, 0, Kind::BlockState, block_state_field_names),
    rule(5007, 0, Kind::DataComponents, split_swing_animation),
    fallible_rule(5008, 0, Kind::ItemStack, explorer_map_items),
    rule(5008, 0, Kind::DataComponents, remove_map_color).nth(1),
    rule(5009, 0, Kind::Chunk, blending_heights_to_floats),
    rule(5012, 0, Kind::ItemName, |name, _| rename_id(name, EXPLORER_MAP_RENAMES)),
    rule(5013, 0, Kind::Chunk, merge_terrain_statuses),
    rule(5014, 0, Kind::DataComponents, remove_block_transformer),
    fallible_rule(5016, 0, Kind::ItemStack, unfilled_buried_treasure_map),
];

fn id(value: &Nbt) -> Option<&str> {
    value.get("id").and_then(Nbt::as_str)
}

// ---- Decorated pots ----

/// A list of four item identifiers (back, left, right, front) as four item stacks, one per side:
/// a missing or non-text entry is a brick; an empty identifier keeps the whole list as it was
/// (`None`). Pot decorations (4996) and decorated pot sherds (4996.1) share it.
fn id_list_to_sides(list: &Nbt) -> Option<Nbt> {
    let ids: Vec<Option<&str>> = match list {
        Nbt::List(entries) => entries.iter().map(Nbt::as_str).collect(),
        // Number arrays read as lists of numbers: no entry is an identifier.
        Nbt::ByteArray(_) | Nbt::IntArray(_) | Nbt::LongArray(_) => Vec::new(),
        _ => return None,
    };
    let mut sides = Vec::with_capacity(4);
    for (i, side) in ["back", "left", "right", "front"].into_iter().enumerate() {
        let id = ids.get(i).copied().flatten().unwrap_or("minecraft:brick");
        if id.is_empty() {
            return None;
        }
        sides.push((side, compound([("id", text(id))])));
    }
    Some(compound(sides))
}

/// 4996: the `pot_decorations` component, a list of ids, becomes four sides.
fn pot_decorations_to_sides(components: &mut Nbt, _: &Step<'_>) {
    if let Some(decorations) = field_mut(components, "minecraft:pot_decorations")
        && let Some(sides) = id_list_to_sides(decorations)
    {
        *decorations = sides;
    }
}

/// 4996.1: a decorated pot's sherds, a list of ids, become four sides; a pot without sherds gets
/// four bricks. Every decorated pot is read again.
fn pot_sherds_to_sides(block_entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if id(block_entity) != Some("minecraft:decorated_pot") {
        return Ok(());
    }
    step.write_out(Kind::BlockEntity, block_entity, &[])?;
    let sherds = block_entity.get("sherds").cloned().unwrap_or(Nbt::List(Vec::new()));
    let sides = id_list_to_sides(&sherds).unwrap_or(sherds);
    set(block_entity, "sherds", sides);
    step.read_again(Kind::BlockEntity, block_entity, &[])
}

// ---- Block entities, block states, the debug screen ----

/// 5001: the custom debug profile's `post_effect` entry is now `post_effects`.
fn rename_post_effect_entry(profile: &mut Nbt, _: &Step<'_>) {
    if let Some(custom) = field_mut(profile, "custom") {
        rename(custom, "minecraft:post_effect", "minecraft:post_effects");
    }
}

/// 5002: signs and hanging signs saved before allow their text's operator-only features.
fn signs_allow_op_features(block_entity: &mut Nbt, _: &Step<'_>) {
    if matches!(id(block_entity), Some("minecraft:sign" | "minecraft:hanging_sign")) {
        set(block_entity, "allow_op_features", Nbt::Byte(1));
    }
}

/// 5006: a block state's `Name` and `Properties` become `id` and `properties`.
fn block_state_field_names(state: &mut Nbt, _: &Step<'_>) {
    rename(state, "Name", "id");
    rename(state, "Properties", "properties");
}

// ---- Item stacks ----

/// 5007: the `swing_animation` component becomes both `attack_animation` and `interact_animation`.
fn split_swing_animation(components: &mut Nbt, _: &Step<'_>) {
    if let Some(animation) = remove(components, "minecraft:swing_animation") {
        set(components, "minecraft:attack_animation", animation.clone());
        set(components, "minecraft:interact_animation", animation);
    }
}

/// Per explorer decoration type (the `+` decoration of a filled map): the map's own item, and
/// the name key the map carried until then.
const EXPLORER_MAPS: &[(&str, &str, &str)] = &[
    ("minecraft:mansion", "minecraft:woodland_explorer_map", "filled_map.mansion"),
    ("minecraft:monument", "minecraft:ocean_explorer_map", "filled_map.monument"),
    ("minecraft:trial_chambers", "minecraft:trial_explorer_map", "filled_map.trial_chambers"),
    ("minecraft:jungle_temple", "minecraft:jungle_explorer_map", "filled_map.explorer_jungle"),
    ("minecraft:swamp_hut", "minecraft:swamp_explorer_map", "filled_map.explorer_swamp"),
    ("minecraft:village_desert", "minecraft:desert_village_map", "filled_map.village_desert"),
    ("minecraft:village_plains", "minecraft:plains_village_map", "filled_map.village_plains"),
    ("minecraft:village_savanna", "minecraft:savanna_village_map", "filled_map.village_savanna"),
    ("minecraft:village_snowy", "minecraft:snowy_village_map", "filled_map.village_snowy"),
    ("minecraft:village_taiga", "minecraft:taiga_village_map", "filled_map.village_taiga"),
    ("minecraft:red_x", "minecraft:buried_treasure_map", "filled_map.buried_treasure"),
];

/// 5008: a filled map with an explorer decoration becomes that explorer map's item; its name
/// component goes when it was the old explorer name. Such a map is read again.
fn explorer_map_items(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    if id(stack) != Some("minecraft:filled_map") {
        return Ok(());
    }
    let explorer = stack.get("components").and_then(|c| c.get("minecraft:map_decorations")).and_then(|d| d.get("+"));
    let Some(explorer) = explorer else { return Ok(()) };
    let decoration = namespaced_id(text_or(explorer, "type", ""));
    let Some(&(_, item, old_name_key)) = EXPLORER_MAPS.iter().find(|(kind, _, _)| *kind == decoration) else {
        return Ok(());
    };
    step.write_out(Kind::ItemStack, stack, &[])?;
    set(stack, "id", text(item));
    if let Some(components) = field_mut(stack, "components")
        && components.get("minecraft:item_name").and_then(plain_translation_key) == Some(old_name_key)
    {
        remove(components, "minecraft:item_name");
    }
    step.read_again(Kind::ItemStack, stack, &[])
}

/// 5008: the `map_color` component is dropped.
fn remove_map_color(components: &mut Nbt, _: &Step<'_>) {
    remove(components, "minecraft:map_color");
}

/// 5012: explorer map items take the name of what they lead to.
const EXPLORER_MAP_RENAMES: Renames = &[
    ("minecraft:ocean_explorer_map", "minecraft:ocean_monument_map"),
    ("minecraft:swamp_explorer_map", "minecraft:swamp_hut_map"),
    ("minecraft:trial_explorer_map", "minecraft:buried_trial_chambers_map"),
    ("minecraft:woodland_explorer_map", "minecraft:woodland_mansion_map"),
    ("minecraft:jungle_explorer_map", "minecraft:jungle_pyramid_map"),
];

/// 5014: the inline `block_transformer` component is dropped.
fn remove_block_transformer(components: &mut Nbt, _: &Step<'_>) {
    remove(components, "minecraft:block_transformer");
}

/// 5016: an empty map named with the old buried treasure key takes the new item key. The
/// components of every empty map are read again.
fn unfilled_buried_treasure_map(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    if id(stack) != Some("minecraft:map") {
        return Ok(());
    }
    step.write_out(Kind::ItemStack, stack, &["components"])?;
    if let Some(name) = field_mut(stack, "components").and_then(|c| field_mut(c, "minecraft:item_name"))
        && plain_translation_key(name) == Some("filled_map.buried_treasure")
    {
        set(name, "translate", text("item.minecraft.buried_treasure_map"));
    }
    step.read_again(Kind::ItemStack, stack, &["components"])
}

// ---- Chunks ----

/// Statuses before any terrain: a chunk there has nothing to blend with.
const BEFORE_TERRAIN: &[&str] =
    &["minecraft:empty", "minecraft:structure_starts", "minecraft:structure_references", "minecraft:biomes"];

/// The status in the field `name` with its namespace, `default` when it holds no text.
fn status_of(value: &Nbt, name: &str, default: &str) -> String {
    namespaced_id(text_or(value, name, default)).into_owned()
}

fn blending_data(min_section: i32, max_section: i32) -> Nbt {
    compound([("min_section", Nbt::Int(min_section)), ("max_section", Nbt::Int(max_section))])
}

/// 4997: the chunk's terrain blending data is dropped, then recreated in the overworld for a
/// chunk past the biome step (blending the full height, sections -4 to 20), or one regenerated
/// under y = 0 towards such a step (the old height, sections 0 to 16).
fn recreate_blending_data(chunk: &mut Nbt, step: &Step<'_>) {
    remove(chunk, "blending_data");
    if chunk.get("Status").is_none() || step.dimension != Some("minecraft:overworld") {
        return;
    }
    if !BEFORE_TERRAIN.contains(&status_of(chunk, "Status", "empty").as_str()) {
        set(chunk, "blending_data", blending_data(-4, 20));
    } else if let Some(retrogen) = chunk.get("below_zero_retrogen")
        && !BEFORE_TERRAIN.contains(&status_of(retrogen, "target_status", "empty").as_str())
    {
        set(chunk, "blending_data", blending_data(0, 16));
    }
}

/// 5009: the blending heights become floats; a height that is not a number (or the largest
/// double, "no value") becomes the largest float.
fn blending_heights_to_floats(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(heights) = field_mut(chunk, "blending_data").and_then(|b| field_mut(b, "heights")) else { return };
    let values: Vec<Option<f64>> = match heights {
        Nbt::List(entries) => entries.iter().map(as_f64).collect(),
        Nbt::ByteArray(a) => a.iter().map(|&b| Some(f64::from(b as i8))).collect(),
        Nbt::IntArray(a) => a.iter().map(|&v| Some(f64::from(v))).collect(),
        Nbt::LongArray(a) => a.iter().map(|&v| Some(v as f64)).collect(),
        // Not a list: read as an empty one.
        _ => Vec::new(),
    };
    *heights = Nbt::List(
        values
            .into_iter()
            .map(|v| match v {
                Some(v) if v != f64::MAX => Nbt::Float(v as f32),
                _ => Nbt::Float(f32::MAX),
            })
            .collect(),
    );
}

/// The steps between noise and carvers were merged into the terrain step.
const OLD_INTERMEDIATE_TERRAIN: &[&str] = &["minecraft:noise", "minecraft:surface"];

fn merged_status(status: &str) -> &str {
    match status {
        "minecraft:carvers" => "minecraft:terrain",
        s if OLD_INTERMEDIATE_TERRAIN.contains(&s) => "minecraft:biomes",
        s => s,
    }
}

/// 5013: the old terrain steps merge: `carvers` becomes `terrain`, `noise` and `surface` go back
/// to `biomes` (statuses and the under-zero regeneration's target). A chunk stopped in between
/// loses its blocks (only under y = 0 when only its regeneration target was past them), its
/// height maps and its blending data, to be made again.
fn merge_terrain_statuses(chunk: &mut Nbt, _: &Step<'_>) {
    let old_status = status_of(chunk, "Status", "minecraft:empty");
    set(chunk, "Status", text(merged_status(&old_status)));
    let mut old_target = None;
    if let Some(retrogen) = field_mut(chunk, "below_zero_retrogen") {
        let target = status_of(retrogen, "target_status", "minecraft:empty");
        set(retrogen, "target_status", text(merged_status(&target)));
        old_target = Some(target);
    }
    let status_between = OLD_INTERMEDIATE_TERRAIN.contains(&old_status.as_str());
    let target_between = old_target.as_deref().is_some_and(|t| OLD_INTERMEDIATE_TERRAIN.contains(&t));
    if status_between || target_between {
        let only_below_zero = old_target.is_some() && !target_between;
        remove_terrain_blocks(chunk, only_below_zero);
    }
}

fn remove_terrain_blocks(chunk: &mut Nbt, only_below_zero: bool) {
    remove(chunk, "Heightmaps");
    remove(chunk, "blending_data");
    for section in list_mut(chunk, "sections").into_iter().flatten() {
        // The game reads the height as a byte, 0 when absent.
        let y = int_or(section, "Y", 0) as i8;
        if !(only_below_zero && y >= 0) {
            // The game clears them even where they do not read.
            forget(section, "block_states");
        }
    }
}
