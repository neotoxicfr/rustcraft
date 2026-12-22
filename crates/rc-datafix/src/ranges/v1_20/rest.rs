//! The other rules 3564 to 3816.

use crate::SavedData;
use crate::ranges::v1_18::chunks::position_to_ints;
use crate::ranges::*;

const MAP_DATA: Kind = Kind::SavedData(SavedData::MapData);

pub(crate) const RULES: &[Rule] = &[
    fallible_rule(3564, 0, Kind::BlockEntity, |sign, step| repair_sign(sign, step, "minecraft:sign")),
    fallible_rule(3564, 1, Kind::BlockEntity, |sign, step| repair_sign(sign, step, "minecraft:hanging_sign")),
    rule(3565, 0, Kind::SavedData(SavedData::RandomSequences), nest_sequences),
    fallible_rule(3566, 0, Kind::SavedData(SavedData::Scoreboard), name_display_slots),
    fallible_rule(3683, 0, Kind::Entity, tnt_block_and_fuse).layouts(&[Kind::Entity]),
    rule(3685, 0, Kind::Entity, projectile_item).layouts(&[Kind::Entity]),
    rule(3692, 0, Kind::BlockName, |name, _| rename_id(name, SHORT_GRASS)),
    rule(3692, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", SHORT_GRASS)),
    rule(3692, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, SHORT_GRASS)),
    rule(3692, 0, Kind::ItemName, |name, _| rename_id(name, SHORT_GRASS)).nth(1),
    rule(3800, 0, Kind::ItemName, |name, _| rename_id(name, TURTLE_SCUTE)),
    rule(3803, 0, Kind::ItemStack, rename_sweeping),
    rule(3807, 1, MAP_DATA, banner_positions),
    fallible_rule(3808, 0, Kind::Entity, |horse, step| body_armor(horse, step, "minecraft:horse", "ArmorItem"))
        .layouts(&[Kind::Entity]),
    fallible_rule(3808, 1, Kind::Entity, |llama, step| body_armor(llama, step, "minecraft:llama", "DecorItem"))
        .layouts(&[Kind::Entity]),
    fallible_rule(3808, 2, Kind::Entity, |llama, step| body_armor(llama, step, "minecraft:trader_llama", "DecorItem"))
        .layouts(&[Kind::Entity]),
    rule(3809, 0, Kind::Entity, chest_slots_from_zero),
    rule(3812, 0, Kind::Entity, double_wolf_health),
    rule(3813, 0, Kind::Entity, entity_positions),
    rule(3813, 0, Kind::BlockEntity, block_entity_positions),
    rule(3813, 0, MAP_DATA, map_markers).layouts(&[MAP_DATA]).whole(),
    rule(3813, 0, Kind::ItemStack, compass_target),
    rule(3814, 0, Kind::ItemStack, |stack, _| {
        if let Some(tag) = field_mut(stack, "tag") {
            rename_in_list(tag, "AttributeModifiers", "AttributeName", JUMP_STRENGTH);
        }
    }),
    rule(3814, 0, Kind::Entity, |entity, _| rename_in_list(entity, "Attributes", "Name", JUMP_STRENGTH)),
    rule(3814, 0, Kind::Player, |player, _| rename_in_list(player, "Attributes", "Name", JUMP_STRENGTH)),
];

/// 3692, for blocks and items.
const SHORT_GRASS: Renames = &[("minecraft:grass", "minecraft:short_grass")];
/// 3800.
const TURTLE_SCUTE: Renames = &[("minecraft:scute", "minecraft:turtle_scute")];
/// 3803.
const SWEEPING_EDGE: Renames = &[("minecraft:sweeping", "minecraft:sweeping_edge")];
/// 3814.
const JUMP_STRENGTH: Renames = &[("minecraft:horse.jump_strength", "minecraft:generic.jump_strength")];

fn id(value: &Nbt) -> &str {
    text_or(value, "id", "")
}

