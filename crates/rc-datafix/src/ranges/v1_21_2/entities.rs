//! Rules on entities, players and their equipment: 4081, 4173, 4187, 4293, 4296, 4300 to 4303,
//! 4306, 4312, 4314.
//!
//! 4302 only adds two block entities to the map.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(4081, 0, Kind::Entity, salmon_size),
    rule(4173, 0, Kind::Entity, tnt_minecart_fuse),
    rule(4187, 0, Kind::Entity, follow_range),
    rule(4293, 0, Kind::Entity, gather_drop_chances),
    rule(4296, 0, Kind::Entity, effect_cloud_potion_duration),
    // In one pass with 4299: an entity that one uncovers in a painting item keeps its old saddle.
    fallible_rule(4300, 0, Kind::Entity, saddle_to_equipment).layouts(&[Kind::Entity]).same_pass(),
    rule(4301, 0, Kind::EntityEquipment, gather_equipment).layouts(&[Kind::EntityEquipment]),
    rule(4303, 0, Kind::Entity, fall_distance_to_double),
    rule(4303, 0, Kind::Player, fall_distance_to_double).nth(1),
    rule(4306, 0, Kind::Entity, split_thrown_potion).layouts(&[Kind::Entity]),
    rule(4312, 0, Kind::Player, equipment_out_of_inventory).layouts(&[Kind::Player]).whole(),
    // One rule of the game on two kinds.
    rule(4314, 0, Kind::Player, player_positions),
    rule(4314, 0, Kind::Entity, entity_positions),
];

fn id(entity: &Nbt) -> &str {
    text_or(entity, "id", "")
}

// ---- One kind of mob ----

/// 4081: a salmon is `medium` unless it is `large`.
fn salmon_size(entity: &mut Nbt, _: &Step<'_>) {
    if id(entity) == "minecraft:salmon" && text_or(entity, "type", "") != "large" {
        set(entity, "type", text("medium"));
    }
}

/// 4173: the fuse of a TNT minecart changes name.
fn tnt_minecart_fuse(entity: &mut Nbt, _: &Step<'_>) {
    if id(entity) == "minecraft:tnt_minecart" {
        rename(entity, "TNTFuse", "fuse");
    }
}

/// 4187: six mobs that still have the base follow range of before get the new one. The game has a
/// rule for each; no entity is concerned by two of them.
fn follow_range(entity: &mut Nbt, _: &Step<'_>) {
    let (old, new) = match id(entity) {
        "minecraft:villager" | "minecraft:bee" | "minecraft:allay" => (48.0, 16.0),
        "minecraft:llama" => (40.0, 16.0),
        "minecraft:piglin_brute" => (16.0, 12.0),
        "minecraft:warden" => (16.0, 24.0),
        _ => return,
    };
    let Some(attributes) = field_mut(entity, "attributes") else { return };
    array_to_list(attributes);
    if let Nbt::List(attributes) = attributes {
        for attribute in attributes {
            if namespaced_id(text_or(attribute, "id", "")) == "minecraft:follow_range" {
                // Written again as a double, whatever it was.
                let base = double_or(attribute, "base", 0.0);
                set(attribute, "base", Nbt::Double(if base == old { new } else { base }));
            }
        }
    } else {
        *attributes = Nbt::List(Vec::new());
    }
}

/// 4296: an area effect cloud says how much shorter than the potion its effects are.
fn effect_cloud_potion_duration(entity: &mut Nbt, _: &Step<'_>) {
    if id(entity) == "minecraft:area_effect_cloud" {
        set(entity, "potion_duration_scale", Nbt::Float(0.25));
    }
}

/// 4306: a thrown potion is a lingering one when the item it holds is, else a splash one.
fn split_thrown_potion(entity: &mut Nbt, _: &Step<'_>) {
    if id(entity) != "minecraft:potion" {
        return;
    }
    let lingering = entity.get("Item").is_some_and(|item| id(item) == "minecraft:lingering_potion");
    set(entity, "id", text(if lingering { "minecraft:lingering_potion" } else { "minecraft:splash_potion" }));
}

