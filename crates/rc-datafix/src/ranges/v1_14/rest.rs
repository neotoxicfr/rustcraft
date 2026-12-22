//! The other rules 1953 to 2535.
//!
//! Not here: 2556, on the official client's options, which nothing imports; 2502, 2519 and 2522,
//! which only add identifiers to the map.

use crate::ranges::v1_14::uuids::from_longs;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    // These three run in one pass with 1948, in `v1_13::rest`.
    rule(1953, 0, Kind::BlockEntity, rename_ominous_banner).same_pass(),
    rule(1955, 0, Kind::Entity, rebuild_villager_level).same_pass(),
    rule(1955, 0, Kind::Entity, give_zombie_villager_xp).nth(1).same_pass(),
    rule(1963, 0, Kind::Entity, forget_golem_gossips),
    rule(2100, 0, Kind::Recipe, |name, _| rename_id(name, SUGAR_RECIPE)).nth(2),
    fallible_rule(2100, 0, Kind::Advancements, |file, _| rename_advancements(file, SUGAR_ADVANCEMENT)).nth(3),
    rule(2209, 0, Kind::ItemName, |name, _| rename_id(name, BEEHIVE)),
    rule(2209, 0, Kind::PoiChunk, rename_beehive_points).nth(1),
    rule(2209, 0, Kind::BlockName, |name, _| rename_id(name, BEEHIVE)).nth(2),
    rule(2209, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", BEEHIVE)).nth(2),
    rule(2209, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, BEEHIVE)).nth(2),
    rule(2218, 0, Kind::PoiChunk, points_to_find_again),
    rule(2501, 0, Kind::BlockEntity, gather_used_recipes).layouts(&[Kind::BlockEntity]),
    rule(2505, 0, Kind::Entity, wrap_villager_memories).nth(1),
    rule(2508, 0, Kind::ItemName, |name, _| rename_id(name, FUNGI)),
    rule(2508, 0, Kind::BlockName, |name, _| rename_id(name, FUNGI)).nth(1),
    rule(2508, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", FUNGI)).nth(1),
    rule(2508, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, FUNGI)).nth(1),
    rule(2509, 0, Kind::Entity, |entity, _| rename_id_in(entity, "id", ZOMBIFIED_PIGLIN)).layouts(&[Kind::Entity]),
    rule(2509, 0, Kind::EntityName, |name, _| rename_id(name, ZOMBIFIED_PIGLIN)),
    rule(2509, 0, Kind::ItemName, |name, _| rename_id(name, ZOMBIFIED_PIGLIN_EGG)).nth(1),
    rule(2511, 0, Kind::Entity, gather_projectile_owner),
    rule(2511, 1, Kind::Entity, rename_potion_item).layouts(&[Kind::Entity]),
    rule(2523, 0, Kind::ItemStack, rename_modified_attributes),
    rule(2523, 0, Kind::Entity, |entity, _| rename_attributes(entity, "Attributes", "Name")),
    rule(2523, 0, Kind::Player, |player, _| rename_attributes(player, "Attributes", "Name")),
    rule(2528, 0, Kind::ItemName, |name, _| rename_id(name, SOUL_FIRE_ITEMS)),
    rule(2528, 0, Kind::BlockName, |name, _| rename_id(name, SOUL_FIRE_BLOCKS)).nth(1),
    rule(2528, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", SOUL_FIRE_BLOCKS)).nth(1),
    rule(2528, 0, Kind::FlatBlockState, |state, _| rename_flat_state(state, SOUL_FIRE_BLOCKS)).nth(1),
    rule(2529, 0, Kind::Entity, striders_fall),
    rule(2533, 0, Kind::Entity, widen_villager_follow_range),
    rule(2535, 0, Kind::Entity, turn_shulker),
];

fn is(entity: &Nbt, id: &str) -> bool {
    text_or(entity, "id", "") == id
}

/// The field `name` of `holder` as a list, for the rules that leave a list whatever they find: the
/// numbers of an array, nothing for what is no list. `None` when there is no such field.
fn made_a_list<'a>(holder: &'a mut Nbt, name: &str) -> Option<&'a mut Vec<Nbt>> {
    let field = field_mut(holder, name)?;
    array_to_list(field);
    if !matches!(field, Nbt::List(_)) {
        *field = Nbt::List(Vec::new());
    }
    list_mut(holder, name)
}

// ---- Names ----