/// The list `name` of `holder`, to change, where the game makes a new list of the field: what is
/// not a list becomes an empty one.
fn rebuilt_list<'a>(holder: &'a mut Nbt, name: &str) -> Option<&'a mut Vec<Nbt>> {
    let field = field_mut(holder, name)?;
    array_to_list(field);
    if !matches!(field, Nbt::List(_)) {
        *field = Nbt::List(Vec::new());
    }
    list_mut(holder, name)
}

/// Renames the identifier in the field `field` of every element of the list `list`.
fn rename_in_list(holder: &mut Nbt, list: &str, field: &str, table: Renames) {
    if let Some(list) = field_mut(holder, list) {
        array_to_list(list);
    }
    for element in list_mut(holder, list).into_iter().flatten() {
        rename_id_in(element, field, table);
    }
}

// ---- Signs ----

/// An empty line, the way the game writes it.
const EMPTY_LINE: &str = r#"{"text":""}"#;

/// The fields a sign had when it was written on one side only.
#[rustfmt::skip]
const ONE_SIDED_FIELDS: &[&str] = &[
    "Text1", "Text2", "Text3", "Text4", "FilteredText1", "FilteredText2", "FilteredText3",
    "FilteredText4", "Color", "GlowingText",
];

/// 3564, 3564.1 (hanging signs): what an older conversion got wrong on a sign. The fields of its
/// single side stayed there, and its filtered lines were empty where nothing was filtered. The signs
/// 3439 has just converted are right: they only lose the mark it leaves on them.
fn repair_sign(sign: &mut Nbt, step: &Step<'_>, kind: &str) -> Fixed {
    if id(sign) != kind {
        return Ok(());
    }
    if bool_or(sign, "_filtered_correct", false) {
        remove(sign, "_filtered_correct");
        return Ok(());
    }
    step.write_out(Kind::BlockEntity, sign, &[])?;
    for side in ["front_text", "back_text"] {
        if let Some(side) = field_mut(sign, side) {
            repair_filtered_lines(side);
        }
    }
    for field in ONE_SIDED_FIELDS {
        remove(sign, field);
    }
    step.read_again(Kind::BlockEntity, sign, &[])
}

/// An empty filtered line takes the text of the line; the filtered lines go when they are all the
/// same as the lines.
fn repair_filtered_lines(side: &mut Nbt) {
    let lines = |name: &str| {
        let mut lines = side.get(name)?.clone();
        array_to_list(&mut lines);
        if let Nbt::List(lines) = lines { Some(lines) } else { None }
    };
    let Some(mut filtered) = lines("filtered_messages") else { return };
    let messages = lines("messages").unwrap_or_default();
    for (line, message) in filtered.iter_mut().zip(&messages) {
        if line.as_str() == Some(EMPTY_LINE) {
            *line = message.clone();
        }
    }
    if filtered == messages {
        remove(side, "filtered_messages");
    } else {
        set(side, "filtered_messages", Nbt::List(filtered));
    }
}

// ---- Entities ----

/// 3683: a primed TNT says which block it is, and its fuse is `fuse` (`Fuse` stays beside).
fn tnt_block_and_fuse(entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if id(entity) != "minecraft:tnt" {
        return Ok(());
    }
    step.write_out(Kind::Entity, entity, &[])?;
    set(entity, "block_state", compound([("Name", text("minecraft:tnt"))]));
    if let Some(fuse) = entity.get("Fuse").cloned() {
        set(entity, "fuse", fuse);
    }
    step.read_again(Kind::Entity, entity, &[])
}

/// 3685: arrows hold the item they are picked up as, and a trident's takes the same name.
fn projectile_item(entity: &mut Nbt, _: &Step<'_>) {
    let arrow = match id(entity) {
        "minecraft:trident" => {
            match remove(entity, "Trident") {
                Some(trident) => set(entity, "item", trident),
                None => set_aside(entity, "item"),
            }
            return;
        }
        // Compared as it is written.
        "minecraft:arrow" if text_or(entity, "Potion", "minecraft:empty") == "minecraft:empty" => "minecraft:arrow",
        "minecraft:arrow" => "minecraft:tipped_arrow",
        "minecraft:spectral_arrow" => "minecraft:spectral_arrow",
        _ => return,
    };
    // The game writes the arrow out and reads it again: all it lists, a block state, always reads.
    set(entity, "item", compound([("id", text(arrow)), ("Count", Nbt::Int(1))]));
}

