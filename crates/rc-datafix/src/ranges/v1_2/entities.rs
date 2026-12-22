//! Rules on entities and their riders: 107, 135, 700 to 705.

use crate::map::{Layouts, Schema};
use crate::ranges::*;
use crate::walk;

pub(crate) const RULES: &[Rule] = &[
    fallible_rule(107, 0, Kind::Entity, split_minecart).layouts(&[Kind::Entity]),
    rule(135, 0, Kind::EntityTree, seat_on_vehicle).layouts(&[Kind::EntityTree]),
    fallible_rule(135, 0, Kind::Player, read_player_again).layouts(&[Kind::Player]),
    rule(700, 0, Kind::Entity, split_guardian).layouts(&[Kind::Entity]),
    rule(701, 0, Kind::Entity, split_skeleton).layouts(&[Kind::Entity]),
    fallible_rule(702, 0, Kind::Entity, split_zombie).layouts(&[Kind::Entity]),
    fallible_rule(703, 0, Kind::Entity, split_horse).layouts(&[Kind::Entity]),
    rule(704, 0, Kind::BlockEntity, |block_entity, _| rename_id_in(block_entity, "id", BLOCK_ENTITY_IDS))
        .layouts(&[Kind::BlockEntity]),
    // One rule of the game: what these two files keep of a thrown potion, then the rename.
    fallible_rule(705, 0, Kind::Structure, |file, _| let_go_of_potions(Kind::Structure, file)),
    fallible_rule(705, 0, Kind::EntityChunk, |file, _| let_go_of_potions(Kind::EntityChunk, file)),
    fallible_rule(705, 0, Kind::Entity, rename_entity).layouts(&[Kind::Entity]),
];

// ---- One identifier per sort of mob ----

/// What an entity wears and holds, in the maps of these rules.
const EQUIPMENT: [&str; 4] = ["ArmorItems", "HandItems", "body_armor_item", "saddle"];

/// Gives `entity` the identifier `id`, and has the fields it holds by its identifier read again.
/// Its equipment is not: what did not read there stays unread.
fn turn_into(entity: &mut Nbt, id: &str, step: &Step<'_>) -> Fixed {
    let equipment = EQUIPMENT.map(|name| (name, remove(entity, name), remove_unread(entity, name)));
    step.write_out(Kind::Entity, entity, &[])?;
    set(entity, "id", text(id));
    step.read_again(Kind::Entity, entity, &[])?;
    for (name, read, not_read) in equipment {
        if let Some(value) = not_read {
            set(entity, name, value);
            set_aside(entity, name);
        }
        if let Some(value) = read {
            set(entity, name, value);
        }
    }
    Ok(())
}

/// 107: the `Type` of a minecart becomes its identifier. The `Items` of one without a chest stay,
/// no longer visited.
fn split_minecart(entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if text_or(entity, "id", "") != "Minecart" {
        return Ok(());
    }
    let id = match int_or(entity, "Type", 0) {
        1 => "MinecartChest",
        2 => "MinecartFurnace",
        _ => "MinecartRideable",
    };
    remove(entity, "Type");
    turn_into(entity, id, step)
}

/// 700: an elder guardian has its own identifier. `Elder` stays.
fn split_guardian(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "Guardian" && bool_or(entity, "Elder", false) {
        set(entity, "id", text("ElderGuardian"));
    }
}

/// 701: the two other skeletons have their own identifiers. `SkeletonType` stays.
fn split_skeleton(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") != "Skeleton" {
        return;
    }
    match int_or(entity, "SkeletonType", 0) {
        1 => set(entity, "id", text("WitherSkeleton")),
        2 => set(entity, "id", text("Stray")),
        _ => {}
    }
}

/// 702: a zombie villager, whose trades are now visited, and a husk have their own identifiers.
fn split_zombie(entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if text_or(entity, "id", "") != "Zombie" {
        return Ok(());
    }
    let zombie_type = int_or(entity, "ZombieType", 0);
    remove(entity, "ZombieType");
    match zombie_type {
        1..=5 => {
            set(entity, "Profession", Nbt::Int(zombie_type - 1));
            turn_into(entity, "ZombieVillager", step)?;
        }
        6 => set(entity, "id", text("Husk")),
        _ => {}
    }
    Ok(())
}