const SUGAR_RECIPE: Renames = &[("minecraft:sugar", "minecraft:sugar_from_sugar_cane")];
const SUGAR_ADVANCEMENT: Renames = &[("minecraft:recipes/misc/sugar", "minecraft:recipes/misc/sugar_from_sugar_cane")];

/// The block, its item and its point of interest.
const BEEHIVE: Renames = &[("minecraft:bee_hive", "minecraft:beehive")];

/// The blocks and their items.
const FUNGI: Renames =
    &[("minecraft:warped_fungi", "minecraft:warped_fungus"), ("minecraft:crimson_fungi", "minecraft:crimson_fungus")];

const ZOMBIFIED_PIGLIN: Renames = &[("minecraft:zombie_pigman", "minecraft:zombified_piglin")];
const ZOMBIFIED_PIGLIN_EGG: Renames = &[("minecraft:zombie_pigman_spawn_egg", "minecraft:zombified_piglin_spawn_egg")];

const SOUL_FIRE_ITEMS: Renames =
    &[("minecraft:soul_fire_torch", "minecraft:soul_torch"), ("minecraft:soul_fire_lantern", "minecraft:soul_lantern")];
const SOUL_FIRE_BLOCKS: Renames = &[
    ("minecraft:soul_fire_torch", "minecraft:soul_torch"),
    ("minecraft:soul_fire_wall_torch", "minecraft:soul_wall_torch"),
    ("minecraft:soul_fire_lantern", "minecraft:soul_lantern"),
];

/// Renames a player's advancements, those written without their namespace too, which
/// [`rename_keys`] alone leaves. Fails when one is there under both names.
pub(crate) fn rename_advancements(file: &mut Nbt, table: Renames) -> Fixed {
    if let Nbt::Compound(entries) = file {
        for (name, _) in entries.iter_mut().filter(|(name, _)| renamed(name, table).is_some()) {
            *name = namespaced_id(name).into_owned();
        }
    }
    rename_keys(file, table)
}

/// 1953: the banner of the illagers, placed, has another name. Its item: 1948.
fn rename_ominous_banner(banner: &mut Nbt, _: &Step<'_>) {
    if is(banner, "minecraft:banner")
        && let Some(Nbt::String(name)) = field_mut(banner, "CustomName")
    {
        // In the JSON text, without reading it: one with a space after the colon stays.
        *name = name.replace(
            r#""translate":"block.minecraft.illager_banner""#,
            r#""translate":"block.minecraft.ominous_banner""#,
        );
    }
}

/// 2523: attributes by their old name, or by its English translation. Compared as they are written.
#[rustfmt::skip]
const ATTRIBUTES: Renames = &[
    ("generic.maxHealth", "minecraft:generic.max_health"),
    ("Max Health", "minecraft:generic.max_health"),
    ("zombie.spawnReinforcements", "minecraft:zombie.spawn_reinforcements"),
    ("Spawn Reinforcements Chance", "minecraft:zombie.spawn_reinforcements"),
    ("horse.jumpStrength", "minecraft:horse.jump_strength"),
    ("Jump Strength", "minecraft:horse.jump_strength"),
    ("generic.followRange", "minecraft:generic.follow_range"),
    ("Follow Range", "minecraft:generic.follow_range"),
    ("generic.knockbackResistance", "minecraft:generic.knockback_resistance"),
    ("Knockback Resistance", "minecraft:generic.knockback_resistance"),
    ("generic.movementSpeed", "minecraft:generic.movement_speed"),
    ("Movement Speed", "minecraft:generic.movement_speed"),
    ("generic.flyingSpeed", "minecraft:generic.flying_speed"),
    ("Flying Speed", "minecraft:generic.flying_speed"),
    ("generic.attackDamage", "minecraft:generic.attack_damage"),
    ("generic.attackKnockback", "minecraft:generic.attack_knockback"),
    ("generic.attackSpeed", "minecraft:generic.attack_speed"),
    ("generic.armorToughness", "minecraft:generic.armor_toughness"),
];

/// 2523: the attributes that an item stack modifies.
fn rename_modified_attributes(stack: &mut Nbt, _: &Step<'_>) {
    if let Some(tag) = field_mut(stack, "tag") {
        rename_attributes(tag, "AttributeModifiers", "AttributeName");
    }
}

/// Renames the attribute in the field `name` of each element of the list `list` of `holder`.
fn rename_attributes(holder: &mut Nbt, list: &str, name: &str) {
    if let Some(attributes) = field_mut(holder, list) {
        array_to_list(attributes);
    }
    for attribute in list_mut(holder, list).into_iter().flatten() {
        if let Some(Nbt::String(id)) = field_mut(attribute, name)
            && let Some(&(_, new)) = ATTRIBUTES.iter().find(|(old, _)| *old == *id)
        {
            *id = new.to_owned();
        }
    }
}

