//! Commands on items and attributes: slots of every entity, attributes a mob does not simulate or
//! another player's, modifiers of the equipment, the effects and the mode taken away, enchanting
//! another player's hand, the loot of a killed entity; and next to them the rest of a partial add to
//! the inventory, the recipes credited at the furnace, the stonecutter and the smithing table, and
//! the components read from the stack rather than from its item. Every test here fails on the
//! code before it. Fresh flat world: the 26.3 data cache and the client jar are required (absent:
//! FAILURE).

use rc_client::Event;
use rc_proto::nbt::Nbt;

use rc_proto_v777::entity::Meta;

use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::menus::mode;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::new_world;
use crate::player::Stack;

/// The command run by an operator: success, result, and what it sent to the host.
fn operator(p: &mut Probe, text: &str) -> (bool, i32, String) {
    let _ = p.take_events();
    let mut src = p.s.player_source();
    src.level = 4;
    let (ok, n) = p.s.perform(src, text);
    let sent: Vec<String> = p.take_events().iter().map(|e| format!("{e:?}")).collect();
    (ok, n, sent.join("\n"))
}

/// Result of a command that must succeed.
#[track_caller]
fn result(p: &mut Probe, text: &str) -> i32 {
    let (ok, n, sent) = operator(p, text);
    assert!(ok, "{text}: {sent}");
    n
}

/// A command that must fail with message `key`.
#[track_caller]
fn refused(p: &mut Probe, text: &str, key: &str) {
    let (ok, _, sent) = operator(p, text);
    assert!(!ok && sent.contains(key), "{text}: {ok} {sent}");
}

fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: format!("minecraft:{id}"), count, components: None }
}

fn compound(fields: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

fn with(s: Stack, component: &str, value: Nbt) -> Stack {
    Stack { components: Some(compound(&[(&format!("minecraft:{component}"), value)])), ..s }
}

/// One mob of `kind`, without a mind, at (`x`, `z`) on the ground.
fn put(p: &mut Probe, kind: Kind, x: f64, z: f64) -> i32 {
    let name = kind.info().name;
    result(p, &format!("summon {name} {x} -60 {z} {{NoAI:1b,PersistenceRequired:1b}}"));
    p.s.mobs.list.iter().filter(|m| m.kind == kind).map(|m| m.id).max().expect("summoned mob")
}

fn click(p: &mut Probe, slot: i16, mode: i32) {
    let window = p.s.current_window();
    let state = p.s.life.menu.as_ref().map_or(0, |m| m.state);
    p.s.on_click(window, state, slot, 0, mode, Vec::new(), None);
}

/// Data pack `x` of these files, loaded.
fn load_pack(p: &mut Probe, world: &std::path::Path, files: &[(&str, &str)]) {
    let root = world.join("datapacks").join("x");
    let meta = ("pack.mcmeta", r#"{"pack":{"description":"x","min_format":121,"max_format":121}}"#);
    for (path, text) in files.iter().chain([&meta]) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("pack folder");
        std::fs::write(file, text).expect("pack file");
    }
    let src = p.s.server_source();
    assert!(p.s.perform(src, "reload").0, "reload refused");
}

fn advancement_done(p: &Probe, id: &str) -> bool {
    let i = *p.s.prog.tree.index.get(id).unwrap_or_else(|| panic!("advancement {id} missing"));
    p.s.prog.done(i)
}

// ---- rest of a partial add ------------------------------------------------------------------

/// An inventory full of stone but for a slot of 60 dirt.
fn nearly_full(p: &mut Probe) {
    for i in 9..45 {
        p.s.slots[i] = Some(stack("stone", 64));
    }
    p.s.slots[20] = Some(stack("dirt", 60));
}

/// The rest of a stack stored only in part goes back to the caller, which throws it. Before: it
/// was lost, a partial store passing for a whole one.
#[test]
fn a_partial_add_gives_the_rest_back() {
    let (mut p, dir) = new_world("m20-partial-add");
    nearly_full(&mut p);
    let mut add = |s: Stack| crate::menus::inventory_add(&mut p.s.slots, &p.s.life.items, 0, s, false);
    assert_eq!(add(stack("dirt", 10)), Some(stack("dirt", 6)));
    assert_eq!(add(stack("dirt", 10)), Some(stack("dirt", 10)), "nothing fits");
    assert_eq!(p.s.slots[20], Some(stack("dirt", 64)));
    nearly_full(&mut p);
    let rest = crate::menus::inventory_add(&mut p.s.slots, &p.s.life.items, 0, stack("dirt", 10), true);
    assert_eq!(rest, None, "creative: the rest is destroyed");

    // The reward of an advancement falls at the player's feet for what does not fit.
    let table = r#"{"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:dirt",
        "modifier":[{"type":"minecraft:set_count","count":10}]}]}]}"#;
    let reward = r#"{"criteria":{"c":{"trigger":"minecraft:impossible"}},"rewards":{"loot":["x:dirt"]}}"#;
    load_pack(&mut p, &dir, &[("data/x/loot_table/dirt.json", table), ("data/x/advancement/reward.json", reward)]);
    nearly_full(&mut p);
    p.s.life.drops.clear();
    let _ = result(&mut p, "advancement grant @s only x:reward");
    assert_eq!(p.s.slots[20], Some(stack("dirt", 64)));
    let fallen: Vec<Stack> = p.s.life.drops.iter().map(|d| d.stack.clone()).collect();
    assert_eq!(fallen, [stack("dirt", 6)], "the rest of the reward");

    // `/loot give` counts whole stacks only, and really loses the rest, like the game.
    nearly_full(&mut p);
    p.s.life.drops.clear();
    assert_eq!(result(&mut p, "loot give @s loot x:dirt"), 0, "a stack stored in part is not counted");
    assert!(p.s.life.drops.is_empty());
}

