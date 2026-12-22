//! Rules 3938 to 4071, for the worlds of 1.20.5 to 1.21.1.
//!
//! Not here: 3943, on the official client's options, which nothing imports; 4070 and 4071, which
//! only add identifiers to the map.

use crate::ranges::v1_21_2::json::Json;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    fallible_rule(3938, 0, Kind::Entity, read_arrow_weapon).layouts(&[Kind::Entity]),
    rule(3939, 0, Kind::LevelSummary, |level, _| remove_feature_flag(level, "minecraft:update_1_21")),
    rule(3945, 0, Kind::ItemStack, identify_item_modifiers),
    rule(3945, 0, Kind::Entity, identify_attribute_modifiers),
    rule(3945, 0, Kind::Player, identify_attribute_modifiers),
    rule(3945, 0, Kind::BlockEntity, jukebox_song_time).nth(1),
    rule(4054, 0, Kind::BlockEntity, |banner, _| ominous_banner_is_uncommon(banner, "minecraft:banner")),
    rule(4054, 0, Kind::ItemStack, |banner, _| ominous_banner_is_uncommon(banner, "minecraft:white_banner")),
    rule(4055, 0, Kind::DataComponents, shorten_item_attributes),
    rule(4055, 0, Kind::Entity, |entity, _| shorten_attributes(entity, "attributes", "id")),
    rule(4055, 0, Kind::Player, |player, _| shorten_attributes(player, "attributes", "id")),
    rule(4059, 0, Kind::DataComponents, split_food).layouts(&[Kind::DataComponents]).whole(),
    rule(4061, 0, Kind::BlockEntity, name_trial_spawner_configs),
    rule(4064, 0, Kind::DataComponents, fire_resistance_to_damage_type),
    rule(4067, 0, Kind::Entity, split_boats_by_wood).layouts(&[Kind::Entity]),
    rule(4067, 0, Kind::LevelSummary, |level, _| remove_feature_flag(level, "minecraft:bundle")).nth(1),
    rule(4068, 0, Kind::DataComponents, |components, _| {
        lock_to_predicate(components, "minecraft:lock", "minecraft:lock")
    }),
    rule(4068, 0, Kind::BlockEntity, |block_entity, _| lock_to_predicate(block_entity, "Lock", "lock")).nth(1),
];

fn id(value: &Nbt) -> Option<&str> {
    value.get("id").and_then(Nbt::as_str)
}

/// The elements of a list, or of a number array, which the game reads as one; none of anything else.
fn elements(list: Option<Nbt>) -> Vec<Nbt> {
    let Some(mut list) = list else { return Vec::new() };
    array_to_list(&mut list);
    if let Nbt::List(elements) = list { elements } else { Vec::new() }
}

// ---- Experimental flags ----

/// 3939 and 4067: a feature that is no longer experimental moves from the enabled flags to the
/// removed ones, once per time it was there.
fn remove_feature_flag(level: &mut Nbt, flag: &str) {
    let mut taken = 0;
    if let Some(enabled) = field_mut(level, "enabled_features") {
        array_to_list(enabled);
        if let Nbt::List(enabled) = enabled {
            let before = enabled.len();
            enabled.retain(|feature| feature.as_str() != Some(flag));
            taken = before - enabled.len();
        }
    }
    let mut removed = elements(level.get("removed_features").cloned());
    removed.extend((0..taken).map(|_| text(flag)));
    if !removed.is_empty() {
        set(level, "removed_features", Nbt::List(removed));
    }
}

// ---- Entities ----

/// The fields the map lists for every entity, whatever its identifier, until 4301.
const FIELDS_OF_ANY_ENTITY: [&str; 5] = ["ArmorItems", "HandItems", "body_armor_item", "saddle", "CustomName"];

/// 3938: arrows know the weapon that shot them. They are read again, for a weapon already there, but
/// only what is their own: equipment and name stay as they were read, or put aside.
fn read_arrow_weapon(entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if !matches!(id(entity), Some("minecraft:arrow" | "minecraft:spectral_arrow")) {
        return Ok(());
    }
    let others = FIELDS_OF_ANY_ENTITY.map(|name| (name, remove_unread(entity, name), remove(entity, name)));
    step.write_out(Kind::Entity, entity, &[])?;
    step.read_again(Kind::Entity, entity, &[])?;
    for (name, aside, read) in others {
        if let Some(aside) = aside {
            set(entity, name, aside);
            set_aside(entity, name);
        }
        if let Some(read) = read {
            set(entity, name, read);
        }
    }
    Ok(())
}