// ---- Equipment ----

/// The slots of the old lists of armor and of held items, in their order.
const ARMOR_SLOTS: &[&str] = &["feet", "legs", "chest", "head"];
const HAND_SLOTS: &[&str] = &["mainhand", "offhand"];

/// The chance that worn and held items drop, unless said otherwise.
const DEFAULT_DROP_CHANCE: f32 = 0.085;

/// 4293: the drop chances of armor, hands and body armor become `drop_chances`, by slot, where
/// only those that are not the default are written.
fn gather_drop_chances(entity: &mut Nbt, _: &Step<'_>) {
    let mut chances = Vec::new();
    for (name, slots) in [("ArmorDropChances", ARMOR_SLOTS), ("HandDropChances", HAND_SLOTS)] {
        let Some(mut list) = remove(entity, name) else { continue };
        array_to_list(&mut list);
        if let Nbt::List(list) = list {
            chances.extend(slots.iter().copied().zip(list));
        }
    }
    chances.extend(remove(entity, "body_armor_drop_chance").map(|chance| ("body", chance)));
    let chances = compound(chances.into_iter().filter_map(|(slot, chance)| {
        let chance = as_f32(&chance).filter(|chance| *chance != DEFAULT_DROP_CHANCE)?;
        Some((slot, Nbt::Float(chance)))
    }));
    if chances != compound([]) {
        set(entity, "drop_chances", chances);
    }
}

/// 4300: the saddle of a mount, an item in a field of its own or a flag, becomes one of its worn
/// items, which always drops. Every such mount is read again, saddled or not.
fn saddle_to_equipment(entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    let has_flag = match id(entity) {
        "minecraft:horse"
        | "minecraft:skeleton_horse"
        | "minecraft:zombie_horse"
        | "minecraft:donkey"
        | "minecraft:mule"
        | "minecraft:camel"
        | "minecraft:llama"
        | "minecraft:trader_llama" => false,
        "minecraft:pig" | "minecraft:strider" => true,
        _ => return Ok(()),
    };
    step.write_out(Kind::Entity, entity, &[])?;
    let saddle = if has_flag {
        let saddled = bool_or(entity, "Saddle", false);
        remove(entity, "Saddle");
        saddled.then(|| compound([("id", text("minecraft:saddle")), ("count", Nbt::Int(1))]))
    } else {
        remove(entity, "SaddleItem")
    };
    if let Some(saddle) = saddle {
        set(entity, "saddle", saddle);
        if let Some(chances) = child_mut(entity, "drop_chances") {
            set(chances, "saddle", Nbt::Float(2.0));
        }
    }
    step.read_again(Kind::Entity, entity, &[])
}

/// 4301: worn and held items, in two lists and two fields until then, become `equipment`, by slot.
/// In the lists, a stack without an identifier stood for an empty slot. The old fields that read
/// stay beside as they were read, like in the game.
fn gather_equipment(entity: &mut Nbt, _: &Step<'_>) {
    let mut equipment = Vec::new();
    for (name, slots) in [("ArmorItems", ARMOR_SLOTS), ("HandItems", HAND_SLOTS)] {
        if let Some(Nbt::List(stacks)) = remove(entity, name) {
            equipment.extend(slots.iter().copied().zip(stacks).filter(|(_, stack)| stack.get("id").is_some()));
        }
    }
    equipment.extend(remove(entity, "body_armor_item").map(|stack| ("body", stack)));
    equipment.extend(remove(entity, "saddle").map(|stack| ("saddle", stack)));
    if equipment.is_empty() {
        // One the entity already had: the game has not read it.
        set_aside(entity, "equipment");
    } else {
        set(entity, "equipment", compound(equipment));
    }
}