// ---- Points of interest ----

/// 2209: the beehives among the points of interest.
fn rename_beehive_points(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(Nbt::Compound(sections)) = field_mut(chunk, "Sections") else { return };
    for (_, section) in sections {
        if let Some(records) = field_mut(section, "Records") {
            array_to_list(records);
        }
        for record in list_mut(section, "Records").into_iter().flatten() {
            rename_id_in(record, "type", BEEHIVE);
        }
    }
}

/// 2218: no section is valid any more, so that its points are found again from its blocks.
fn points_to_find_again(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(Nbt::Compound(sections)) = field_mut(chunk, "Sections") else { return };
    for (_, section) in sections {
        remove(section, "Valid");
    }
}

// ---- Block entities ----

/// 2501: the recipes a furnace has used since it was last emptied are one compound, even when there
/// are none, instead of numbered fields. Of a recipe there twice, the last one counts.
fn gather_used_recipes(furnace: &mut Nbt, _: &Step<'_>) {
    if !matches!(text_or(furnace, "id", ""), "minecraft:furnace" | "minecraft:blast_furnace" | "minecraft:smoker") {
        return;
    }
    let size = remove(furnace, "RecipesUsedSize").as_ref().and_then(as_i32).unwrap_or(0);
    let Nbt::Compound(fields) = &*furnace else { return };
    // The fields there are, not `0..size`: a damaged file can announce any size.
    let number = |field: &str| {
        let digits = field.strip_prefix("RecipeLocation").or_else(|| field.strip_prefix("RecipeAmount"))?;
        let number: i32 = digits.parse().ok()?;
        ((0..size).contains(&number) && number.to_string() == digits).then_some(number)
    };
    let mut numbers: Vec<i32> = fields.iter().filter_map(|(field, _)| number(field)).collect();
    numbers.sort_unstable();
    numbers.dedup();

    let mut used = compound([]);
    for number in numbers {
        let recipe = remove(furnace, &format!("RecipeLocation{number}"));
        let amount = remove(furnace, &format!("RecipeAmount{number}")).as_ref().and_then(as_i32).unwrap_or(0);
        if amount > 0
            && let Some(recipe) = recipe.as_ref().and_then(Nbt::as_str)
        {
            set(&mut used, &namespaced_id(recipe), Nbt::Int(amount));
        }
    }
    set(furnace, "RecipesUsed", used);
}

// ---- Villagers ----

/// 1955: a villager of the first level, or of none, gets the one its number of trades is worth;
/// then every villager gets some experience. A villager without data gets no level.
fn rebuild_villager_level(villager: &mut Nbt, _: &Step<'_>) {
    if !is(villager, "minecraft:villager") {
        return;
    }
    let mut level = villager.get("VillagerData").map_or(0, |data| int_or(data, "level", 0));
    if matches!(level, 0 | 1) {
        let trades = match villager.get("Offers").and_then(|offers| offers.get("Recipes")) {
            Some(Nbt::List(trades)) => trades.len(),
            _ => 0,
        };
        level = (trades / 2).clamp(1, 5) as i32;
        // The level found stays as it is, even 0, when it is worth the first one.
        if level > 1
            && let Some(data) = field_mut(villager, "VillagerData")
        {
            set(data, "level", Nbt::Int(level));
        }
    }
    give_xp(villager, level);
}

/// 1955: a zombie villager gets the experience of its level, which is not computed again.
fn give_zombie_villager_xp(zombie: &mut Nbt, _: &Step<'_>) {
    if is(zombie, "minecraft:zombie_villager") {
        let level = zombie.get("VillagerData").map_or(1, |data| int_or(data, "level", 1));
        give_xp(zombie, level);
    }
}

/// Gives a villager without experience the least that `level` asks for.
fn give_xp(villager: &mut Nbt, level: i32) {
    if villager.get("Xp").and_then(as_f64).is_none() {
        // The subtraction of the game wraps around.
        let rank = level.wrapping_sub(1).clamp(0, 4) as usize;
        set(villager, "Xp", Nbt::Int([0, 10, 50, 100, 150][rank]));
    }
}

/// 1963: villagers no longer gossip about golems.
fn forget_golem_gossips(villager: &mut Nbt, _: &Step<'_>) {
    if is(villager, "minecraft:villager")
        && let Some(gossips) = made_a_list(villager, "Gossips")
    {
        gossips.retain(|gossip| text_or(gossip, "Type", "") != "golem");
    }
}