/// 703: the `Type` of a horse becomes its identifier. The fields its new one does not have (the
/// `Items` of a plain horse) stay, no longer visited.
fn split_horse(entity: &mut Nbt, step: &Step<'_>) -> Fixed {
    if text_or(entity, "id", "") != "EntityHorse" {
        return Ok(());
    }
    let id = match int_or(entity, "Type", 0) {
        1 => "Donkey",
        2 => "Mule",
        3 => "ZombieHorse",
        4 => "SkeletonHorse",
        _ => "Horse",
    };
    remove(entity, "Type");
    turn_into(entity, id, step)
}

// ---- Riders ----

/// 135: a vehicle holds its riders in `Passengers`, where the rider held its vehicle in `Riding`.
/// The vehicle takes the place of the rider.
fn seat_on_vehicle(entity: &mut Nbt, _: &Step<'_>) {
    // The map lists this field from now on: what old data have there is not read.
    set_aside(entity, "Passengers");
    if let Some(vehicle) = remove(entity, "Riding") {
        let rider = std::mem::replace(entity, vehicle);
        seat_on_top(entity, rider);
    }
}

/// Seats `rider` on `vehicle`, or on the one at the top when something already rides it.
fn seat_on_top(vehicle: &mut Nbt, rider: Nbt) {
    match list_mut(vehicle, "Passengers").and_then(|passengers| passengers.first_mut()) {
        Some(passenger) => seat_on_top(passenger, rider),
        None => set(vehicle, "Passengers", Nbt::List(vec![rider])),
    }
}

/// 135: the player's vehicle and ender pearls are entities as well, the whole file is read again.
/// The game fails to write it when the rule has just seated an entity somewhere in its items.
fn read_player_again(player: &mut Nbt, step: &Step<'_>) -> Fixed {
    walk::visit(Kind::Player, player, Layouts::of(Schema::of_version(134)), &mut |kind, value| {
        let ridden = kind == Kind::EntityTree && value.get("Passengers").is_some();
        if ridden { Err("a player's item that holds an entity riding another") } else { Ok(()) }
    })?;
    step.write_out(Kind::Player, player, &[])?;
    step.read_again(Kind::Player, player, &[])
}

// ---- Identifiers with a namespace ----

/// 705, on a thrown potion: the game's two maps list its block and its item in opposite orders, and
/// it takes one for the other from there on.
///
/// - A block that reads always makes it fail, on the next item rule or when it writes the file.
/// - An item alone is only met when its holder is written out before 1451.3, which lets go of the
///   block it is taken for. The game does so with every chunk and every player, and fails; in
///   structures and entity chunks it goes on without the item, which stays as it was saved.
///
/// Stopping at a version before 1451, the game fails on those too: nothing converts up to there.
fn let_go_of_potions(file: Kind, root: &mut Nbt) -> Fixed {
    walk::visit(file, root, Layouts::of(Schema::of_version(704)), &mut |kind, entity| {
        if kind == Kind::Entity && text_or(entity, "id", "") == "ThrownPotion" && entity.get("inTile").is_none() {
            remove(entity, "Potion");
        }
        Ok(())
    })
}

/// 705: the identifiers of entities. The game fails on the thrown potions that still have a block
/// or an item here ([`let_go_of_potions`]).
fn rename_entity(entity: &mut Nbt, _: &Step<'_>) -> Fixed {
    let read = |name: &str| entity.get(name).is_some();
    if text_or(entity, "id", "") == "ThrownPotion" && (read("inTile") || read("Potion")) {
        return Err("a thrown potion whose block or item reads");
    }
    rename_id_in(entity, "id", ENTITY_IDS);
    Ok(())
}