/// 4067: one boat, and one boat with a chest, per wood. Their `Type`, which says the wood, stays in
/// the game's output.
fn split_boats_by_wood(entity: &mut Nbt, _: &Step<'_>) {
    let (boat, raft) = match id(entity) {
        Some("minecraft:boat") => ("boat", "raft"),
        Some("minecraft:chest_boat") => ("chest_boat", "chest_raft"),
        _ => return,
    };
    let name = match text_or(entity, "Type", "") {
        "bamboo" => format!("minecraft:bamboo_{raft}"),
        wood @ ("spruce" | "birch" | "jungle" | "acacia" | "cherry" | "dark_oak" | "mangrove") => {
            format!("minecraft:{wood}_{boat}")
        }
        _ => format!("minecraft:oak_{boat}"),
    };
    set(entity, "id", text(name));
}

// ---- Attributes ----

/// The attribute modifiers the game knew by their UUID, and their new identifiers (without
/// `minecraft:`).
const MODIFIER_UUIDS: &[(u128, &str)] = &[
    (0x736565d2_e1a7_403d_a3f8_1aeb3e302542, "creative_mode_block_range"),
    (0x98491ef6_97b1_4584_ae82_71a8cc85cf73, "creative_mode_entity_range"),
    (0x91aeaa56_376b_4498_935b_2f7f68070635, "effect.speed"),
    (0x7107de5e_7ce8_4030_940e_514c1f160890, "effect.slowness"),
    (0xaf8b6e3f_3328_4c0a_aa36_5ba2bb9dbef3, "effect.haste"),
    (0x55fced67_e92a_486e_9800_b47f202c4386, "effect.mining_fatigue"),
    (0x648d7064_6a60_4f59_8abe_c2c23a6dd7a9, "effect.strength"),
    (0xc0105bf3_aef8_46b0_9ebc_92943757ccbe, "effect.jump_boost"),
    (0x22653b89_116e_49dc_9b6b_9971489b5be5, "effect.weakness"),
    (0x5d6f0ba2_1186_46ac_b896_c61c5cee99cc, "effect.health_boost"),
    (0xeae29cf0_701e_4ed6_883a_96f798f3dab5, "effect.absorption"),
    (0x03c3c89d_7037_4b42_869f_b146bcb64d2e, "effect.luck"),
    (0xcc5af142_2bd2_4215_b636_2605aed11727, "effect.unluck"),
    (0x6555be74_63b3_41f1_a245_77833b3c2562, "evil"),
    (0x1eaf83ff_7207_4596_b37a_d7a07b3ec4ce, "powder_snow"),
    (0x662a6b8d_da3e_4c1c_8813_96ea6097278d, "sprinting"),
    (0x020e0dfb_87ae_4653_9556_831010e291a0, "attacking"),
    (0x766bfa64_11f3_11ea_8d71_362b9e155667, "baby"),
    (0x7e0292f2_9434_48d5_a29f_9583af7df27f, "covered"),
    (0x9e362924_01de_4ddd_a2b2_d0f7a405a174, "suffocating"),
    (0x5cd17e52_a79a_43d3_a529_90fde04b181e, "drinking"),
    (0xb9766b59_9566_4402_bc1f_2ee2a276d836, "baby"),
    (0x49455a49_7ec5_45ba_b886_3b90b23a1718, "attacking"),
    (0x845db27c_c624_495f_8c9f_6020a9a58b6b, "armor.boots"),
    (0xd8499b04_0e66_4726_ab29_64469d734e0d, "armor.leggings"),
    (0x9f3d476d_c118_4544_8365_64846904b48e, "armor.chestplate"),
    (0x2ad3f246_fee1_4e67_b886_69fd380bb150, "armor.helmet"),
    (0xc1c72771_8b8e_ba4a_ace0_81a93c8928b2, "armor.body"),
    (0xb572ecd2_ac0c_4071_abde_9594af072a37, "enchantment.fire_protection"),
    (0x40a9968f_5c66_4e2f_b7f4_2ec2f4b3e450, "enchantment.blast_protection"),
    (0x07a65791_f64d_4e79_86c7_f83932f007ec, "enchantment.respiration"),
    (0x60b1b7db_fffd_4ad0_817c_d6c6a93d8a45, "enchantment.aqua_affinity"),
    (0x11dc269a_4476_46c0_aff3_9e17d7eb6801, "enchantment.depth_strider"),
    (0x87f46a96_686f_4796_b035_22e16ee9e038, "enchantment.soul_speed"),
    (0xb9716dbd_50df_4080_850e_70347d24e687, "enchantment.soul_speed"),
    (0x92437d00_c3a7_4f2e_8f6c_1f21585d5dd0, "enchantment.swift_sneak"),
    (0x5d3d087b_debe_4037_b53e_d84f3ff51f17, "enchantment.sweeping_edge"),
    (0x3ceb37c0_db62_46b5_bd02_785457b01d96, "enchantment.efficiency"),
    (0xcb3f55d3_645c_4f38_a497_9c13a33db5cf, "base_attack_damage"),
    (0xfa233e1c_4180_4865_b01b_bcce9785aca3, "base_attack_speed"),
];