/// 2505: what a villager remembers is held in a compound, beside which a time to forget it can be.
fn wrap_villager_memories(villager: &mut Nbt, _: &Step<'_>) {
    if !is(villager, "minecraft:villager") {
        return;
    }
    let memories = field_mut(villager, "Brain").and_then(|brain| field_mut(brain, "memories"));
    if let Some(Nbt::Compound(memories)) = memories {
        for (_, memory) in memories {
            *memory = compound([("value", std::mem::replace(memory, Nbt::Byte(0)))]);
        }
    }
}

/// 2533: villagers see as far as 48 blocks. The game looks for the attribute without the namespace
/// that 2523 has given it: nothing changes in the worlds of its releases.
fn widen_villager_follow_range(villager: &mut Nbt, _: &Step<'_>) {
    if !is(villager, "minecraft:villager") {
        return;
    }
    for attribute in made_a_list(villager, "Attributes").into_iter().flatten() {
        if text_or(attribute, "Name", "") == "generic.follow_range" && double_or(attribute, "Base", 0.0) == 16.0 {
            set(attribute, "Base", Nbt::Double(48.0));
        }
    }
}

// ---- Other entities ----

/// 2511: the owner of a projectile is one field, the same for all. An identifier with a 0 in one of
/// its halves is lost.
fn gather_projectile_owner(projectile: &mut Nbt, _: &Step<'_>) {
    let (most, least) = ("OwnerUUIDMost", "OwnerUUIDLeast");
    let owner = match text_or(projectile, "id", "") {
        "minecraft:egg"
        | "minecraft:ender_pearl"
        | "minecraft:experience_bottle"
        | "minecraft:snowball"
        | "minecraft:potion" => remove(projectile, "owner").and_then(|owner| from_longs(&owner, "M", "L")),
        "minecraft:llama_spit" => remove(projectile, "Owner").and_then(|owner| from_longs(&owner, most, least)),
        "minecraft:arrow" | "minecraft:spectral_arrow" | "minecraft:trident" => {
            let owner = from_longs(projectile, most, least);
            remove(projectile, most);
            remove(projectile, least);
            owner
        }
        _ => None,
    };
    if let Some(owner) = owner {
        set(projectile, "OwnerUUID", owner);
    }
}

/// 2511.1: the item of a thrown potion is in the same field as the one of any other thing thrown.
fn rename_potion_item(potion: &mut Nbt, _: &Step<'_>) {
    if !is(potion, "minecraft:potion") {
        return;
    }
    if potion.get("Potion").is_none() {
        // The map lists the new name from now on, but this one was never read.
        set_aside(potion, "Item");
    }
    rename(potion, "Potion", "Item");
}

/// 2529: a strider that floated above lava without gravity falls again.
fn striders_fall(strider: &mut Nbt, _: &Step<'_>) {
    if is(strider, "minecraft:strider") && bool_or(strider, "NoGravity", false) {
        set(strider, "NoGravity", Nbt::Byte(0));
    }
}