/// 3808, 3808.1 (llamas) and 3808.2 (traders' llamas): the armor or the carpet, in the field `old`,
/// becomes the body armor; a horse also had it on its chest. Every such animal is read again.
fn body_armor(entity: &mut Nbt, step: &Step<'_>, animal: &str, old: &str) -> Fixed {
    if id(entity) != animal {
        return Ok(());
    }
    step.write_out(Kind::Entity, entity, &[])?;
    if let Some(armor) = remove(entity, old) {
        if animal == "minecraft:horse" {
            for (field, bare) in [("ArmorItems", compound([])), ("ArmorDropChances", Nbt::Float(0.085))] {
                if let Some(chest) = rebuilt_list(entity, field).and_then(|items| items.get_mut(2)) {
                    *chest = bare;
                }
            }
        }
        set(entity, "body_armor_item", armor);
        set(entity, "body_armor_drop_chance", Nbt::Float(2.0));
    }
    step.read_again(Kind::Entity, entity, &[])
}

/// 3809: the slots of an animal's chest are counted from 0, no longer from 2.
fn chest_slots_from_zero(entity: &mut Nbt, _: &Step<'_>) {
    if !matches!(id(entity), "minecraft:llama" | "minecraft:trader_llama" | "minecraft:mule" | "minecraft:donkey") {
        return;
    }
    for stack in list_mut(entity, "Items").into_iter().flatten() {
        if let Some(slot) = field_mut(stack, "Slot") {
            *slot = Nbt::Byte(as_i32(slot).unwrap_or(2).wrapping_sub(2) as i8);
        }
    }
}

/// 3812: a wolf whose highest health is 20, a tamed one's, now has 40, and twice its health.
fn double_wolf_health(entity: &mut Nbt, _: &Step<'_>) {
    if id(entity) != "minecraft:wolf" {
        return;
    }
    let mut doubled = false;
    for attribute in rebuilt_list(entity, "Attributes").into_iter().flatten() {
        if namespaced_id(text_or(attribute, "Name", "")) == "minecraft:generic.max_health"
            && let Some(base) = field_mut(attribute, "Base")
            && as_f64(base) == Some(20.0)
        {
            *base = Nbt::Double(40.0);
            doubled = true;
        }
    }
    if doubled && let Some(health) = field_mut(entity, "Health") {
        *health = Nbt::Float(as_f32(health).unwrap_or(0.0) * 2.0);
    }
}

// ---- Block positions ----

/// The position in the field `old` moves to `new`, even when it cannot be converted.
fn move_position(holder: &mut Nbt, old: &str, new: &str) {
    if let Some(mut position) = remove(holder, old) {
        position_to_ints(&mut position);
        set(holder, new, position);
    }
}

/// 3807.1: the positions of a map's banners.
fn banner_positions(map: &mut Nbt, _: &Step<'_>) {
    let Some(data) = field_mut(map, "data") else { return };
    for banner in list_mut(data, "banners").into_iter().flatten() {
        if let Some(position) = field_mut(banner, "Pos") {
            position_to_ints(position);
        }
    }
}

/// 3813: the positions entities remember, and where they are leashed.
fn entity_positions(entity: &mut Nbt, _: &Step<'_>) {
    let fields: &[(&str, &str)] = match id(entity) {
        "minecraft:bee" => &[("HivePos", "hive_pos"), ("FlowerPos", "flower_pos")],
        "minecraft:end_crystal" => &[("BeamTarget", "beam_target")],
        "minecraft:wandering_trader" => &[("WanderTarget", "wander_target")],
        "minecraft:witch"
        | "minecraft:ravager"
        | "minecraft:pillager"
        | "minecraft:illusioner"
        | "minecraft:evoker"
        | "minecraft:vindicator" => &[("PatrolTarget", "patrol_target")],
        _ => &[],
    };
    for (old, new) in fields {
        move_position(entity, old, new);
    }
    move_position(entity, "Leash", "leash");
}