// ---- slots of the entities --------------------------------------------------------------------

/// Slots beyond the equipment: bags of the villager and of the pillager, chest of a donkey, sealed
/// chest minecart, item display, cursor and crafting grid of the player.
#[test]
fn entity_slots_like_the_game() {
    let (mut p, _dir) = new_world("m20-slots");
    let villager = "@e[type=minecraft:villager,limit=1]";
    put(&mut p, Kind::Villager, 4.5, 4.5);
    result(&mut p, &format!("item replace entity {villager} mob.inventory.3 with minecraft:bread 4"));
    assert_eq!(result(&mut p, &format!("execute if items entity {villager} mob.inventory.* minecraft:bread")), 4);
    assert_eq!(result(&mut p, &format!("execute if items entity {villager} mob.inventory.3 *")), 4, "its own slot");

    let pillager = "@e[type=minecraft:pillager,limit=1]";
    let id = put(&mut p, Kind::Pillager, 6.5, 4.5);
    result(&mut p, &format!("item replace entity {pillager} mob.inventory.4 with minecraft:stone 6"));
    let bag = &p.s.mob_ref(id).expect("pillager").ill.inventory;
    assert_eq!(bag.iter().flatten().collect::<Vec<_>>(), [&stack("stone", 6)]);
    let beyond = operator(&mut p, &format!("item replace entity {pillager} mob.inventory.5 with minecraft:stone"));
    assert!(!beyond.0, "a bag of five slots");

    let donkey = "@e[type=minecraft:donkey,limit=1]";
    let id = put(&mut p, Kind::Donkey, 4.5, 7.5);
    let write = |slot: &str, item: &str| format!("item replace entity {donkey} {slot} with minecraft:{item}");
    assert!(!operator(&mut p, &write("horse.14", "stone")).0, "no chest, no slot");
    assert!(!operator(&mut p, &write("horse.chest", "stone")).0, "only a chest goes there");
    result(&mut p, &write("horse.chest", "chest"));
    assert_eq!(result(&mut p, &format!("execute if items entity {donkey} horse.chest minecraft:chest")), 1);
    result(&mut p, &write("horse.14", "stone 3"));
    assert_eq!(result(&mut p, &format!("execute if items entity {donkey} horse.* minecraft:stone")), 3);
    result(&mut p, &write("horse.chest", "air"));
    let mount = &p.s.mob_ref(id).expect("donkey").mount;
    assert!(!mount.chest && mount.inventory.iter().all(Option::is_none), "the chest left with its contents");

    let table = "\"minecraft:chests/simple_dungeon\"";
    result(&mut p, &format!("summon minecraft:chest_minecart 8.5 -60 8.5 {{LootTable:{table},LootTableSeed:1L}}"));
    let cart = "@e[type=minecraft:chest_minecart,limit=1]";
    assert!(result(&mut p, &format!("execute if items entity {cart} container.* *")) > 0, "sealed loot drawn");
    result(&mut p, &format!("item replace entity {cart} container.26 with minecraft:dirt 5"));
    assert_eq!(result(&mut p, &format!("execute if items entity {cart} container.26 minecraft:dirt")), 5);

    result(&mut p, "summon minecraft:item_display 2.5 -58 6.5");
    let shown = "@e[type=minecraft:item_display,limit=1]";
    result(&mut p, &format!("item replace entity {shown} contents with minecraft:apple"));
    assert_eq!(result(&mut p, &format!("execute if items entity {shown} contents minecraft:apple")), 1);

    result(&mut p, "item replace entity @s player.cursor with minecraft:apple 7");
    assert_eq!(p.s.life.inv_menu.carried, Some(stack("apple", 7)));
    assert_eq!(result(&mut p, "execute if items entity @s player.cursor minecraft:apple"), 7);
    result(&mut p, "item replace entity @s player.cursor with minecraft:air");

    // A crafting slot written by a command: the result follows at once.
    result(&mut p, "item replace entity @s player.crafting.0 with minecraft:oak_log");
    assert_eq!(p.s.slots[0].as_ref().map(|s| s.id.as_str()), Some("minecraft:oak_planks"));
}

