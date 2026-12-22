//! Rules on items, blocks and players, among 100 to 1125, and on the fields entities have of their
//! own ([`super::entities`]: the identifiers of entities and block entities, and riders).
//!
//! The game's rules of 501 and 808 only make identifiers known: they are in the map. Those of 505
//! and 816 change the official client's options, which nothing imports.

use crate::map::{Layouts, Schema};
use crate::ranges::v1_13::rest::plain_text_to_component;
use crate::ranges::v1_14::uuids::parse_text;
use crate::ranges::v1_21_2::json::Json;
use crate::ranges::*;
use crate::tables::tables;
use crate::walk;

pub(crate) const RULES: &[Rule] = &[
    // One rule of the game, in two passes.
    rule(100, 0, Kind::Entity, split_drop_chances),
    rule(100, 0, Kind::EntityEquipment, split_equipment).layouts(&[Kind::EntityEquipment]),
    rule(101, 0, Kind::Entity, villagers_pick_up_loot),
    fallible_rule(102, 0, Kind::ItemStack, item_number_to_name).layouts(&[Kind::ItemStack]),
    rule(102, 0, Kind::ItemStack, potion_damage_to_name).nth(1),
    fallible_rule(105, 0, Kind::ItemStack, spawn_egg_damage_to_entity),
    fallible_rule(106, 0, Kind::ItemStack, refuse_spawners_of_rewritten_eggs),
    rule(106, 0, Kind::UntaggedSpawner, spawned_ids_to_entities).nth(1).layouts(&[Kind::UntaggedSpawner]).whole(),
    fallible_rule(108, 0, Kind::Entity, split_text_uuid),
    rule(109, 0, Kind::Entity, health_to_float),
    rule(110, 0, Kind::Entity, saddle_flag_to_item),
    fallible_rule(111, 0, Kind::Entity, turn_hanging_entities),
    rule(113, 0, Kind::Entity, remove_zero_drop_chances),
    rule(143, 0, Kind::Entity, tipped_arrows_are_arrows).layouts(&[Kind::Entity]),
    rule(147, 0, Kind::Entity, remove_silence_of_armor_stands),
    rule(165, 0, Kind::BlockEntity, sign_lines_to_strict_json),
    rule(165, 0, Kind::ItemStack, book_pages_to_strict_json).nth(1),
    rule(502, 0, Kind::ItemName, |name, _| rename_id(name, COOKED_FISH)),
    rule(502, 0, Kind::Entity, number_zombie_villagers).nth(1),
    rule(804, 0, Kind::ItemStack, banner_base_to_damage),
    rule(806, 0, Kind::ItemStack, potions_are_water_by_default),
    rule(808, 1, Kind::Entity, shulkers_are_purple_by_default),
    fallible_rule(813, 0, Kind::ItemStack, refuse_filled_shulker_boxes),
    rule(813, 0, Kind::BlockEntity, remove_shulker_box_color).nth(1),
    rule(820, 0, Kind::ItemName, |name, _| rename_id(name, TOTEM)),
    // Nothing but a reading: entities on the shoulders and the recipe book, stacks named again.
    rule(1022, 0, Kind::Player, |_, _| {}).layouts(&[Kind::Player]).whole(),
    rule(1125, 0, Kind::Chunk, give_beds_a_block_entity).layouts(&[Kind::BlockEntity]),
    rule(1125, 0, Kind::ItemStack, bed_items_are_red).nth(1),
];

fn has_id(value: &Nbt, id: &str) -> bool {
    text_or(value, "id", "") == id
}

/// The block entity a stack carries, when it reads.
fn carried_block_entity(stack: &Nbt) -> Option<&Nbt> {
    stack.get("tag")?.get("BlockEntityTag")
}

/// The elements of a list or of an array, which the game reads as one; `None` for anything else.
fn elements(value: &Nbt) -> Option<Vec<Nbt>> {
    let mut list = value.clone();
    array_to_list(&mut list);
    if let Nbt::List(items) = list { Some(items) } else { None }
}

// ---- Entities ----