/// The ones it knew by their name.
const MODIFIER_NAMES: &[(&str, &str)] = &[
    ("Random spawn bonus", "random_spawn_bonus"),
    ("Random zombie-spawn bonus", "zombie_random_spawn_bonus"),
    ("Leader zombie bonus", "leader_zombie_bonus"),
    ("Zombie reinforcement callee charge", "reinforcement_callee_charge"),
    ("Zombie reinforcement caller charge", "reinforcement_caller_charge"),
];

/// 3945: the modifiers of an item stack's own components (not a block entity's) get identifiers.
fn identify_item_modifiers(stack: &mut Nbt, _: &Step<'_>) {
    let modifiers = field_mut(stack, "components")
        .and_then(|components| field_mut(components, "minecraft:attribute_modifiers"))
        .and_then(|attributes| field_mut(attributes, "modifiers"));
    if let Some(modifiers) = modifiers {
        identify_modifiers(modifiers);
    }
}

/// 3945: the attributes of an entity or a player: field names in lower case, operations as texts,
/// identifiers for the modifiers.
fn identify_attribute_modifiers(holder: &mut Nbt, _: &Step<'_>) {
    let Some(mut attributes) = remove(holder, "Attributes") else { return };
    array_to_list(&mut attributes);
    if let Nbt::List(attributes) = &mut attributes {
        for attribute in attributes {
            rename(attribute, "Name", "id");
            rename(attribute, "Base", "base");
            let Some(mut modifiers) = remove(attribute, "Modifiers") else { continue };
            if let Nbt::List(modifiers) = &mut modifiers {
                modifiers.iter_mut().for_each(rename_modifier_fields);
            }
            identify_modifiers(&mut modifiers);
            set(attribute, "modifiers", modifiers);
        }
    }
    set(holder, "attributes", attributes);
}

fn rename_modifier_fields(modifier: &mut Nbt) {
    rename(modifier, "UUID", "uuid");
    rename(modifier, "Name", "name");
    rename(modifier, "Amount", "amount");
    if let Some(operation) = remove(modifier, "Operation") {
        let operation = match as_i32(&operation).unwrap_or(0) {
            0 => "add_value",
            1 => "add_multiplied_base",
            2 => "add_multiplied_total",
            _ => "invalid",
        };
        set(modifier, "operation", text(operation));
    }
}

/// Each modifier gets an identifier in place of its UUID and its name: the one of a known UUID, or
/// else of a known name, or else made from the UUID. Of several with the same one, the last stays,
/// at the place of the first; but those known by their name add up in the first.
fn identify_modifiers(modifiers: &mut Nbt) {
    array_to_list(modifiers);
    let Nbt::List(modifiers) = modifiers else { return };
    let mut identified: Vec<(String, Nbt)> = Vec::with_capacity(modifiers.len());
    for mut modifier in std::mem::take(modifiers) {
        let uuid = uuid(elements(remove(&mut modifier, "uuid")));
        let name = remove(&mut modifier, "name");
        let by_uuid = MODIFIER_UUIDS.iter().find(|(known, _)| Some(*known) == uuid).map(|&(_, id)| id);
        let name = name.as_ref().and_then(Nbt::as_str);
        let by_name = MODIFIER_NAMES.iter().find(|(known, _)| Some(*known) == name).map(|&(_, id)| id);
        let id = match (by_uuid.or(by_name), uuid) {
            (Some(id), _) => format!("minecraft:{id}"),
            (None, Some(uuid)) => format!("minecraft:{}", dashed(uuid)),
            (None, None) => "minecraft:unknown".to_owned(),
        };
        let earlier = identified.iter().position(|(earlier, _)| *earlier == id);
        if let Some(at) = earlier
            && by_uuid.is_none()
            && by_name.is_some()
        {
            let earlier = &mut identified[at].1;
            let amount = double_or(earlier, "amount", 0.0) + double_or(&modifier, "amount", 0.0);
            set(earlier, "amount", Nbt::Double(amount));
            continue;
        }
        set(&mut modifier, "id", text(id.as_str()));
        match earlier {
            Some(at) => identified[at].1 = modifier,
            None => identified.push((id, modifier)),
        }
    }
    *modifiers = identified.into_iter().map(|(_, modifier)| modifier).collect();
}