/// What a projectile is picked up as, or looks like, is its slot 0: whatever is written there for an
/// arrow or a trident, one item of the stack for a fireball, the kind's own item for nothing. The
/// other thrown items have no slot. Before: no projectile had one.
#[test]
fn the_slot_of_a_projectile() {
    let (mut p, _dir) = new_world("m20-projectile-slot");
    let shoot = |p: &mut Probe, kind: &str| {
        result(p, &format!("summon minecraft:{kind} 4.5 -50 4.5 {{NoGravity:1b}}"));
        E::Other(p.s.proj.list.last().expect("projectile").id)
    };
    let shown = |p: &Probe, i: u8| p.s.proj.list.last().expect("projectile").shown(i);
    let tipped = with(stack("tipped_arrow", 5), "potion_contents", Nbt::String("minecraft:healing".into()));

    let arrow = shoot(&mut p, "arrow");
    let [slot] = p.s.entity_slot_range(arrow, "contents")[..] else { panic!("one slot") };
    assert_eq!(p.s.slot_get(slot), Some(stack("arrow", 1)));
    assert!(p.s.slot_set(slot, Some(tipped.clone())));
    assert_eq!(p.s.slot_get(slot), Some(tipped.clone()), "the whole stack");
    assert_eq!(shown(&p, 11).map(|m| m.0), Some(Meta::Int(crate::projectiles::hits::potion_color(&tipped))));
    assert!(p.s.slot_set(slot, None));
    assert_eq!((p.s.slot_get(slot), shown(&p, 11).map(|m| m.0)), (Some(stack("arrow", 1)), Some(Meta::Int(-1))));

    let trident = shoot(&mut p, "trident");
    let [slot] = p.s.entity_slot_range(trident, "contents")[..] else { panic!("one slot") };
    assert!(p.s.slot_set(slot, Some(stack("stone", 3))));
    assert_eq!(p.s.slot_get(slot), Some(stack("stone", 3)));

    for kind in ["small_fireball", "fireball"] {
        let ball = shoot(&mut p, kind);
        let [slot] = p.s.entity_slot_range(ball, "contents")[..] else { panic!("one slot") };
        let before = shown(&p, 8);
        assert!(p.s.slot_set(slot, Some(stack("apple", 5))));
        assert_eq!(p.s.slot_get(slot), Some(stack("apple", 1)), "one item");
        assert!(shown(&p, 8).is_some_and(|m| before.is_none_or(|b| b.0 != m.0) && m.1), "to be sent");
        assert!(p.s.slot_set(slot, None));
        assert_eq!(p.s.slot_get(slot), Some(stack("fire_charge", 1)));
    }
    for kind in ["snowball", "wither_skull"] {
        let thrown = shoot(&mut p, kind);
        assert!(p.s.entity_slot_range(thrown, "contents").is_empty(), "{kind} has a slot");
    }
}

/// The bag read from the data of an entity is filled again stack by stack: two stacks of the same
/// item become one. Before: each kept its slot.
#[test]
fn a_bag_read_again_gathers_its_stacks() {
    let (mut p, _dir) = new_world("m20-bag");
    let bag = "{id:\"minecraft:bread\",count:40},{id:\"minecraft:stone\",count:1},{id:\"minecraft:bread\",count:30}";
    for (kind, name) in [(Kind::Villager, "villager"), (Kind::Pillager, "pillager"), (Kind::Piglin, "piglin")] {
        result(&mut p, &format!("summon minecraft:{name} 4.5 -60 4.5 {{NoAI:1b,Inventory:[{bag}]}}"));
        let m = p.s.mobs.list.iter().find(|m| m.kind == kind).expect("summoned");
        let held: Vec<_> = (0..4).map(|i| crate::mobs::gear::bag_get(m, i).cloned()).collect();
        assert_eq!(held, [Some(stack("bread", 64)), Some(stack("stone", 1)), Some(stack("bread", 6)), None], "{name}");
    }
}

/// A shelf swap makes no vibration when the stack taken back says so itself. Before: only its
/// item's default was read.
#[test]
fn a_shelf_gives_a_quiet_stack_back_in_silence() {
    let (mut p, _dir) = new_world("m20-shelf");
    result(&mut p, "setblock 5 -60 5 minecraft:oak_shelf[facing=north]");
    let at = [5, -60, 5];
    let hand = 36 + p.s.held as usize;
    let finished = |p: &Probe| p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:item_interact_finish").count();
    let quiet = compound(&[("interact_vibrations", Nbt::Byte(0))]);
    let mut heard = Vec::new();
    for held in [stack("apple", 1), with(stack("apple", 1), "use_effects", quiet)] {
        p.s.slots[hand] = Some(held);
        for _ in 0..2 {
            let state = p.s.st(at);
            let _ = p.s.shelf_use_item(at, state, crate::blocks::Dir::North, [0.9, 0.5, 0.0], hand);
        }
        assert!(p.s.slots[hand].is_some(), "taken back");
        heard.push(finished(&p));
    }
    assert_eq!(heard, [2, 3], "put and taken; then put only");
}