/// 100, first pass: the five chances to drop what is worn, the hand's first, in two lists. One
/// already there is kept.
fn split_drop_chances(entity: &mut Nbt, _: &Step<'_>) {
    let Some(chances) = remove(entity, "DropChances").as_ref().and_then(elements) else { return };
    let chance = |slot: usize| Nbt::Float(chances.get(slot).and_then(as_f32).unwrap_or(0.0));
    let hands = Nbt::List(vec![chance(0), Nbt::Float(0.0)]);
    let armor = Nbt::List([1, 2, 3, 4].map(chance).into());
    for (name, chances) in [("HandDropChances", hands), ("ArmorDropChances", armor)] {
        if entity.get(name).is_none() {
            set(entity, name, chances);
        }
    }
}

/// 100, second pass: the held item, then the four pieces of armor from the feet up, in two lists,
/// the second hand being empty. An empty place is `{}`.
fn split_equipment(entity: &mut Nbt, _: &Step<'_>) {
    for name in ["HandItems", "ArmorItems", "body_armor_item", "saddle"] {
        set_aside(entity, name);
    }
    let Some(Nbt::List(worn)) = remove(entity, "Equipment") else { return };
    let mut worn = worn.into_iter();
    let Some(held) = worn.next() else { return };
    set(entity, "HandItems", Nbt::List(vec![held, compound([])]));
    let mut armor: Vec<Nbt> = worn.take(4).collect();
    if !armor.is_empty() {
        armor.resize(4, compound([]));
        set(entity, "ArmorItems", Nbt::List(armor));
    }
}

/// 101.
fn villagers_pick_up_loot(entity: &mut Nbt, _: &Step<'_>) {
    if has_id(entity, "Villager") {
        set(entity, "CanPickUpLoot", Nbt::Byte(1));
    }
}

/// 108: an identifier written as a text becomes two longs. The game stops on one it cannot read.
fn split_text_uuid(entity: &mut Nbt, _: &Step<'_>) -> Fixed {
    if let Some(uuid) = entity.get("UUID").and_then(Nbt::as_str) {
        let (most, least) = parse_text(uuid).ok_or("a malformed UUID")?;
        remove(entity, "UUID");
        set(entity, "UUIDMost", Nbt::Long(most));
        set(entity, "UUIDLeast", Nbt::Long(least));
    }
    Ok(())
}

/// 109, of every entity, dropped items included: the game has a list of mobs here and does not use
/// it.
fn health_to_float(entity: &mut Nbt, _: &Step<'_>) {
    let precise = entity.get("HealF").and_then(as_f32);
    if precise.is_some() {
        remove(entity, "HealF");
    }
    if let Some(health) = precise.or_else(|| entity.get("Health").and_then(as_f32)) {
        set(entity, "Health", Nbt::Float(health));
    }
}

/// 110: a saddled horse has a saddle. `Saddle` stays, as in the game.
fn saddle_flag_to_item(entity: &mut Nbt, _: &Step<'_>) {
    if has_id(entity, "EntityHorse") && entity.get("SaddleItem").is_none() && bool_or(entity, "Saddle", false) {
        let saddle = [("id", text("minecraft:saddle")), ("Count", Nbt::Byte(1)), ("Damage", Nbt::Short(0))];
        set(entity, "SaddleItem", compound(saddle));
    }
}

/// 111: paintings and item frames say which way they face, no longer which way their wall is, and
/// are on the block in front of it. The game stops on a direction below zero, except in `Dir`.
fn turn_hanging_entities(entity: &mut Nbt, _: &Step<'_>) -> Fixed {
    let is_frame = has_id(entity, "ItemFrame");
    if !(is_frame || has_id(entity, "Painting")) || entity.get("Facing").and_then(as_i32).is_some() {
        return Ok(());
    }
    let facing = if let Some(direction) = entity.get("Direction").and_then(as_i32) {
        let facing = direction as i8 % 4;
        let (x, z) = match facing {
            0 => (0, 1),
            1 => (-1, 0),
            2 => (0, -1),
            3 => (1, 0),
            _ => return Err("a painting or an item frame with a direction below zero"),
        };
        for (name, step) in [("TileX", x), ("TileY", 0), ("TileZ", z)] {
            let moved = int_or(entity, name, 0).wrapping_add(step);
            set(entity, name, Nbt::Int(moved));
        }
        remove(entity, "Direction");
        // Quarter turns become eighths.
        if is_frame && let Some(rotation) = entity.get("ItemRotation").and_then(as_i32) {
            set(entity, "ItemRotation", Nbt::Byte((rotation as i8).wrapping_mul(2)));
        }
        facing
    } else {
        let facing = int_or(entity, "Dir", 0) as i8 % 4;
        remove(entity, "Dir");
        facing
    };
    set(entity, "Facing", Nbt::Byte(facing));
    Ok(())
}