/// 2535: shulkers are turned the other way round, and their two angles become doubles.
fn turn_shulker(shulker: &mut Nbt, _: &Step<'_>) {
    if !is(shulker, "minecraft:shulker") {
        return;
    }
    let Some(mut rotation) = shulker.get("Rotation").cloned() else { return };
    array_to_list(&mut rotation);
    let Nbt::List(angles) = rotation else { return };
    let mut angles: Vec<f64> = angles.iter().map(|angle| as_f64(angle).unwrap_or(180.0)).collect();
    if let Some(first) = angles.first_mut() {
        *first -= 180.0;
        set(shulker, "Rotation", Nbt::List(angles.into_iter().map(Nbt::Double).collect()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, FileKind, Outcome, convert};

    /// Values the reference cases leave out: the version of the chunk and the one to stop at, its
    /// only entity or block entity, and what the official converter makes of it.
    #[test]
    fn odd_values_convert_like_the_games() {
        let cases = [
            (
                (1952, 1955),
                r#"{id: "minecraft:zombie_villager", VillagerData: {level: -2147483648}}"#,
                r#"{id: "minecraft:zombie_villager", VillagerData: {level: -2147483648}, Xp: 150}"#,
            ),
            (
                (1952, 1955),
                r#"{id: "minecraft:villager", VillagerData: {level: 1}, Offers: {Recipes: [I; 1, 2, 3, 4]}}"#,
                r#"{id: "minecraft:villager", VillagerData: {level: 1}, Offers: {Recipes: [I; 1, 2, 3, 4]}, Xp: 0}"#,
            ),
            (
                (1952, 1955),
                r#"{id: "minecraft:villager", VillagerData: [{level: 4}], Offers: {Recipes: [{}, {}, {}, {}]}}"#,
                r#"{id: "minecraft:villager", VillagerData: [{level: 4}], Offers: {Recipes: [{}, {}, {}, {}]}, Xp: 10}"#,
            ),
            (
                (1960, 1963),
                r#"{id: "minecraft:villager", Gossips: [I; 1, 2]}"#,
                r#"{id: "minecraft:villager", Gossips: [1, 2]}"#,
            ),
            (
                (1960, 1963),
                r#"{id: "minecraft:villager", Gossips: "golem"}"#,
                r#"{id: "minecraft:villager", Gossips: []}"#,
            ),
            (
                (2500, 2501),
                r#"{id: "minecraft:furnace", RecipesUsedSize: 200000, RecipeLocation150000: "minecraft:b",
                    RecipeAmount150000: 2, RecipeLocation01: "minecraft:zero_one", "RecipeLocation+1": "minecraft:plus",
                    RecipeLocation: "minecraft:nothing", RecipeLocation2: "minecraft:a", RecipeAmount2: 7}"#,
                r#"{id: "minecraft:furnace", RecipeLocation01: "minecraft:zero_one", "RecipeLocation+1": "minecraft:plus",
                    RecipeLocation: "minecraft:nothing", RecipesUsed: {"minecraft:a": 7, "minecraft:b": 2}}"#,
            ),
            (
                (2500, 2501),
                r#"{id: "minecraft:furnace", RecipesUsedSize: 3, RecipeLocation0: "x", RecipeAmount0: 3,
                    RecipeLocation1: "UPPER", RecipeAmount1: 1, RecipeLocation2: "minecraft:x", RecipeAmount2: 1}"#,
                r#"{id: "minecraft:furnace", RecipesUsed: {"minecraft:x": 1, UPPER: 1}}"#,
            ),
            (
                (2510, 2512),
                r#"{id: "minecraft:egg", owner: {M: 1.9d, L: 4294967298L}}"#,
                r#"{id: "minecraft:egg", OwnerUUID: [I; 0, 1, 1, 2]}"#,
            ),
            (
                (2510, 2512),
                r#"{id: "minecraft:arrow", OwnerUUIDMost: -1L, OwnerUUIDLeast: 1L, OwnerUUID: "replaced"}"#,
                r#"{id: "minecraft:arrow", OwnerUUID: [I; -1, -1, 0, 1]}"#,
            ),
            ((2510, 2512), r#"{id: "minecraft:potion", Item: 5}"#, r#"{id: "minecraft:potion", Item: 5}"#),
            (
                (2522, 2523),
                r#"{id: "minecraft:pig", Attributes: [{Name: "minecraft:generic.maxHealth"}, {Name: "max health"},
                    {Name: "generic.attackKnockback"}, 5]}"#,
                r#"{id: "minecraft:pig", Attributes: [{Name: "minecraft:generic.maxHealth"}, {Name: "max health"},
                    {Name: "minecraft:generic.attack_knockback"}, 5]}"#,
            ),
            (
                (2528, 2535),
                r#"{id: "minecraft:strider", NoGravity: 0.5d}"#,
                r#"{id: "minecraft:strider", NoGravity: 0b}"#,
            ),
            (
                (2528, 2535),
                r#"{id: "minecraft:shulker", Rotation: [L; 200L, 9007199254740993L, 3L]}"#,
                r#"{id: "minecraft:shulker", Rotation: [20.0d, 9007199254740992.0d, 3.0d]}"#,
            ),
            (
                (2528, 2535),
                r#"{id: "minecraft:shulker", Rotation: [B;]}"#,
                r#"{id: "minecraft:shulker", Rotation: [B;]}"#,
            ),
        ];
        for ((from, to), old, new) in cases {
            let list = if old.contains("furnace") { "TileEntities" } else { "Entities" };
            let chunk = |value: &str| nbt(&format!("{{Level: {{{list}: [{value}]}}}}"));
            let (mut ours, game) = (chunk(old), chunk(new));
            assert_eq!(convert(FileKind::Chunk, &mut ours, from, to, &Context::default()), Outcome::Upgraded(from));
            assert_eq!(ours.get("Level").map(sorted), game.get("Level").map(sorted), "{old}");
        }
    }
}