/// A frame takes one item of the stack a command puts in it, with the sound of an item put in.
#[test]
fn a_frame_filled_by_a_command_holds_one_item() {
    let (mut p, _dir) = new_world("m20-frame");
    result(&mut p, "setblock 2 -60 4 minecraft:stone");
    result(&mut p, "summon minecraft:item_frame 2 -60 3 {Facing:2b}");
    let frame = "@e[type=minecraft:item_frame,limit=1]";
    let (ok, _, sent) = operator(&mut p, &format!("item replace entity {frame} contents with minecraft:apple 5"));
    assert!(ok, "{sent}");
    assert_eq!(result(&mut p, &format!("execute if items entity {frame} contents minecraft:apple")), 1);
    let id = p.s.sound_id("minecraft:entity.item_frame.add_item").expect("sound");
    assert!(sent.contains(&format!("Id({id})")), "no sound: {sent}");
}

/// `/item` reads and writes another player's slots, never the host's.
#[test]
fn item_reaches_another_players_slots() {
    let (mut p, _dir) = new_world("m20-item-guest");
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    result(&mut p, "item replace entity Guest weapon.mainhand with minecraft:apple 3");
    assert!(p.s.slots.iter().all(Option::is_none), "the host received it");
    assert_eq!(result(&mut p, "execute if items entity Guest weapon.mainhand minecraft:apple"), 3);
    result(&mut p, "item modify entity Guest weapon.mainhand {type:\"minecraft:set_count\",count:2}");
    result(&mut p, "item replace entity @s hotbar.4 from entity Guest weapon.mainhand");
    assert_eq!(p.s.slots[40], Some(stack("apple", 2)));
    p.s.lan_close();
}

/// The menu of a donkey closes once a command took its chest: a click in it no longer reaches
/// slots that are gone.
#[test]
fn a_donkeys_menu_closes_with_its_chest() {
    let (mut p, _dir) = new_world("m20-mount-menu");
    let id = put(&mut p, Kind::Donkey, 2.5, 0.5);
    p.s.mobs.get_mut(id).expect("donkey").mount.flags |= crate::mobs::mounts::FLAG_TAME;
    let donkey = "@e[type=minecraft:donkey,limit=1]";
    result(&mut p, &format!("item replace entity {donkey} horse.chest with minecraft:chest"));
    result(&mut p, &format!("item replace entity {donkey} horse.3 with minecraft:stone 5"));
    p.s.sneaking = true;
    assert!(p.s.player_interact(id, 0), "click refused");
    let first = p.s.life.menu.as_ref().expect("no menu").own.iter().position(|s| s.is_some()).expect("stone") as i16;
    result(&mut p, &format!("item replace entity {donkey} horse.chest with minecraft:air"));
    click(&mut p, first, mode::PICKUP);
    ticks(&mut p, 1);
    assert!(p.s.life.menu.is_none(), "the menu stayed open");
    let carried = p.s.slots.iter().flatten().chain(&p.s.life.inv_menu.carried).any(|s| s.id == "minecraft:stone");
    assert!(!carried, "taken from a chest that is gone");
}

// ---- attributes ---------------------------------------------------------------------------------