/// 113: chances to drop that are all zero, the default, go.
fn remove_zero_drop_chances(entity: &mut Nbt, _: &Step<'_>) {
    for (name, slots) in [("HandDropChances", 2), ("ArmorDropChances", 4)] {
        let chances = entity.get(name).and_then(elements).unwrap_or_default();
        if chances.len() == slots && chances.iter().all(|chance| as_f32(chance) == Some(0.0)) {
            remove(entity, name);
        }
    }
}

/// 143. The game renames it among entity names too, which nothing holds at this version.
fn tipped_arrows_are_arrows(entity: &mut Nbt, _: &Step<'_>) {
    if has_id(entity, "TippedArrow") {
        set(entity, "id", text("Arrow"));
    }
}

/// 147: only armor stands that are markers stay silent.
fn remove_silence_of_armor_stands(entity: &mut Nbt, _: &Step<'_>) {
    if has_id(entity, "ArmorStand") && bool_or(entity, "Silent", false) && !bool_or(entity, "Marker", false) {
        remove(entity, "Silent");
    }
}

/// 502: the profession of a zombie that was a villager is its type, at random when it has none.
/// Rule 702 takes 0 for a plain zombie: a farmer becomes one, like in the game.
fn number_zombie_villagers(entity: &mut Nbt, _: &Step<'_>) {
    if !has_id(entity, "Zombie") || !bool_or(entity, "IsVillager", false) {
        return;
    }
    if entity.get("ZombieType").is_none() {
        let profession = match int_or(entity, "VillagerProfession", -1) {
            known @ 0..6 => known,
            _ => drawn_profession(entity),
        };
        set(entity, "ZombieType", Nbt::Int(profession));
    }
    remove(entity, "IsVillager");
}

/// A number from 0 to 5 given by what is the entity's own, its identifier and its place, so that a
/// file converted twice gives the same villagers. The game draws one each time.
fn drawn_profession(entity: &Nbt) -> i32 {
    let place = entity.get("Pos").and_then(elements).unwrap_or_default();
    let own = std::iter::once(long_or(entity, "UUIDLeast", 0) as u64);
    let own = own.chain(place.iter().filter_map(as_f64).map(f64::to_bits));
    let mixed = own.fold(1_u64, |mixed, bits| (mixed ^ bits).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(32));
    (mixed % 6) as i32
}

/// 808.1.
fn shulkers_are_purple_by_default(entity: &mut Nbt, _: &Step<'_>) {
    if has_id(entity, "minecraft:shulker") && entity.get("Color").is_none() {
        set(entity, "Color", Nbt::Byte(10));
    }
}

// ---- Spawners ----

/// 106: the identifier of the entity a spawner makes next goes into its data, `SpawnData`, and so
/// does the one of each entity it may make, whose data become `Entity`.
fn spawned_ids_to_entities(spawner: &mut Nbt, _: &Step<'_>) {
    if let Some(id) = spawner.get("EntityId").and_then(Nbt::as_str) {
        let id = text(if id.is_empty() { "Pig" } else { id });
        if let Some(entity) = child_mut(spawner, "SpawnData") {
            set(entity, "id", id);
        }
        remove(spawner, "EntityId");
    }
    if let Some(potentials) = field_mut(spawner, "SpawnPotentials") {
        array_to_list(potentials);
    }
    for potential in list_mut(spawner, "SpawnPotentials").into_iter().flatten() {
        let Some(id) = potential.get("Type").and_then(Nbt::as_str).map(text) else { continue };
        remove(potential, "Type");
        let mut entity = remove(potential, "Properties").unwrap_or_else(|| compound([]));
        set(&mut entity, "id", id);
        set(potential, "Entity", entity);
    }
}

// ---- Items ----

