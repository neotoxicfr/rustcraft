//! Rules 2514 and 2516: unique identifiers as four ints, villagers' gossips.
//!
//! Until then an identifier is two longs (in fields `...Most` and `...Least`, or in a compound
//! `{M, L}`), or a text. One that is not valid stays as it was, under its old name.

use crate::SavedData;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(2514, 0, Kind::Entity, convert_entity),
    rule(2514, 0, Kind::BlockEntity, convert_block_entity).nth(1),
    rule(2514, 0, Kind::Player, convert_player).nth(2),
    rule(2514, 0, Kind::Level, convert_level).nth(3),
    rule(2514, 0, Kind::SavedData(SavedData::Raids), convert_raids).nth(4),
    rule(2514, 0, Kind::ItemStack, convert_item_stack).nth(5),
    // Two rules of the game, villagers then zombie villagers.
    rule(2516, 0, Kind::Entity, convert_gossips),
];

// ---- Forms of an identifier ----

fn four_ints(most: i64, least: i64) -> Nbt {
    Nbt::IntArray(vec![(most >> 32) as i32, most as i32, (least >> 32) as i32, least as i32])
}

/// The identifier in the longs `most` and `least` of `holder`. The game takes a 0 in either of
/// them for a missing identifier.
pub(super) fn from_longs(holder: &Nbt, most: &str, least: &str) -> Option<Nbt> {
    let (most, least) = (long_or(holder, most, 0), long_or(holder, least, 0));
    (most != 0 && least != 0).then(|| four_ints(most, least))
}

/// The two longs, most significant first, of an identifier written as a text. Read like Java does:
/// five groups of hexadecimal digits of any length, each cut to its low bits; `0-0-0-0-0` is valid.
pub(crate) fn parse_text(text: &str) -> Option<(i64, i64)> {
    if text.len() > 36 {
        return None;
    }
    let groups: Result<Vec<i64>, _> = text.split('-').map(|group| i64::from_str_radix(group, 16)).collect();
    let &[a, b, c, d, e] = groups.ok()?.as_slice() else { return None };
    let most = ((a & 0xffff_ffff) << 32) | ((b & 0xffff) << 16) | (c & 0xffff);
    let least = ((d & 0xffff) << 48) | (e & 0xffff_ffff_ffff);
    Some((most, least))
}

/// The longs `<from>Most` and `<from>Least` of `holder` become the field `to`.
fn convert_pair(holder: &mut Nbt, from: &str, to: &str) {
    let (most, least) = (format!("{from}Most"), format!("{from}Least"));
    if let Some(uuid) = from_longs(holder, &most, &least) {
        remove(holder, &most);
        remove(holder, &least);
        set(holder, to, uuid);
    }
}

/// The compound `{M, L}` in the field `from` of `holder` becomes the field `to`.
fn convert_compound(holder: &mut Nbt, from: &str, to: &str) {
    if let Some(uuid) = holder.get(from).and_then(|halves| from_longs(halves, "M", "L")) {
        remove(holder, from);
        set(holder, to, uuid);
    }
}

/// The text in the field `from` of `holder` becomes the field `to`.
fn convert_text(holder: &mut Nbt, from: &str, to: &str) {
    if let Some((most, least)) = holder.get(from).and_then(Nbt::as_str).and_then(parse_text) {
        remove(holder, from);
        set(holder, to, four_ints(most, least));
    }
}

/// `value` itself, a compound `{M, L}`, becomes the identifier.
fn convert_in_place(value: &mut Nbt) {
    if let Some(uuid) = from_longs(value, "M", "L") {
        *value = uuid;
    }
}

/// Applies `fix` to the elements of the list `name` of `holder`. Like the game, leaves an empty
/// list where there is something else than a list.
fn convert_list(holder: &mut Nbt, name: &str, fix: fn(&mut Nbt)) {
    let Some(list) = field_mut(holder, name) else { return };
    array_to_list(list);
    match list {
        Nbt::List(items) => items.iter_mut().for_each(fix),
        other => *other = Nbt::List(Vec::new()),
    }
}

// ---- 2514: entities ----

/// Animals that can have an owner: they have what [`ANIMALS`] have besides, which have what
/// [`MOBS`] have. No entity is in two of these lists.
#[rustfmt::skip]
const OWNED_ANIMALS: &[&str] = &[
    "donkey", "horse", "llama", "mule", "skeleton_horse", "trader_llama", "zombie_horse",
    "cat", "parrot", "wolf",
];

#[rustfmt::skip]
const ANIMALS: &[&str] = &[
    "bee", "chicken", "cow", "fox", "mooshroom", "ocelot", "panda", "pig", "polar_bear", "rabbit",
    "sheep", "turtle", "hoglin",
];

#[rustfmt::skip]
const MOBS: &[&str] = &[
    "bat", "blaze", "cave_spider", "cod", "creeper", "dolphin", "drowned", "elder_guardian",
    "ender_dragon", "enderman", "endermite", "evoker", "ghast", "giant", "guardian", "husk",
    "illusioner", "magma_cube", "pufferfish", "zombified_piglin", "salmon", "shulker",
    "silverfish", "skeleton", "slime", "snow_golem", "spider", "squid", "stray", "tropical_fish",
    "vex", "villager", "iron_golem", "vindicator", "pillager", "wandering_trader", "witch",
    "wither", "wither_skeleton", "zombie", "zombie_villager", "phantom", "ravager", "piglin",
];

/// Their owner has been four ints since 2511: it only changes name, whatever it holds.
#[rustfmt::skip]
const PROJECTILES: &[&str] = &[
    "arrow", "dragon_fireball", "firework_rocket", "fireball", "llama_spit", "small_fireball",
    "snowball", "spectral_arrow", "egg", "ender_pearl", "experience_bottle", "potion", "trident",
    "wither_skull",
];