/// Every mob has the living entities' table and the follow range, others by species only. Before:
/// nine attributes refused on every mob, scale among them, and `attack_damage` taken by a cow.
#[test]
fn attributes_of_a_mob_outside_the_simulated_ones() {
    let (mut p, _dir) = new_world("m20-mob-attributes");
    let zombie = put(&mut p, Kind::Zombie, 4.5, 0.5);
    put(&mut p, Kind::Cow, 6.5, 4.5);
    // The client holds the zombie's chunk: it is told about the zombie.
    p.s.view = 8;
    p.s.sent.insert((0, 0));
    ticks(&mut p, 2);
    assert!(p.s.mob_ref(zombie).expect("zombie").track.seen(), "not paired");
    let scale = |op: &str| format!("attribute @e[type=minecraft:zombie,limit=1] minecraft:scale {op}");
    assert_eq!(result(&mut p, &scale("base get 10")), 10);
    result(&mut p, &scale("base set 2"));
    ticks(&mut p, 1);
    let names = &p.s.data.registry("minecraft:attribute").expect("attributes").entries;
    let index = names.iter().position(|n| n == "minecraft:scale").expect("scale") as i32;
    let sent = p.take_events().into_iter().filter_map(|e| match e {
        Event::Attributes { entity, attributes } if entity == zombie => Some(attributes),
        _ => None,
    });
    let sent: Vec<f64> = sent.flatten().filter(|a| a.id == index).map(|a| a.base).collect();
    assert_eq!(sent, [2.0], "scale sent to the client");
    result(&mut p, &scale("modifier add t:a 0.5 add_multiplied_base"));
    refused(&mut p, &scale("modifier add t:a 1 add_value"), "commands.attribute.failed.modifier_already_present");
    assert_eq!(result(&mut p, &scale("get 10")), 30);
    assert_eq!(result(&mut p, &scale("modifier value get t:a 10")), 5);
    let saved = p.s.mob_ref(zombie).expect("zombie").attrs.save();
    let scale_entry = crate::attrs::saved_entry(&saved, "minecraft:scale");
    assert_eq!(scale_entry, Some((Some(2.0), vec![("t:a".to_owned(), 0.5, 1)])), "saved with the mob");
    result(&mut p, &scale("modifier remove t:a"));
    result(&mut p, &scale("base reset"));
    assert_eq!(result(&mut p, &scale("get 10")), 10);
    let none = "commands.attribute.failed.no_attribute";
    refused(&mut p, "attribute @e[type=minecraft:cow,limit=1] minecraft:attack_damage get", none);
    refused(&mut p, "attribute @e[type=minecraft:zombie,limit=1] minecraft:tempt_range get", none);
    refused(&mut p, "attribute @e[type=minecraft:zombie,limit=1] minecraft:flying_speed get", none);
}

/// Species that have, or lack, the attributes outside the common table, and the bases that differ
/// from the registry's.
#[test]
fn attributes_of_the_species() {
    use Kind::*;

    use crate::attrs::mob_type_default as base;
    // Same species, whatever the order.
    let same = |name: &str, have: bool, list: &[Kind]| {
        for k in Kind::ALL {
            assert_eq!(base(k, name).is_some() == have, list.contains(&k), "{k:?} {name}");
        }
    };
    let harmless = [
        Pig,
        Cow,
        Sheep,
        Chicken,
        Villager,
        WanderingTrader,
        Mooshroom,
        Bat,
        Turtle,
        SulfurCube,
        Horse,
        Donkey,
        Mule,
        Llama,
        TraderLlama,
        SkeletonHorse,
        ZombieHorse,
        Camel,
        CamelHusk,
        SnowGolem,
        CopperGolem,
        Cod,
        Salmon,
        Pufferfish,
        TropicalFish,
        Squid,
        GlowSquid,
        Tadpole,
        Armadillo,
        Sniffer,
        Ghast,
        Strider,
        HappyGhast,
        EnderDragon,
        Shulker,
    ];
    same("minecraft:attack_damage", false, &harmless);
    let tempted = [
        Pig,
        Cow,
        Sheep,
        Chicken,
        Wolf,
        Cat,
        Rabbit,
        Mooshroom,
        Ocelot,
        PolarBear,
        Turtle,
        Parrot,
        SulfurCube,
        Horse,
        Donkey,
        Mule,
        Llama,
        TraderLlama,
        SkeletonHorse,
        ZombieHorse,
        Camel,
        CamelHusk,
        Nautilus,
        ZombieNautilus,
        Goat,
        Frog,
        Tadpole,
        Armadillo,
        Sniffer,
        Axolotl,
        Bee,
        Fox,
        Panda,
        Strider,
        HappyGhast,
    ];
    same("minecraft:tempt_range", true, &tempted);
    same("minecraft:flying_speed", true, &[Allay, Bee, Wither, Parrot, Ghast, HappyGhast]);
    same("minecraft:scale", true, &Kind::ALL);
    same("minecraft:luck", true, &[]);
    for (kind, name, value) in [
        (HappyGhast, "tempt_range", 16.0),
        (SulfurCube, "tempt_range", 8.0),
        (Bee, "flying_speed", f64::from(0.6f32)),
        (Ghast, "flying_speed", 0.06),
        (EnderDragon, "camera_distance", 16.0),
        (Ghast, "camera_distance", 8.0),
        (Zombie, "camera_distance", 4.0),
        (Cow, "name_tag_distance", 64.0),
    ] {
        assert_eq!(base(kind, &format!("minecraft:{name}")), Some(value), "{kind:?} {name}");
    }
}

/// `/attribute` on another player: its own values, answers to the source.
#[test]
fn attributes_of_another_player() {
    let (mut p, _dir) = new_world("m20-guest-attributes");
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    let (ok, _, sent) = operator(&mut p, "attribute Guest minecraft:max_health base set 30");
    assert!(ok && sent.contains("commands.attribute.base_value.set.success") && sent.contains("Guest"), "{sent}");
    assert_eq!(result(&mut p, "attribute Guest minecraft:max_health base get"), 30);
    assert_eq!(result(&mut p, "attribute @s minecraft:max_health base get"), 20, "the host's changed");
    refused(&mut p, "attribute Guest minecraft:tempt_range get", "commands.attribute.failed.no_attribute");
    p.s.lan_close();
}