/// 102: the number of an item becomes its name.
fn item_number_to_name(stack: &mut Nbt, _: &Step<'_>) -> Fixed {
    if let Some(number) = stack.get("id").and_then(as_i32) {
        let tables = tables().ok_or("no table of the item numbers")?;
        set(stack, "id", text(tables.item_of_number(number)));
    }
    Ok(())
}

/// The potion of each damage value, whose higher bits do not matter here: nothing (water) where
/// there is none.
#[rustfmt::skip]
const POTIONS: [&str; 128] = [
    "water", "regeneration", "swiftness", "fire_resistance", "poison", "healing", "night_vision", "",
    "weakness", "strength", "slowness", "leaping", "harming", "water_breathing", "invisibility", "",
    "awkward", "regeneration", "swiftness", "fire_resistance", "poison", "healing", "night_vision", "",
    "weakness", "strength", "slowness", "leaping", "harming", "water_breathing", "invisibility", "",
    "thick", "strong_regeneration", "strong_swiftness", "fire_resistance", "strong_poison", "strong_healing", "night_vision", "",
    "weakness", "strong_strength", "slowness", "strong_leaping", "strong_harming", "water_breathing", "invisibility", "",
    "", "strong_regeneration", "strong_swiftness", "fire_resistance", "strong_poison", "strong_healing", "night_vision", "",
    "weakness", "strong_strength", "slowness", "strong_leaping", "strong_harming", "water_breathing", "invisibility", "",
    "mundane", "long_regeneration", "long_swiftness", "long_fire_resistance", "long_poison", "healing", "long_night_vision", "",
    "long_weakness", "long_strength", "long_slowness", "long_leaping", "harming", "long_water_breathing", "long_invisibility", "",
    "awkward", "long_regeneration", "long_swiftness", "long_fire_resistance", "long_poison", "healing", "long_night_vision", "",
    "long_weakness", "long_strength", "long_slowness", "long_leaping", "harming", "long_water_breathing", "long_invisibility", "",
    "thick", "regeneration", "swiftness", "long_fire_resistance", "poison", "strong_healing", "long_night_vision", "",
    "long_weakness", "strength", "long_slowness", "leaping", "strong_harming", "long_water_breathing", "long_invisibility", "",
    "", "regeneration", "swiftness", "long_fire_resistance", "poison", "strong_healing", "long_night_vision", "",
    "long_weakness", "strength", "long_slowness", "leaping", "strong_harming", "long_water_breathing", "long_invisibility", "",
];

/// 102: the potion a stack holds is named in its `tag`, no longer given by its damage. One without
/// a `tag` waits for 806, which makes it water.
fn potion_damage_to_name(stack: &mut Nbt, _: &Step<'_>) {
    if !has_id(stack, "minecraft:potion") {
        return;
    }
    let damage = int_or(stack, "Damage", 0) as i16;
    let Some(tag) = field_mut(stack, "tag") else { return };
    if tag.get("Potion").and_then(Nbt::as_str).is_none() {
        let potion = match POTIONS[usize::from(damage as u16 & 127)] {
            "" => "water",
            potion => potion,
        };
        set(tag, "Potion", text(format!("minecraft:{potion}")));
        if damage & 16384 != 0 {
            set(stack, "id", text("minecraft:splash_potion"));
        }
    }
    if damage != 0 {
        set(stack, "Damage", Nbt::Short(0));
    }
}