/// 704.
const BLOCK_ENTITY_IDS: Renames = &[
    ("Airportal", "minecraft:end_portal"),
    ("Banner", "minecraft:banner"),
    ("Beacon", "minecraft:beacon"),
    ("Cauldron", "minecraft:brewing_stand"),
    ("Chest", "minecraft:chest"),
    ("Comparator", "minecraft:comparator"),
    ("Control", "minecraft:command_block"),
    ("DLDetector", "minecraft:daylight_detector"),
    ("Dropper", "minecraft:dropper"),
    ("EnchantTable", "minecraft:enchanting_table"),
    ("EndGateway", "minecraft:end_gateway"),
    ("EnderChest", "minecraft:ender_chest"),
    ("FlowerPot", "minecraft:flower_pot"),
    ("Furnace", "minecraft:furnace"),
    ("Hopper", "minecraft:hopper"),
    ("MobSpawner", "minecraft:mob_spawner"),
    ("Music", "minecraft:noteblock"),
    ("Piston", "minecraft:piston"),
    ("RecordPlayer", "minecraft:jukebox"),
    ("Sign", "minecraft:sign"),
    ("Skull", "minecraft:skull"),
    ("Structure", "minecraft:structure_block"),
    ("Trap", "minecraft:dispenser"),
];