/// `modifier remove` takes away the modifier of a worn item, of an effect or of the mode, until
/// what gives it comes back. Before: only the saved modifiers were found.
#[test]
fn a_modifier_given_by_equipment_effect_or_mode_is_removed() {
    let (mut p, _dir) = new_world("m20-remove-modifier");
    let armor = |op: &str| format!("attribute @s minecraft:armor {op}");
    p.s.slots[6] = Some(stack("iron_chestplate", 1));
    p.s.equipment_tick();
    assert_eq!(result(&mut p, &armor("get")), 6);
    let remove = armor("modifier remove minecraft:armor.chestplate");
    result(&mut p, &remove);
    refused(&mut p, &remove, "commands.attribute.failed.no_modifier");
    p.s.equipment_tick();
    assert_eq!(result(&mut p, &armor("get")), 0, "removed as long as the slot does not change");
    let worn = p.s.slots[6].take();
    p.s.equipment_tick();
    p.s.slots[6] = worn;
    p.s.equipment_tick();
    assert_eq!(result(&mut p, &armor("get")), 6, "worn again");

    let health = |op: &str| format!("attribute @s minecraft:max_health {op}");
    p.s.add_effect(crate::effects::Inst::new("minecraft:health_boost", 600, 0));
    assert_eq!(result(&mut p, &health("get")), 24);
    result(&mut p, &health("modifier remove minecraft:effect.health_boost"));
    assert_eq!(result(&mut p, &health("get")), 20);
    p.s.add_effect(crate::effects::Inst::new("minecraft:health_boost", 600, 1));
    assert_eq!(result(&mut p, &health("get")), 28, "given again, stronger");

    let range = |op: &str| format!("attribute @s minecraft:block_interaction_range {op}");
    p.s.game_mode = 1;
    assert_eq!(result(&mut p, &range("get 10")), 50);
    result(&mut p, &range("modifier remove minecraft:creative_mode_block_range"));
    assert_eq!(result(&mut p, &range("get 10")), 45);
    p.s.equipment_tick();
    assert_eq!(result(&mut p, &range("get 10")), 50, "the mode puts it on again every tick");
}

// ---- enchant ----------------------------------------------------------------------------------

/// `/enchant` reaches another player's hand, not the host's.
#[test]
fn enchant_reaches_another_players_hand() {
    let (mut p, _dir) = new_world("m20-enchant");
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    let host_hand = 36 + p.s.held as usize;
    p.s.slots[host_hand] = Some(stack("diamond_sword", 1));
    let guest = p.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_deref_mut()).expect("guest in game");
    let guest_hand = 36 + guest.held as usize;
    guest.slots[guest_hand] = Some(stack("iron_sword", 1));
    result(&mut p, "enchant Guest minecraft:sharpness 2");
    let guest = p.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_deref()).expect("guest in game");
    let hand = guest.slots[guest_hand].as_ref().expect("the guest's sword");
    assert_eq!(
        (hand.id.as_str(), p.s.life.items.enchantment(hand, "minecraft:sharpness")),
        ("minecraft:iron_sword", 2)
    );
    assert_eq!(p.s.slots[host_hand], Some(stack("diamond_sword", 1)), "the host's hand");
    refused(&mut p, "enchant Guest minecraft:efficiency 1", "commands.enchant.failed.incompatible");
    p.s.lan_close();
}

/// A mob's sword enchanted by the command changes in place: no equip sound.
#[test]
fn enchanting_a_mobs_hand_is_silent() {
    let (mut p, _dir) = new_world("m20-enchant-mob");
    let id = put(&mut p, Kind::Zombie, 4.5, 4.5);
    let worn_in_hand =
        with(stack("iron_sword", 1), "equippable", compound(&[("slot", Nbt::String("mainhand".into()))]));
    p.s.mobs.get_mut(id).expect("zombie").equipment[0] = Some(worn_in_hand);
    ticks(&mut p, 2);
    let (ok, _, sent) = operator(&mut p, "enchant @e[type=minecraft:zombie,limit=1] minecraft:sharpness 3");
    assert!(ok, "{sent}");
    assert!(!sent.contains("Sound("), "the equip sound played: {sent}");
    let hand = p.s.mob_ref(id).expect("zombie").equipment[0].clone().expect("sword");
    assert_eq!(p.s.life.items.enchantment(&hand, "minecraft:sharpness"), 3);
}

// ---- loot of a killed entity ------------------------------------------------------------------