/// The entity a spawn egg makes, by its damage.
#[rustfmt::skip]
const SPAWNED: &[(u8, &str)] = &[
    (1, "Item"), (2, "XPOrb"), (7, "ThrownEgg"), (8, "LeashKnot"), (9, "Painting"), (10, "Arrow"),
    (11, "Snowball"), (12, "Fireball"), (13, "SmallFireball"), (14, "ThrownEnderpearl"),
    (15, "EyeOfEnderSignal"), (16, "ThrownPotion"), (17, "ThrownExpBottle"), (18, "ItemFrame"),
    (19, "WitherSkull"), (20, "PrimedTnt"), (21, "FallingSand"), (22, "FireworksRocketEntity"),
    (23, "TippedArrow"), (24, "SpectralArrow"), (25, "ShulkerBullet"), (26, "DragonFireball"),
    (30, "ArmorStand"), (40, "MinecartCommandBlock"), (41, "Boat"), (42, "MinecartRideable"),
    (43, "MinecartChest"), (44, "MinecartFurnace"), (45, "MinecartTNT"), (46, "MinecartHopper"),
    (47, "MinecartSpawner"), (50, "Creeper"), (51, "Skeleton"), (52, "Spider"), (53, "Giant"),
    (54, "Zombie"), (55, "Slime"), (56, "Ghast"), (57, "PigZombie"), (58, "Enderman"),
    (59, "CaveSpider"), (60, "Silverfish"), (61, "Blaze"), (62, "LavaSlime"), (63, "EnderDragon"),
    (64, "WitherBoss"), (65, "Bat"), (66, "Witch"), (67, "Endermite"), (68, "Guardian"),
    (69, "Shulker"), (90, "Pig"), (91, "Sheep"), (92, "Cow"), (93, "Chicken"), (94, "Squid"),
    (95, "Wolf"), (96, "MushroomCow"), (97, "SnowMan"), (98, "Ozelot"), (99, "VillagerGolem"),
    (100, "EntityHorse"), (101, "Rabbit"), (120, "Villager"), (200, "EnderCrystal"),
];

/// 105: the entity in the `tag` of a spawn egg is the one its damage gives. One that is another
/// keeps its fields and is read again; one that did not read (without an identifier) is lost.
fn spawn_egg_damage_to_entity(stack: &mut Nbt, step: &Step<'_>) -> Fixed {
    const ENTITY: &[&str] = &["tag", "EntityTag"];
    if !has_id(stack, "minecraft:spawn_egg") {
        return Ok(());
    }
    let damage = int_or(stack, "Damage", 0) as i16;
    let spawned = SPAWNED.iter().find(|(number, _)| *number == damage as u8).map(|&(_, id)| id);
    let held = stack.get("tag").and_then(|tag| tag.get("EntityTag")?.get("id")?.as_str());
    if let Some(id) = spawned
        && held != spawned
    {
        let had_spawner = holds_spawner(stack);
        step.write_out(Kind::ItemStack, stack, ENTITY)?;
        if let Some(entity) = child_mut(stack, "tag").and_then(|tag| child_mut(tag, "EntityTag")) {
            set(entity, "id", text(id));
        }
        step.read_again(Kind::ItemStack, stack, ENTITY)?;
        if had_spawner || holds_spawner(stack) {
            // A mark for the next rule; at the end, the damage set below wins over it.
            set_aside(stack, "Damage");
        }
    }
    if damage != 0 {
        set(stack, "Damage", Nbt::Short(0));
    }
    Ok(())
}

/// There is a spawner among what reads in the `EntityTag` of `egg`, or an egg marked by 105.
fn holds_spawner(egg: &mut Nbt) -> bool {
    let entity = field_mut(egg, "tag").and_then(|tag| field_mut(tag, "EntityTag"));
    entity.is_some_and(|entity| {
        let layouts = Layouts::of(Schema::of_version(105));
        walk::visit(Kind::EntityTree, entity, layouts, &mut |kind, value| {
            let found = kind == Kind::UntaggedSpawner || unread(value, "Damage").is_some();
            if found { Err("a spawner") } else { Ok(()) }
        })
        .is_err()
    })
}

/// 106: the game runs 105 in the same pass. It can neither write out the entity of an egg once the
/// spawners in it have changed, nor go on with those 105 uncovers by reading it again.
fn refuse_spawners_of_rewritten_eggs(stack: &mut Nbt, _: &Step<'_>) -> Fixed {
    if unread(stack, "Damage").is_some() {
        Err("a spawn egg whose entity changes, with a spawner in it")
    } else {
        Ok(())
    }
}

/// 502.
const COOKED_FISH: Renames = &[("minecraft:cooked_fished", "minecraft:cooked_fish")];

/// 804: the damage of a banner is its base color. `Base` stays, as in the game.
fn banner_base_to_damage(stack: &mut Nbt, _: &Step<'_>) {
    if has_id(stack, "minecraft:banner")
        && let Some(base) = carried_block_entity(stack).and_then(|banner| banner.get("Base")).and_then(as_i32)
    {
        set(stack, "Damage", Nbt::Short((base & 15) as i16));
    }
}