/// 705.
const ENTITY_IDS: Renames = &[
    ("AreaEffectCloud", "minecraft:area_effect_cloud"),
    ("ArmorStand", "minecraft:armor_stand"),
    ("Arrow", "minecraft:arrow"),
    ("Bat", "minecraft:bat"),
    ("Blaze", "minecraft:blaze"),
    ("Boat", "minecraft:boat"),
    ("CaveSpider", "minecraft:cave_spider"),
    ("Chicken", "minecraft:chicken"),
    ("Cow", "minecraft:cow"),
    ("Creeper", "minecraft:creeper"),
    ("Donkey", "minecraft:donkey"),
    ("DragonFireball", "minecraft:dragon_fireball"),
    ("ElderGuardian", "minecraft:elder_guardian"),
    ("EnderCrystal", "minecraft:ender_crystal"),
    ("EnderDragon", "minecraft:ender_dragon"),
    ("Enderman", "minecraft:enderman"),
    ("Endermite", "minecraft:endermite"),
    ("EyeOfEnderSignal", "minecraft:eye_of_ender_signal"),
    ("FallingSand", "minecraft:falling_block"),
    ("Fireball", "minecraft:fireball"),
    ("FireworksRocketEntity", "minecraft:fireworks_rocket"),
    ("Ghast", "minecraft:ghast"),
    ("Giant", "minecraft:giant"),
    ("Guardian", "minecraft:guardian"),
    ("Horse", "minecraft:horse"),
    ("Husk", "minecraft:husk"),
    ("Item", "minecraft:item"),
    ("ItemFrame", "minecraft:item_frame"),
    ("LavaSlime", "minecraft:magma_cube"),
    ("LeashKnot", "minecraft:leash_knot"),
    ("MinecartChest", "minecraft:chest_minecart"),
    ("MinecartCommandBlock", "minecraft:commandblock_minecart"),
    ("MinecartFurnace", "minecraft:furnace_minecart"),
    ("MinecartHopper", "minecraft:hopper_minecart"),
    ("MinecartRideable", "minecraft:minecart"),
    ("MinecartSpawner", "minecraft:spawner_minecart"),
    ("MinecartTNT", "minecraft:tnt_minecart"),
    ("Mule", "minecraft:mule"),
    ("MushroomCow", "minecraft:mooshroom"),
    ("Ozelot", "minecraft:ocelot"),
    ("Painting", "minecraft:painting"),
    ("Pig", "minecraft:pig"),
    ("PigZombie", "minecraft:zombie_pigman"),
    ("PolarBear", "minecraft:polar_bear"),
    ("PrimedTnt", "minecraft:tnt"),
    ("Rabbit", "minecraft:rabbit"),
    ("Sheep", "minecraft:sheep"),
    ("Shulker", "minecraft:shulker"),
    ("ShulkerBullet", "minecraft:shulker_bullet"),
    ("Silverfish", "minecraft:silverfish"),
    ("Skeleton", "minecraft:skeleton"),
    ("SkeletonHorse", "minecraft:skeleton_horse"),
    ("Slime", "minecraft:slime"),
    ("SmallFireball", "minecraft:small_fireball"),
    ("SnowMan", "minecraft:snowman"),
    ("Snowball", "minecraft:snowball"),
    ("SpectralArrow", "minecraft:spectral_arrow"),
    ("Spider", "minecraft:spider"),
    ("Squid", "minecraft:squid"),
    ("Stray", "minecraft:stray"),
    ("ThrownEgg", "minecraft:egg"),
    ("ThrownEnderpearl", "minecraft:ender_pearl"),
    ("ThrownExpBottle", "minecraft:xp_bottle"),
    ("ThrownPotion", "minecraft:potion"),
    ("Villager", "minecraft:villager"),
    ("VillagerGolem", "minecraft:villager_golem"),
    ("Witch", "minecraft:witch"),
    ("WitherBoss", "minecraft:wither"),
    ("WitherSkeleton", "minecraft:wither_skeleton"),
    ("WitherSkull", "minecraft:wither_skull"),
    ("Wolf", "minecraft:wolf"),
    ("XPOrb", "minecraft:xp_orb"),
    ("Zombie", "minecraft:zombie"),
    ("ZombieHorse", "minecraft:zombie_horse"),
    ("ZombieVillager", "minecraft:zombie_villager"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::apply_with;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, Failure};

    /// `file` once these rules alone have run. Every expected result is the official converter's.
    fn converted(kind: Kind, file: &str, from: i32, to: i32) -> Result<Nbt, Failure> {
        let mut root = nbt(file);
        let done = apply_with(RULES, kind, &mut root, from, to, &Context::default(), true)?;
        assert!(done, "a file that does not read");
        Ok(sorted(&root))
    }

    /// Entities of a chunk.
    fn entities(entities: &str, from: i32, to: i32) -> Nbt {
        converted(Kind::Chunk, &format!("{{Level: {{Entities: [{entities}]}}}}"), from, to).expect("converted")
    }

    fn chunk(entities: &str) -> Nbt {
        sorted(&nbt(&format!("{{Level: {{Entities: [{entities}]}}}}")))
    }

    /// Every identifier known before a rename has a new one, known after it.
    #[test]
    fn every_identifier_is_renamed() {
        for (kind, version, table, count) in
            [(Kind::BlockEntity, 704, BLOCK_ENTITY_IDS, 23), (Kind::Entity, 705, ENTITY_IDS, 75)]
        {
            assert_eq!(table.len(), count);
            assert!(table.is_sorted_by(|a, b| a.0 < b.0), "an identifier out of order or twice");
            let known = |id: &str, version: i32| {
                walk::Place::of(kind, Layouts::of(Schema::of_version(version))).reads(&compound([("id", text(id))]))
            };
            for (old, new) in table {
                assert!(known(old, version - 1) && known(new, version), "{old} to {new}");
            }
        }
    }

    /// The vehicle comes outermost, each rider on the one below; the old `Riding` stays beside. What
    /// was under `Passengers` is only replaced, never read.
    #[test]
    fn riders_are_turned_around() {
        let chain = r#"{id: "Skeleton", Riding: {id: "Spider", Riding: {id: "Boat"}}}"#;
        let turned = r#"{id: "Boat", Passengers: [{id: "Spider", Riding: {id: "Boat"}, Passengers: [
            {id: "Skeleton", Riding: {id: "Spider", Riding: {id: "Boat"}}}]}]}"#;
        assert_eq!(entities(chain, 113, 135), chunk(turned));
        let old = r#"{id: "Zombie", Passengers: [{id: "Cow"}], Riding: {id: "Pig", Passengers: [{id: "Cow"}]}}"#;
        let kept = format!(r#"{{id: "minecraft:pig", Passengers: [{}]}}"#, old.replace("Zombie", "minecraft:zombie"));
        assert_eq!(entities(old, 113, 705), chunk(&kept));
        for alone in [r#"{id: "Zombie", Riding: 5}"#, r#"{id: "Zombie", Riding: {id: "NoSuchEntity"}}"#] {
            assert_eq!(entities(alone, 113, 135), chunk(alone));
        }
    }

    /// A player's items with a rider in them stop the conversion, wherever else one may be.
    #[test]
    fn a_player_with_a_rider_in_an_item_fails() {
        let player = |tag: &str| {
            let file = format!(
                r#"{{Inventory: [{{id: "spawn_egg", tag: {tag}}}],
                RootVehicle: {{Entity: {{id: "Pig", Riding: {{id: "Boat"}}, Passengers: [{{id: "Bat"}}]}}}}}}"#
            );
            converted(Kind::Player, &file, 113, 705)
        };
        let egg = r#"{EntityTag: {id: "Zombie", Riding: {id: "Chicken"}}}"#;
        assert_eq!(player(egg).map_err(|failure| failure.version), Err(135));
        let raw = r#"{EntityTag: {id: "Zombie", Passengers: [{id: "Bat"}]}, mine: {Passengers: []}}"#;
        let expected = r#"{Inventory: [{id: "minecraft:spawn_egg", tag: {
                EntityTag: {id: "minecraft:zombie", Passengers: [{id: "minecraft:bat"}]}, mine: {Passengers: []}}}],
            RootVehicle: {Entity: {id: "minecraft:pig", Riding: {id: "Boat"}, Passengers: [{id: "minecraft:bat"}]}}}"#;
        assert_eq!(player(raw), Ok(sorted(&nbt(expected))));
    }

    /// The fields of a horse and a zombie villager are read again, with the identifiers known by
    /// then; not what they hold in their hands, nor the fields of a husk.
    #[test]
    fn a_new_identifier_reads_its_fields_again() {
        let stack = |id: &str| format!(r#"{{id: "minecraft:spawn_egg", tag: {{EntityTag: {{id: "{id}"}}}}}}"#);
        let (old, new) = (stack("ElderGuardian"), stack("minecraft:elder_guardian"));
        let mobs = format!(
            r#"{{id: "EntityHorse", Type: 1, HandItems: [{old}], SaddleItem: {old}, ArmorItem: {old}}},
            {{id: "Zombie", ZombieType: 3, ArmorItems: [{old}], Offers: {{Recipes: [{{buy: {old}}}]}}}},
            {{id: "Zombie", ZombieType: 6, Offers: {{Recipes: [{{buy: {old}}}]}}}}"#
        );
        let split = format!(
            r#"{{id: "minecraft:donkey", HandItems: [{old}], SaddleItem: {new}, ArmorItem: {old}}},
            {{id: "minecraft:zombie_villager", Profession: 2, ArmorItems: [{old}], Offers: {{Recipes: [{{buy: {new}}}]}}}},
            {{id: "minecraft:husk", Offers: {{Recipes: [{{buy: {old}}}]}}}}"#
        );
        assert_eq!(entities(&mobs, 505, 705), chunk(&split));
    }

    /// A thrown potion whose block or item reads stops the conversion; one with neither does not.
    #[test]
    fn a_thrown_potion_fails() {
        let chunk_of = |potion: &str| format!("{{Level: {{Entities: [{potion}]}}}}");
        for field in ["inTile: 1b", "Potion: {}"] {
            let file = chunk_of(&format!(r#"{{id: "ThrownPotion", {field}}}"#));
            let done = converted(Kind::Chunk, &file, 704, 705);
            assert_eq!(done.map_err(|failure| failure.version), Err(705), "{field}");
        }
        let unread = entities(r#"{id: "ThrownPotion", inTile: {}, Potion: 5}"#, 704, 705);
        assert_eq!(unread, chunk(r#"{id: "minecraft:potion", inTile: {}, Potion: 5}"#));
    }

    /// In a structure and an entity chunk, a thrown potion fails for its block only; its item, and
    /// whatever that holds, stays as it was.
    #[test]
    fn a_thrown_potion_without_a_block_passes_outside_chunks() {
        let pig = |id: &str, pig: &str| {
            format!(
                r#"{{id: "{pig}", Passengers: [{{id: "{id}", Potion: {{id: "stone"}}}}, {{id: "{id}", inTile: {{}}, Potion: {{}}}}]}}"#
            )
        };
        let structure = |entity: &str| format!("{{entities: [{{nbt: {entity}}}]}}");
        let entity_chunk = |entity: &str| format!("{{Entities: [{entity}]}}");
        let files: [(Kind, &dyn Fn(&str) -> String); 2] =
            [(Kind::Structure, &structure), (Kind::EntityChunk, &entity_chunk)];
        for (kind, file) in files {
            let done = converted(kind, &file(&pig("ThrownPotion", "Pig")), 704, 1452);
            assert_eq!(done, Ok(sorted(&nbt(&file(&pig("minecraft:potion", "minecraft:pig"))))));
            let block = file(r#"{id: "ThrownPotion", inTile: 1b, Potion: {id: "stone"}}"#);
            let done = converted(kind, &block, 704, 1452);
            assert_eq!(done.map_err(|failure| failure.version), Err(705));
        }
    }
}