/// 4312: a player's worn armor and off hand item leave the inventory, where they had slots of
/// their own, for an `equipment` that is always there. The player is read again.
fn equipment_out_of_inventory(player: &mut Nbt, _: &Step<'_>) {
    let mut equipment = compound([]);
    if let Some(inventory) = field_mut(player, "Inventory") {
        array_to_list(inventory);
        let stacks = if let Nbt::List(stacks) = inventory { std::mem::take(stacks) } else { Vec::new() };
        let mut kept = Vec::with_capacity(stacks.len());
        for mut stack in stacks {
            let slot = match int_or(&stack, "Slot", -1) {
                100 => "feet",
                101 => "legs",
                102 => "chest",
                103 => "head",
                -106 => "offhand",
                _ => {
                    kept.push(stack);
                    continue;
                }
            };
            remove(&mut stack, "Slot");
            set(&mut equipment, slot, stack);
        }
        *inventory = Nbt::List(kept);
    }
    set(player, "equipment", equipment);
}

// ---- Fall distance, positions ----

/// 4303: how far an entity or a player has fallen, a float, becomes a double.
fn fall_distance_to_double(faller: &mut Nbt, _: &Step<'_>) {
    if let Some(distance) = remove(faller, "FallDistance") {
        // Through a float, even when it was a double already.
        set(faller, "fall_distance", Nbt::Double(as_f32(&distance).unwrap_or(0.0).into()));
    }
}

/// Takes the three fields of a position, when all three are numbers, as an int array.
fn take_position(value: &mut Nbt, fields: [&str; 3]) -> Option<Nbt> {
    let [Some(x), Some(y), Some(z)] = fields.map(|name| value.get(name).and_then(as_i32)) else { return None };
    for name in fields {
        remove(value, name);
    }
    Some(Nbt::IntArray(vec![x, y, z]))
}

/// The three fields of a position become the field `joined`, unless one of them is no number.
pub(crate) fn join_position(value: &mut Nbt, fields: [&str; 3], joined: &str) {
    if let Some(position) = take_position(value, fields) {
        set(value, joined, position);
    }
}

fn join_sleeping_position(sleeper: &mut Nbt) {
    join_position(sleeper, ["SleepingX", "SleepingY", "SleepingZ"], "sleeping_pos");
}

/// 4314: a player's positions become one field each; what goes with the respawn point joins it in
/// `respawn`, if it has a position.
fn player_positions(player: &mut Nbt, _: &Step<'_>) {
    join_sleeping_position(player);
    if let Some(position) = take_position(player, ["SpawnX", "SpawnY", "SpawnZ"]) {
        let mut respawn = compound([("pos", position)]);
        for (old, new) in [("SpawnAngle", "angle"), ("SpawnDimension", "dimension"), ("SpawnForced", "forced")] {
            if let Some(value) = remove(player, old) {
                set(&mut respawn, new, value);
            }
        }
        set(player, "respawn", respawn);
    }
    if let Some(entered) = remove(player, "enteredNetherPosition") {
        let position = ["x", "y", "z"].map(|axis| Nbt::Double(double_or(&entered, axis, 0.0)));
        set(player, "entered_nether_pos", Nbt::List(position.into()));
    }
}

/// 4314: the positions of entities become one field each; a few fields of the same mobs change
/// name, and the place a turtle travels to is dropped.
fn entity_positions(entity: &mut Nbt, _: &Step<'_>) {
    join_sleeping_position(entity);
    match id(entity) {
        "minecraft:vex" => {
            rename(entity, "LifeTicks", "life_ticks");
            join_position(entity, ["BoundX", "BoundY", "BoundZ"], "bound_pos");
        }
        "minecraft:phantom" => {
            rename(entity, "Size", "size");
            join_position(entity, ["AX", "AY", "AZ"], "anchor_pos");
        }
        "minecraft:turtle" => {
            for name in ["TravelPosX", "TravelPosY", "TravelPosZ"] {
                remove(entity, name);
            }
            join_position(entity, ["HomePosX", "HomePosY", "HomePosZ"], "home_pos");
            rename(entity, "HasEgg", "has_egg");
        }
        "minecraft:item_frame" | "minecraft:glow_item_frame" | "minecraft:painting" | "minecraft:leash_knot" => {
            join_position(entity, ["TileX", "TileY", "TileZ"], "block_pos");
        }
        _ => {}
    }
}