/// 806.
fn potions_are_water_by_default(stack: &mut Nbt, _: &Step<'_>) {
    let holds_a_potion = matches!(
        text_or(stack, "id", ""),
        "minecraft:potion" | "minecraft:splash_potion" | "minecraft:lingering_potion" | "minecraft:tipped_arrow"
    );
    if holds_a_potion
        && let Some(tag) = child_mut(stack, "tag")
        && tag.get("Potion").and_then(Nbt::as_str).is_none()
    {
        set(tag, "Potion", text("minecraft:water"));
    }
}

/// 813: the color of a shulker box was to go into its name, but the game stops on every one whose
/// block entity reads, whatever its color.
fn refuse_filled_shulker_boxes(stack: &mut Nbt, _: &Step<'_>) -> Fixed {
    if has_id(stack, "minecraft:shulker_box") && carried_block_entity(stack).is_some() {
        return Err("a shulker box item with a block entity");
    }
    Ok(())
}

/// 820.
const TOTEM: Renames = &[("minecraft:totem", "minecraft:totem_of_undying")];

/// 1125: a bed without a color, or with the first one, is red.
fn bed_items_are_red(stack: &mut Nbt, _: &Step<'_>) {
    if has_id(stack, "minecraft:bed") && int_or(stack, "Damage", 0) == 0 {
        set(stack, "Damage", Nbt::Short(14));
    }
}

// ---- Texts ----

/// 165: the lines of a sign, but not the filtered ones.
fn sign_lines_to_strict_json(block_entity: &mut Nbt, _: &Step<'_>) {
    if has_id(block_entity, "Sign") {
        for name in ["Text1", "Text2", "Text3", "Text4"] {
            if let Some(line) = field_mut(block_entity, name) {
                to_strict_json(line);
            }
        }
    }
}

/// 165: the pages of a signed book.
fn book_pages_to_strict_json(stack: &mut Nbt, _: &Step<'_>) {
    if has_id(stack, "minecraft:written_book") {
        let pages = field_mut(stack, "tag").and_then(|tag| list_mut(tag, "pages"));
        pages.into_iter().flatten().for_each(to_strict_json);
    }
}

/// A line that looks like JSON, and that the game's tolerant reader can read, written the way the
/// game writes JSON; any other is the plain text of a component.
fn to_strict_json(value: &mut Nbt) {
    let Nbt::String(line) = value else { return };
    let ends = [('"', '"'), ('{', '}'), ('[', ']')];
    let enclosed = ends.into_iter().any(|(first, last)| line.starts_with(first) && line.ends_with(last));
    if *line == "null" {
        line.clear();
    } else if enclosed && let Some(json) = Json::parse(line) {
        if let Json::Text(plain) = json {
            *line = plain;
        } else {
            *line = json.write(true);
            return;
        }
    }
    plain_text_to_component(value);
}

// ---- Blocks ----

/// 813: the color of a shulker box is in the name of its block, or of its item.
fn remove_shulker_box_color(block_entity: &mut Nbt, _: &Step<'_>) {
    if has_id(block_entity, "minecraft:shulker_box") {
        remove(block_entity, "Color");
    }
}

/// Block number of a bed.
const BED: u8 = 26;

/// 1125: each half of a bed gets a block entity, which holds its color, red. The game does not look
/// at the extension of the block numbers, nor for a block entity already there.
fn give_beds_a_block_entity(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(level) = field_mut(chunk, "Level") else { return };
    let (chunk_x, chunk_z) = (int_or(level, "xPos", 0), int_or(level, "zPos", 0));
    let mut beds = Vec::new();
    for section in list_mut(level, "Sections").into_iter().flatten() {
        let section_y = int_or(section, "Y", 0);
        for (at, _) in low_block_numbers(section).iter().enumerate().filter(|(_, block)| **block == BED) {
            let place = |of: i32, shift: u32| Nbt::Int(of.wrapping_mul(16).wrapping_add((at >> shift & 15) as i32));
            beds.push(compound([
                ("id", text("minecraft:bed")),
                ("x", place(chunk_x, 0)),
                ("y", place(section_y, 8)),
                ("z", place(chunk_z, 4)),
                ("color", Nbt::Short(14)),
            ]));
        }
    }
    if beds.is_empty() {
        return;
    }
    match list_mut(level, "TileEntities") {
        Some(block_entities) => block_entities.append(&mut beds),
        None => set(level, "TileEntities", Nbt::List(beds)),
    }
}