/// `/loot … kill`: refused only for a type without a table; a table missing from the packs draws
/// nothing, and only a mob's data names another one.
#[test]
fn kill_loot_follows_the_type_of_the_target() {
    let (mut p, _dir) = new_world("m20-kill-loot");
    assert_eq!(result(&mut p, "loot spawn ~ ~ ~ kill @s"), 0, "a player drops nothing");
    result(&mut p, "summon minecraft:zombie 4.5 -60 4.5 {NoAI:1b,DeathLootTable:\"x:missing\"}");
    assert_eq!(result(&mut p, "loot spawn ~ ~ ~ kill @e[type=minecraft:zombie,limit=1]"), 0);
    result(&mut p, "summon minecraft:armor_stand 6.5 -60 4.5 {DeathLootTable:\"minecraft:entities/zombie\"}");
    let (ok, _, sent) = operator(&mut p, "loot spawn ~ ~ ~ kill @e[type=minecraft:armor_stand,limit=1]");
    assert!(ok && sent.contains("minecraft:entities/armor_stand"), "{sent}");
    result(&mut p, "summon minecraft:minecart 8.5 -60 4.5 {DeathLootTable:\"minecraft:entities/zombie\"}");
    let cart = "loot spawn ~ ~ ~ kill @e[type=minecraft:minecart,limit=1]";
    refused(&mut p, cart, "commands.drop.no_loot_table.entity");
}

/// Loot reserved to a kill by a player falls when another player runs the command too.
#[test]
fn a_guest_kills_like_the_host() {
    let (mut p, dir) = new_world("m20-guest-kill");
    let table = r#"{"type":"minecraft:entity","pools":[{"rolls":1,"condition":{"type":"minecraft:killed_by_player"},
        "entries":[{"type":"minecraft:item","name":"minecraft:apple"}]}]}"#;
    load_pack(&mut p, &dir, &[("data/x/loot_table/prize.json", table)]);
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    result(&mut p, "summon minecraft:zombie 4.5 -60 4.5 {NoAI:1b,DeathLootTable:\"x:prize\"}");
    let loot = "loot spawn ~ ~ ~ kill @e[type=minecraft:zombie,limit=1]";
    assert_eq!(result(&mut p, loot), 1, "the host");
    assert_eq!(result(&mut p, &format!("execute as Guest run {loot}")), 1, "a guest");
    assert_eq!(result(&mut p, &format!("execute as @e[type=minecraft:zombie] run {loot}")), 0, "a mob");
    p.s.lan_close();
}

// ---- recipes credited -------------------------------------------------------------------------

/// `recipe_crafted` for a result taken from a furnace, a stonecutter and a smithing table, with
/// the inputs as they were before the recipe used them.
#[test]
fn every_station_credits_its_recipe() {
    let (mut p, dir) = new_world("m20-recipe-crafted");
    let criterion = |recipe: &str, ingredient: &str| {
        let conditions = serde_json::json!({
            "recipes": format!("minecraft:{recipe}"),
            "ingredients": [{ "items": format!("minecraft:{ingredient}") }],
        });
        let c = serde_json::json!({ "trigger": "minecraft:recipe_crafted", "conditions": conditions });
        serde_json::json!({ "criteria": { "c": c } }).to_string()
    };
    let furnace = criterion("iron_ingot_from_smelting_raw_iron", "raw_iron");
    let cutter = criterion("stone_slab_from_stone_stonecutting", "stone");
    let smith = criterion("netherite_sword_smithing", "netherite_ingot");
    let files = [
        ("data/x/advancement/furnace.json", furnace.as_str()),
        ("data/x/advancement/cutter.json", cutter.as_str()),
        ("data/x/advancement/smith.json", smith.as_str()),
    ];
    load_pack(&mut p, &dir, &files);
    result(
        &mut p,
        "setblock 1 -60 1 minecraft:furnace{Items:[{Slot:0b,id:\"minecraft:raw_iron\",count:2},\
         {Slot:2b,id:\"minecraft:iron_ingot\",count:1}],RecipesUsed:{\"minecraft:iron_ingot_from_smelting_raw_iron\":1}}",
    );
    assert!(p.s.use_block([1, -60, 1]), "furnace");
    click(&mut p, 2, mode::QUICK_MOVE);
    p.s.close_menu(false);

    // The only stone is used up by the cut: the criterion still sees it.
    result(&mut p, "setblock 1 -60 1 minecraft:stonecutter");
    p.s.slots[36] = Some(stack("stone", 1));
    assert!(p.s.use_block([1, -60, 1]), "stonecutter");
    click(&mut p, 29, mode::QUICK_MOVE);
    let m = p.s.life.menu.as_ref().expect("menu");
    let cuts = &p.s.life.stations.stonecut;
    let k = m.st.cut.iter().position(|&i| cuts[i].1.id == "minecraft:stone_slab").expect("slab") as i32;
    let mut packet = Vec::new();
    rc_proto::varint::write_varint(&mut packet, p.s.current_window());
    rc_proto::varint::write_varint(&mut packet, k);
    let button = p.s.peer.ids().container_button_click;
    assert!(p.s.station_packet(button, &mut rc_proto::Reader::new(&packet)));
    click(&mut p, 1, mode::QUICK_MOVE);
    p.s.close_menu(false);

    result(&mut p, "setblock 1 -60 1 minecraft:smithing_table");
    for (k, id) in ["netherite_upgrade_smithing_template", "diamond_sword", "netherite_ingot"].into_iter().enumerate() {
        p.s.slots[36 + k] = Some(stack(id, 1));
    }
    assert!(p.s.use_block([1, -60, 1]), "smithing table");
    for k in 31..34 {
        click(&mut p, k, mode::QUICK_MOVE);
    }
    click(&mut p, 3, mode::QUICK_MOVE);
    let credited = ["x:furnace", "x:cutter", "x:smith"].map(|id| (id, advancement_done(&p, id)));
    assert_eq!(credited, [("x:furnace", true), ("x:cutter", true), ("x:smith", true)]);
}