/// A UUID from its four words, highest first; `None` when they are not four numbers.
fn uuid(words: Vec<Nbt>) -> Option<u128> {
    let words: Vec<i32> = words.iter().map(as_i32).collect::<Option<_>>()?;
    let words: [i32; 4] = words.try_into().ok()?;
    Some(words.into_iter().fold(0u128, |uuid, word| (uuid << 32) | u128::from(word as u32)))
}

fn dashed(uuid: u128) -> String {
    let hex = format!("{uuid:032x}");
    [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-")
}

/// 4055: the attributes that components modify, see [`shorten_attributes`].
fn shorten_item_attributes(components: &mut Nbt, _: &Step<'_>) {
    if let Some(attributes) = field_mut(components, "minecraft:attribute_modifiers") {
        shorten_attributes(attributes, "modifiers", "type");
    }
}

/// 4055: the attributes named by the field `name` of each element of `list` lose the prefix that
/// said who has them (`minecraft:generic.armor` is `minecraft:armor`).
fn shorten_attributes(holder: &mut Nbt, list: &str, name: &str) {
    let Some(attributes) = field_mut(holder, list) else { return };
    array_to_list(attributes);
    let Nbt::List(attributes) = attributes else { return };
    for attribute in attributes {
        if let Some(Nbt::String(id)) = field_mut(attribute, name)
            && let Some(short) = without_owner(id)
        {
            *id = short;
        }
    }
}

fn without_owner(attribute: &str) -> Option<String> {
    let full = namespaced_id(attribute);
    let path = full.strip_prefix("minecraft:")?;
    let owners = ["generic.", "horse.", "player.", "zombie."];
    let short = owners.into_iter().find_map(|owner| path.strip_prefix(owner))?;
    Some(format!("minecraft:{short}"))
}

// ---- Block entities ----

/// 3945: a jukebox keeps for how long its song has played, no longer when it started.
fn jukebox_song_time(block_entity: &mut Nbt, _: &Step<'_>) {
    if id(block_entity) != Some("minecraft:jukebox") {
        return;
    }
    let played = long_or(block_entity, "TickCount", 0).wrapping_sub(long_or(block_entity, "RecordStartTick", 0));
    for name in ["IsPlaying", "TickCount", "RecordStartTick"] {
        remove(block_entity, name);
    }
    if played > 0 {
        set(block_entity, "ticks_since_song_started", Nbt::Long(played));
    }
}

/// 4054: a banner (`kind`, of a block entity or an item) named as the ominous one is uncommon, and
/// its name loses its style, which the rarity now gives.
fn ominous_banner_is_uncommon(banner: &mut Nbt, kind: &str) {
    if id(banner) != Some(kind) {
        return;
    }
    let Some(components) = field_mut(banner, "components") else { return };
    let name = components.get("minecraft:item_name").and_then(Nbt::as_str).and_then(Json::parse);
    let key = name.as_ref().and_then(|name| name.get("translate")).and_then(Json::as_text);
    if key == Some("block.minecraft.ominous_banner") {
        set(components, "minecraft:item_name", text(r#"{"translate":"block.minecraft.ominous_banner"}"#));
        set(components, "minecraft:rarity", text("uncommon"));
    }
}

/// What a built-in trial spawner has besides when it is ominous.
enum Ominous {
    /// Equipment, from this loot table.
    Equipped(&'static str),
    /// More mobs: so many at once, and in all.
    More(f32, f32),
}

/// A built-in trial spawner: its name, its mob, how many at once, how many more per player, the
/// ticks between two, and what changes when it is ominous.
type BuiltInSpawner = (&'static str, &'static str, f32, f32, i32, Ominous);

const BUILT_IN_SPAWNERS: &[BuiltInSpawner] = &[
    ("breeze", "breeze", 1.0, 0.5, 20, Ominous::More(2.0, 4.0)),
    ("melee/husk", "husk", 3.0, 0.5, 20, Ominous::Equipped("melee")),
    ("melee/spider", "spider", 3.0, 0.5, 20, Ominous::More(4.0, 12.0)),
    ("melee/zombie", "zombie", 3.0, 0.5, 20, Ominous::Equipped("melee")),
    ("ranged/poison_skeleton", "bogged", 3.0, 0.5, 20, Ominous::Equipped("ranged")),
    ("ranged/skeleton", "skeleton", 3.0, 0.5, 20, Ominous::Equipped("ranged")),
    ("ranged/stray", "stray", 3.0, 0.5, 20, Ominous::Equipped("ranged")),
    ("slow_ranged/poison_skeleton", "bogged", 4.0, 2.0, 160, Ominous::Equipped("ranged")),
    ("slow_ranged/skeleton", "skeleton", 4.0, 2.0, 160, Ominous::Equipped("ranged")),
    ("slow_ranged/stray", "stray", 4.0, 2.0, 160, Ominous::Equipped("ranged")),
    ("small_melee/baby_zombie", "zombie", 2.0, 0.5, 20, Ominous::Equipped("melee")),
    ("small_melee/cave_spider", "cave_spider", 3.0, 0.5, 20, Ominous::More(4.0, 12.0)),
    ("small_melee/silverfish", "silverfish", 3.0, 0.5, 20, Ominous::More(4.0, 12.0)),
    ("small_melee/slime", "slime", 3.0, 0.5, 20, Ominous::More(4.0, 12.0)),
];

/// 4061: a trial spawner whose two sets of settings are exactly those of a built-in one names them
/// instead.
fn name_trial_spawner_configs(block_entity: &mut Nbt, _: &Step<'_>) {
    if id(block_entity) != Some("minecraft:trial_spawner") {
        return;
    }
    let (Some(normal), Some(ominous)) = (block_entity.get("normal_config"), block_entity.get("ominous_config")) else {
        return;
    };
    let Some(spawner) = BUILT_IN_SPAWNERS.iter().find(|spawner| same(&normal_config(spawner), normal)) else { return };
    if ominous_configs(spawner).iter().any(|known| same(known, ominous)) {
        let name = spawner.0;
        set(block_entity, "normal_config", text(format!("minecraft:trial_chamber/{name}/normal")));
        set(block_entity, "ominous_config", text(format!("minecraft:trial_chamber/{name}/ominous")));
    }
}

/// The same tree, whatever the order of the fields.
fn same(known: &Nbt, other: &Nbt) -> bool {
    match (known, other) {
        (Nbt::Compound(fields), Nbt::Compound(others)) => {
            let held = |(name, value): &(String, Nbt)| other.get(name).is_some_and(|other| same(value, other));
            fields.len() == others.len() && fields.iter().all(held)
        }
        (Nbt::List(items), Nbt::List(others)) => {
            items.len() == others.len() && items.iter().zip(others).all(|(item, other)| same(item, other))
        }
        _ => known == other,
    }
}

fn normal_config(spawner: &BuiltInSpawner) -> Nbt {
    let &(name, _, at_once, per_player, ticks, _) = spawner;
    let mut config = compound([
        ("simultaneous_mobs", Nbt::Float(at_once)),
        ("simultaneous_mobs_added_per_player", Nbt::Float(per_player)),
        ("ticks_between_spawn", Nbt::Int(ticks)),
        ("spawn_potentials", spawn_potentials(spawner, None)),
    ]);
    if name == "breeze" {
        set(&mut config, "total_mobs", Nbt::Float(2.0));
        set(&mut config, "total_mobs_added_per_player", Nbt::Float(1.0));
    }
    config
}

/// The ominous settings of a built-in trial spawner in the three forms the game wrote them in: what
/// they add to the normal ones, both together, and both without the default values.
fn ominous_configs(spawner: &BuiltInSpawner) -> [Nbt; 3] {
    let loot = |table: &str, weight: i32| {
        let table = format!("minecraft:spawners/ominous/trial_chamber/{table}");
        compound([("data", text(table)), ("weight", Nbt::Int(weight))])
    };
    let loot = Nbt::List(vec![loot("key", 3), loot("consumables", 7)]);
    let mut added = vec![("loot_tables_to_eject", loot)];
    match spawner.5 {
        Ominous::Equipped(table) => added.push(("spawn_potentials", spawn_potentials(spawner, Some(table)))),
        Ominous::More(at_once, total) => {
            added.push(("simultaneous_mobs", Nbt::Float(at_once)));
            added.push(("total_mobs", Nbt::Float(total)));
        }
    }
    let mut together = normal_config(spawner);
    for (name, value) in &added {
        set(&mut together, name, value.clone());
    }
    let mut shortened = together.clone();
    // The only default value any of them holds.
    if float_or(&shortened, "simultaneous_mobs", 0.0) == 2.0 {
        remove(&mut shortened, "simultaneous_mobs");
    }
    [compound(added), together, shortened]
}

/// The mobs of a built-in trial spawner, with the equipment of a loot table.
fn spawn_potentials(spawner: &BuiltInSpawner, equipment: Option<&str>) -> Nbt {
    let &(name, mob, ..) = spawner;
    let spawn = |detail: Option<(&'static str, Nbt)>, weight: i32| {
        let mob = ("id", text(format!("minecraft:{mob}")));
        let mut data = compound([("entity", compound(detail.into_iter().chain([mob])))]);
        if let Some(table) = equipment {
            let table = text(format!("minecraft:equipment/trial_chamber_{table}"));
            set(&mut data, "equipment", compound([("loot_table", table), ("slot_drop_chances", Nbt::Float(0.0))]));
        }
        compound([("data", data), ("weight", Nbt::Int(weight))])
    };
    let size = |size: i32| Some(("Size", Nbt::Int(size)));
    Nbt::List(match name {
        "small_melee/slime" => vec![spawn(size(1), 3), spawn(size(2), 1)],
        "small_melee/baby_zombie" => vec![spawn(Some(("IsBaby", Nbt::Byte(1))), 1)],
        _ => vec![spawn(None, 1)],
    })
}

// ---- Components ----

/// 4059: a food's time to eat and effects become the `consumable` component, what it turns into the
/// `use_remainder` one.
fn split_food(components: &mut Nbt, _: &Step<'_>) {
    let Some(mut food) = remove(components, "minecraft:food") else { return };
    let seconds = float_or(&food, "eat_seconds", 1.6);
    remove(&mut food, "eat_seconds");
    let effect = |effect: &Nbt| {
        compound([
            ("type", text("minecraft:apply_effects")),
            ("effects", Nbt::List(effect.get("effect").cloned().into_iter().collect())),
            ("probability", Nbt::Float(float_or(effect, "probability", 1.0))),
        ])
    };
    let effects = elements(remove(&mut food, "effects")).iter().map(effect).collect();
    if let Some(remainder) = remove(&mut food, "using_converts_to") {
        set(components, "minecraft:use_remainder", remainder);
    }
    set(components, "minecraft:food", food);
    let consumable = compound([("consume_seconds", Nbt::Float(seconds)), ("on_consume_effects", Nbt::List(effects))]);
    set(components, "minecraft:consumable", consumable);
}

/// 4064: the `fire_resistant` component becomes a resistance to the damage of fire.
fn fire_resistance_to_damage_type(components: &mut Nbt, _: &Step<'_>) {
    if remove(components, "minecraft:fire_resistant").is_some() {
        set(components, "minecraft:damage_resistant", compound([("types", text("#minecraft:is_fire"))]));
    }
}

/// 4068: a lock, the name of the key, becomes the description of the item that opens it, under the
/// name `to`. An empty one, or one that is no text, goes.
fn lock_to_predicate(holder: &mut Nbt, from: &str, to: &str) {
    let Some(Nbt::String(key)) = remove(holder, from) else { return };
    if key.is_empty() {
        return;
    }
    // A text component, in JSON: the game leaves the control characters as they are.
    let name = format!("\"{}\"", key.replace('\\', r"\\").replace('"', r#"\""#));
    let named = compound([("minecraft:custom_name", text(name))]);
    set(holder, to, compound([("components", named)]));
}