/// The low byte of the number of each block of a section, none unless `Blocks` is all numbers.
fn low_block_numbers(section: &Nbt) -> Vec<u8> {
    match section.get("Blocks") {
        Some(Nbt::ByteArray(blocks)) => blocks.clone(),
        Some(blocks) => {
            let numbers = elements(blocks).unwrap_or_default();
            let low_bytes: Option<Vec<u8>> = numbers.iter().map(|number| Some(as_i32(number)? as u8)).collect();
            low_bytes.unwrap_or_default()
        }
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::apply_with;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, Failure};

    /// A player whose only item is `stack`, once these rules alone have run. Every expected result
    /// is the official converter's.
    fn item(stack: &str, from: i32, to: i32) -> Result<Nbt, Failure> {
        let mut root = nbt(&format!("{{Inventory: [{stack}]}}"));
        let done = apply_with(RULES, Kind::Player, &mut root, from, to, &Context::default(), true)?;
        assert!(done, "a file that does not read");
        Ok(sorted(&root))
    }

    fn player(stack: &str) -> Nbt {
        sorted(&nbt(&format!("{{Inventory: [{stack}]}}")))
    }

    /// The numbers of spawn eggs, in order, are those of entities known at that version.
    #[test]
    fn spawn_eggs_give_known_entities() {
        assert!(SPAWNED.is_sorted_by(|a, b| a.0 < b.0), "a number out of order or twice");
        let place = walk::Place::of(Kind::Entity, Layouts::of(Schema::of_version(105)));
        for (number, id) in SPAWNED {
            assert!(place.reads(&compound([("id", text(*id))])), "{number}: {id}");
        }
    }

    /// An egg of a spawner converts at 105, and stops a file that goes on to 106.
    #[test]
    fn a_rewritten_egg_with_a_spawner_fails() {
        let egg = |damage: i32, entity: &str| {
            format!(r#"{{id: "minecraft:spawn_egg", Damage: {damage}s, tag: {{EntityTag: {entity}}}}}"#)
        };
        let failed = |stack: &str| {
            let reason = "a spawn egg whose entity changes, with a spawner in it";
            assert_eq!(item(stack, 102, 106), Err(Failure { from: 102, version: 106, step: 0, reason }), "{stack}");
        };
        let bare = r#"{id: "minecraft:spawn_egg", Damage: 47s}"#;
        assert_eq!(item(bare, 102, 105), Ok(player(&egg(0, r#"{id: "MinecartSpawner"}"#))));
        failed(bare);

        let cart = r#"{id: "MinecartSpawner", EntityId: "Cow"}"#;
        assert_eq!(item(&egg(50, cart), 102, 105), Ok(player(&egg(0, r#"{id: "Creeper", EntityId: "Cow"}"#))));
        failed(&egg(50, cart));

        let chest = |spawner: &str| {
            let block = format!(r#"{{id: "minecraft:mob_spawner", tag: {{BlockEntityTag: {spawner}}}}}"#);
            format!(r#"{{id: "Zombie", HandItems: [{block}]}}"#)
        };
        let old = chest(r#"{id: "MobSpawner", EntityId: "Cow"}"#);
        let new = chest(r#"{id: "MobSpawner", SpawnData: {id: "Cow"}}"#);
        failed(&egg(50, &old));
        assert_eq!(item(&egg(54, &old), 102, 106), Ok(player(&egg(0, &new))), "the entity it already held");
    }

    /// A zombie villager without a profession gets the same one each time, and any of the six.
    #[test]
    fn drawn_professions() {
        let drawn = |own: i64| drawn_profession(&compound([("UUIDLeast", Nbt::Long(own))]));
        let mut seen = [false; 6];
        for own in 0..100 {
            assert_eq!(drawn(own), drawn(own));
            seen[drawn(own) as usize] = true;
        }
        assert_eq!(seen, [true; 6]);
    }
}