// ---- component of the stack -------------------------------------------------------------------

/// An apple its patch makes a fuel is taken by the fuel slot and burns its own time; a coal with
/// another time burns that one.
#[test]
fn a_furnace_burns_the_stacks_own_fuel() {
    let (mut p, _dir) = new_world("m20-fuel");
    for (z, item, burn_time) in [(1, "apple", 70), (2, "coal", 90)] {
        let raw_iron = "Items:[{Slot:0b,id:\"minecraft:raw_iron\",count:2}]";
        result(&mut p, &format!("setblock 1 -60 {z} minecraft:furnace{{{raw_iron}}}"));
        let own = compound(&[("burn_time", Nbt::Int(burn_time))]);
        p.s.slots[36] = Some(with(stack(item, 1), "cooking_fuel", own));
        assert!(p.s.use_block([1, -60, z]), "furnace");
        click(&mut p, 30, mode::QUICK_MOVE);
        assert!(p.s.slots[36].is_none(), "{item} refused by the fuel slot");
        p.tick();
        assert_eq!(p.s.life.furnaces.get(&[1, -60, z]).map(|f| f.lit_total), Some(burn_time), "{item}");
        p.s.close_menu(false);
    }
}

/// Blaze powder with its own number of uses fuels the brewing stand for that many.
#[test]
fn a_brewing_stand_uses_the_stacks_own_fuel() {
    let (mut p, _dir) = new_world("m20-brewing-fuel");
    result(
        &mut p,
        "setblock 1 -60 1 minecraft:brewing_stand{Items:[{Slot:4b,id:\"minecraft:blaze_powder\",count:2,\
         components:{\"minecraft:brewing_fuel\":{uses:3}}}]}",
    );
    p.tick();
    p.tick();
    assert_eq!(p.s.life.brewers.get(&[1, -60, 1]).map(|b| b.fuel), Some(3));
}

/// Repair material, villager food, weapon and food read from the stack.
#[test]
fn stacks_are_read_before_their_item() {
    let (mut p, _dir) = new_world("m20-stack-components");
    let sticks = compound(&[("items", Nbt::String("minecraft:stick".into()))]);
    let sword = with(stack("diamond_sword", 1), "repairable", sticks);
    let repairs = |with: &str| crate::stations::valid_repair(&p.s.life.items, &sword, &stack(with, 1));
    let material = (repairs("stick"), repairs("diamond"));

    let feast = |s: Stack| with(s, "villager_food", compound(&[("nutrition", Nbt::Int(9))]));
    let foods = [stack("bread", 1), feast(stack("bread", 1)), feast(stack("apple", 1))];
    let foods = foods.map(|s| p.s.villager_food(&s));

    p.s.s9_player_hit(1.0, Some(&with(stack("stick", 1), "weapon", Nbt::Compound(Vec::new()))));
    p.s.s9_player_hit(1.0, Some(&stack("apple", 1)));
    let used = |id: &str| p.s.prog.stats.get("minecraft:used", id);
    let used = (used("minecraft:stick"), used("minecraft:apple"));

    // A wounded tame nautilus heals by the food of the stack it is given.
    let id = put(&mut p, Kind::Nautilus, 2.5, 2.5);
    {
        let m = p.s.mobs.get_mut(id).expect("nautilus");
        (m.tame, m.health) = (true, 2.0);
    }
    let fish = with(stack("cod", 1), "food", compound(&[("nutrition", Nbt::Int(4)), ("saturation", Nbt::Float(0.1))]));
    let hand = 36 + p.s.held as usize;
    p.s.slots[hand] = Some(fish);
    p.s.sneaking = false;
    assert!(p.s.player_interact(id, 0), "click refused");
    let health = p.s.mob_ref(id).expect("nautilus").health;
    assert_eq!(
        (material, foods, used, health),
        ((true, false), [Some(4), Some(9), Some(9)], (1, 0), 10.0),
        "repair by stick or diamond, nutrition for a villager, hits counted, health 2 + 2 x 4"
    );
}