/// 3813: the positions block entities remember.
fn block_entity_positions(block_entity: &mut Nbt, _: &Step<'_>) {
    match id(block_entity) {
        "minecraft:beehive" => move_position(block_entity, "FlowerPos", "flower_pos"),
        "minecraft:end_gateway" => move_position(block_entity, "ExitPortal", "exit_portal"),
        _ => {}
    }
}

/// 3813: a map's frames and banners. The positions of the banners are converted since 3807.1.
fn map_markers(map: &mut Nbt, _: &Step<'_>) {
    let Some(data) = field_mut(map, "data") else { return };
    for frame in rebuilt_list(data, "frames").into_iter().flatten() {
        move_position(frame, "Pos", "pos");
        rename(frame, "Rotation", "rotation");
        rename(frame, "EntityId", "entity_id");
    }
    for banner in rebuilt_list(data, "banners").into_iter().flatten() {
        rename(banner, "Pos", "pos");
        rename(banner, "Color", "color");
        rename(banner, "Name", "name");
    }
}

/// 3813: the lodestone a compass points to, under the same name.
fn compass_target(stack: &mut Nbt, _: &Step<'_>) {
    if id(stack) == "minecraft:compass"
        && let Some(position) = field_mut(stack, "tag").and_then(|tag| field_mut(tag, "LodestonePos"))
    {
        position_to_ints(position);
    }
}

// ---- Other data ----

/// 3565: the random sequences leave room beside them for their settings.
fn nest_sequences(file: &mut Nbt, _: &Step<'_>) {
    if let Some(sequences) = remove(file, "data") {
        set(file, "data", compound([("sequences", sequences)]));
    }
}

/// 3566: the names of the places a scoreboard is displayed in, compared as they are written.
const DISPLAY_SLOTS: Renames = &[
    ("slot_0", "list"),
    ("slot_1", "sidebar"),
    ("slot_2", "below_name"),
    ("slot_3", "sidebar.team.black"),
    ("slot_4", "sidebar.team.dark_blue"),
    ("slot_5", "sidebar.team.dark_green"),
    ("slot_6", "sidebar.team.dark_aqua"),
    ("slot_7", "sidebar.team.dark_red"),
    ("slot_8", "sidebar.team.dark_purple"),
    ("slot_9", "sidebar.team.gold"),
    ("slot_10", "sidebar.team.gray"),
    ("slot_11", "sidebar.team.dark_gray"),
    ("slot_12", "sidebar.team.blue"),
    ("slot_13", "sidebar.team.green"),
    ("slot_14", "sidebar.team.aqua"),
    ("slot_15", "sidebar.team.red"),
    ("slot_16", "sidebar.team.light_purple"),
    ("slot_17", "sidebar.team.yellow"),
    ("slot_18", "sidebar.team.white"),
];

/// 3566: display slots by name. Like the game, fails when a slot is there under both names.
fn name_display_slots(file: &mut Nbt, _: &Step<'_>) -> Fixed {
    match field_mut(file, "data").and_then(|data| field_mut(data, "DisplaySlots")) {
        Some(slots) => rename_keys(slots, DISPLAY_SLOTS),
        None => Ok(()),
    }
}

/// 3803: the enchantment `sweeping`, on items and in books.
fn rename_sweeping(stack: &mut Nbt, _: &Step<'_>) {
    if let Some(tag) = field_mut(stack, "tag") {
        rename_in_list(tag, "Enchantments", "id", SWEEPING_EDGE);
        rename_in_list(tag, "StoredEnchantments", "id", SWEEPING_EDGE);
    }
}