/// 2514: an entity's own identifier, then the ones its kind gives it. Gossips wait for 2516.
fn convert_entity(entity: &mut Nbt, _: &Step<'_>) {
    convert_pair(entity, "UUID", "UUID");

    let id = text_or(entity, "id", "").to_owned();
    let id = id.strip_prefix("minecraft:").unwrap_or_default();
    let owned = OWNED_ANIMALS.contains(&id);
    let animal = owned || ANIMALS.contains(&id);
    let mob = animal || MOBS.contains(&id);
    if mob || id == "armor_stand" {
        convert_attributes(entity);
    }
    if mob && let Some(leash) = field_mut(entity, "Leash") {
        convert_pair(leash, "UUID", "UUID");
    }
    if animal {
        convert_pair(entity, "LoveCause", "LoveCause");
    }
    if owned {
        convert_text(entity, "OwnerUUID", "Owner");
    }
    if PROJECTILES.contains(&id) {
        rename(entity, "OwnerUUID", "Owner");
    }

    match id {
        "bee" | "zombified_piglin" => convert_text(entity, "HurtBy", "HurtBy"),
        "fox" => {
            convert_list(entity, "TrustedUUIDs", convert_in_place);
            rename(entity, "TrustedUUIDs", "Trusted");
        }
        "item" => {
            convert_compound(entity, "Owner", "Owner");
            convert_compound(entity, "Thrower", "Thrower");
        }
        "shulker_bullet" => {
            convert_compound(entity, "Owner", "Owner");
            convert_compound(entity, "Target", "Target");
        }
        "area_effect_cloud" | "evoker_fangs" => convert_pair(entity, "OwnerUUID", "Owner"),
        "zombie_villager" => convert_pair(entity, "ConversionPlayer", "ConversionPlayer"),
        "piglin" => {
            let memories = field_mut(entity, "Brain").and_then(|brain| field_mut(brain, "memories"));
            if let Some(angry_at) = memories.and_then(|memories| field_mut(memories, "minecraft:angry_at")) {
                convert_text(angry_at, "value", "value");
            }
        }
        _ => {}
    }
}

/// The modifiers of the attributes of an entity or a player.
fn convert_attributes(holder: &mut Nbt) {
    convert_list(holder, "Attributes", |attribute| {
        convert_list(attribute, "Modifiers", |modifier| convert_pair(modifier, "UUID", "UUID"));
    });
}

// ---- 2514: everything else ----

/// 2514: a conduit's target; a head's owner, which changes name whatever it holds.
fn convert_block_entity(block_entity: &mut Nbt, _: &Step<'_>) {
    match text_or(block_entity, "id", "") {
        "minecraft:conduit" => convert_compound(block_entity, "target_uuid", "Target"),
        "minecraft:skull" => {
            if let Some(owner) = field_mut(block_entity, "Owner") {
                convert_text(owner, "Id", "Id");
            }
            rename(block_entity, "Owner", "SkullOwner");
        }
        _ => {}
    }
}

/// 2514: the vehicle the player is attached to, its attributes, its own identifier.
fn convert_player(player: &mut Nbt, _: &Step<'_>) {
    if let Some(vehicle) = field_mut(player, "RootVehicle") {
        convert_pair(vehicle, "Attach", "Attach");
    }
    convert_attributes(player);
    convert_pair(player, "UUID", "UUID");
}

/// 2514: the dragon of each dimension's fight, the wandering trader, the players of the boss bars.
fn convert_level(level: &mut Nbt, _: &Step<'_>) {
    if let Some(Nbt::Compound(dimensions)) = field_mut(level, "DimensionData") {
        for (_, dimension) in dimensions {
            if let Some(fight) = field_mut(dimension, "DragonFight") {
                convert_pair(fight, "DragonUUID", "Dragon");
            }
        }
    }
    convert_text(level, "WanderingTraderId", "WanderingTraderId");
    if let Some(Nbt::Compound(boss_events)) = field_mut(level, "CustomBossEvents") {
        boss_events.iter_mut().for_each(|(_, event)| convert_list(event, "Players", convert_in_place));
    }
}

/// 2514: the heroes of the village of each raid.
fn convert_raids(file: &mut Nbt, _: &Step<'_>) {
    let Some(data) = field_mut(file, "data") else { return };
    convert_list(data, "Raids", |raid| {
        convert_list(raid, "HeroesOfTheVillage", |hero| {
            if let Some(uuid) = from_longs(hero, "UUIDMost", "UUIDLeast") {
                *hero = uuid;
            }
        });
    });
}

/// 2514: the attribute modifiers of an item, the owner of a player's head.
fn convert_item_stack(stack: &mut Nbt, _: &Step<'_>) {
    let head = text_or(stack, "id", "") == "minecraft:player_head";
    let Some(tag) = field_mut(stack, "tag") else { return };
    convert_list(tag, "AttributeModifiers", |modifier| convert_pair(modifier, "UUID", "UUID"));
    if head && let Some(owner) = field_mut(tag, "SkullOwner") {
        convert_text(owner, "Id", "Id");
    }
}

// ---- 2516 ----

/// 2516: whom a villager's gossips are about. Unlike the lists of 2514, `Gossips` stays as it is
/// when it is no list.
fn convert_gossips(entity: &mut Nbt, _: &Step<'_>) {
    if !matches!(text_or(entity, "id", ""), "minecraft:villager" | "minecraft:zombie_villager") {
        return;
    }
    if let Some(gossips) = field_mut(entity, "Gossips") {
        array_to_list(gossips);
    }
    for gossip in list_mut(entity, "Gossips").into_iter().flatten() {
        convert_pair(gossip, "Target", "Target");
    }
}
