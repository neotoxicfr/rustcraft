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
    // The projectile being resolved is out of the list: a loot table still reads its slot.
    shoot(&mut p, "arrow");
    let flying = p.s.proj.list.pop().expect("arrow");
    let ctx = crate::progress::pred::Ctx {
        direct_attacker: Some(crate::progress::pred::Who::Proj(&flying)),
        ..Default::default()
    };
    let read = crate::loot::LootWorld::slots(&p.s.loot_world(ctx), "direct_attacker", "contents");
    assert_eq!(read, Some(vec![Some(stack("arrow", 1))]));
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

/// A frame takes one item of the stack a command puts in it, with the sound of an item put in, once.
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
    assert_eq!(sent.matches(&format!("Id({id})")).count(), 1, "one sound: {sent}");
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
    assert_eq!(result(&mut p, &range("get 10")), 45, "from the player's own tick on");
    p.s.sync_attributes();
    assert_eq!(result(&mut p, &range("get 10")), 50);
    result(&mut p, &range("modifier remove minecraft:creative_mode_block_range"));
    assert_eq!(result(&mut p, &range("get 10")), 45);
    p.s.equipment_tick();
    assert_eq!(result(&mut p, &range("get 10")), 50, "the mode puts it on again every tick");
}

/// The absorption reserve follows its maximum down at the player's next tick, however a command
/// lowered it: modifier of the effect or of a worn piece taken away, base, saved modifier. Lowered
/// and raised again before that tick, nothing is lost. Before: the hearts stayed.
#[test]
fn a_command_lowering_the_maximum_absorption_takes_the_reserve() {
    let (mut p, _dir) = new_world("m20-absorption-cap");
    let max = |op: &str| format!("attribute @s minecraft:max_absorption {op}");
    let absorb = |p: &mut Probe| {
        p.s.remove_effect("minecraft:absorption");
        p.s.add_effect(crate::effects::Inst::new("minecraft:absorption", 600, 0));
        assert_eq!(p.s.life.fx.absorption, 4.0);
    };
    absorb(&mut p);
    result(&mut p, &max("modifier remove minecraft:effect.absorption"));
    ticks(&mut p, 1);
    assert_eq!(p.s.life.fx.absorption, 0.0, "modifier of the effect");

    absorb(&mut p);
    result(&mut p, &max("base set -3"));
    ticks(&mut p, 1);
    assert_eq!(p.s.life.fx.absorption, 1.0, "base");
    result(&mut p, &max("base reset"));

    result(&mut p, &max("modifier add t:a 8 add_value"));
    absorb(&mut p);
    p.s.life.fx.absorption = 12.0;
    result(&mut p, &max("modifier remove t:a"));
    result(&mut p, &max("modifier add t:a 8 add_value"));
    ticks(&mut p, 1);
    assert_eq!(p.s.life.fx.absorption, 12.0, "raised again before the tick");
    result(&mut p, &max("modifier remove t:a"));
    ticks(&mut p, 1);
    assert_eq!(p.s.life.fx.absorption, 4.0, "saved modifier");
    p.s.remove_effect("minecraft:absorption");

    let modifier = compound(&[
        ("type", Nbt::String("minecraft:max_absorption".into())),
        ("id", Nbt::String("t:helmet".into())),
        ("amount", Nbt::Double(6.0)),
        ("operation", Nbt::String("add_value".into())),
    ]);
    p.s.slots[5] = Some(with(stack("iron_helmet", 1), "attribute_modifiers", Nbt::List(vec![modifier])));
    ticks(&mut p, 1);
    p.s.life.fx.absorption = 6.0;
    result(&mut p, &max("modifier remove t:helmet"));
    ticks(&mut p, 1);
    assert_eq!(p.s.life.fx.absorption, 0.0, "modifier of the helmet");
}

/// Back through the end credits, the new entity is given its effects again: the modifiers a command
/// had taken from them are back, and the absorption fills its reserve. Before: they stayed away.
#[test]
fn the_end_credits_give_the_effects_their_modifiers_back() {
    let (mut p, _dir) = new_world("m20-credits");
    let speed = |op: &str| format!("attribute @s minecraft:movement_speed {op}");
    p.s.add_effect(crate::effects::Inst::new("minecraft:speed", 600, 0));
    p.s.add_effect(crate::effects::Inst::new("minecraft:absorption", 600, 0));
    result(&mut p, &speed("modifier remove minecraft:effect.speed"));
    result(&mut p, "attribute @s minecraft:max_absorption modifier remove minecraft:effect.absorption");
    assert_eq!(result(&mut p, &speed("get 1000")), 100);
    p.s.dims.won_game = true;
    p.s.respawn_after_credits();
    assert_eq!(result(&mut p, &speed("get 1000")), 120);
    assert_eq!(p.s.life.fx.absorption, 4.0);
}

/// The player file holds the modifiers of the effects with the attributes, as the game writes and
/// expects them: read back, they count once and leave with their effect. Before: missing from our
/// files (an effect without its bonus in the game), counted twice from the game's and kept for good.
#[test]
fn the_player_file_holds_the_modifiers_of_the_effects() {
    let (mut p, _dir) = new_world("m20-player-file");
    result(&mut p, "attribute @s minecraft:movement_speed modifier add t:a 0.1 add_value");
    p.s.add_effect(crate::effects::Inst::new("minecraft:speed", 600, 1));
    p.s.add_effect(crate::effects::Inst::new("minecraft:health_boost", 600, 0));
    let file = p.s.player_nbt();
    let saved = |file: &Nbt, name: &str| {
        crate::attrs::saved_entry(crate::nbtio::list(file.get("attributes")), name).unwrap_or_default()
    };
    let by_command = ("t:a".to_owned(), 0.1, 0);
    let by_effect = ("minecraft:effect.speed".to_owned(), f64::from(0.2f32) * 2.0, 2);
    let base = f64::from(0.1f32);
    assert_eq!(saved(&file, "minecraft:movement_speed"), (Some(base), vec![by_command.clone(), by_effect]));
    let boost = ("minecraft:effect.health_boost".to_owned(), 4.0, 0);
    assert_eq!(saved(&file, "minecraft:max_health"), (Some(20.0), vec![boost]));

    let path = p.s.pdata.path.clone();
    std::fs::create_dir_all(path.parent().expect("folder")).expect("player folder");
    let world = path.ancestors().nth(3).expect("world").to_owned();
    std::fs::write(&path, crate::nbtio::encode_root(&file)).expect("player file");
    let read = crate::player::PlayerData::read(&world, p.s.uuid).expect("player read");
    assert_eq!(saved(&read.root, "minecraft:movement_speed"), (Some(base), vec![by_command]));
    assert_eq!(saved(&read.root, "minecraft:max_health"), (Some(20.0), vec![]));
    assert_eq!(crate::effects::saved(&read.root).len(), 2, "the effects themselves are kept");
}

/// A command that must succeed, whose events are left to [`told`].
#[track_caller]
fn run(p: &mut Probe, text: &str) {
    let mut src = p.s.player_source();
    src.level = 4;
    assert!(p.s.perform(src, text).0, "{text}");
}

/// Network identifier of the entity `selector` finds.
#[track_caller]
fn id_of(p: &mut Probe, selector: &str) -> i32 {
    let mut src = p.s.player_source();
    src.level = 4;
    let found = p.s.arg_entities(&src, selector, false).unwrap_or_else(|_| panic!("{selector}: nothing"));
    p.s.ent_id(found[0])
}

/// What the clients are told of attribute `name` of entity `id` while `act` runs: base and
/// modifier identifiers, each time.
fn told(p: &mut Probe, id: i32, name: &str, act: impl FnOnce(&mut Probe)) -> Vec<(f64, Vec<String>)> {
    let _ = p.take_events();
    act(p);
    let names = &p.s.data.registry("minecraft:attribute").expect("attributes").entries;
    let index = names.iter().position(|n| n == name).expect("attribute") as i32;
    let sent = p.take_events().into_iter().filter_map(|e| match e {
        Event::Attributes { entity, attributes } if entity == id => Some(attributes),
        _ => None,
    });
    let of_name = sent.flatten().filter(|a| a.id == index);
    of_name.map(|a| (a.base, a.modifiers.into_iter().map(|m| m.id).collect())).collect()
}

/// A stick whose modifier doubles the scale of who wears it on its head.
const TALL_HAT: &str = "minecraft:stick[attribute_modifiers=[{type:\"minecraft:scale\",id:\"t:tall\",amount:1,\
    operation:\"add_value\",slot:\"head\"}]]";

/// The equipment of a mob also works on the attributes the simulation does not read (its scale is
/// what the clients draw): told to them, never saved, removed by the command until the slot
/// changes. Before: such a modifier was ignored.
#[test]
fn a_worn_item_changes_the_scale_of_a_mob() {
    let (mut p, _dir) = new_world("m20-mob-worn-scale");
    let id = put(&mut p, Kind::Zombie, 4.5, 0.5);
    p.s.view = 8;
    p.s.sent.insert((0, 0));
    ticks(&mut p, 2);
    let zombie = "@e[type=minecraft:zombie,limit=1]";
    let scale = |op: &str| format!("attribute {zombie} minecraft:scale {op}");
    let wear = |item: &str| format!("item replace entity {zombie} armor.head with {item}");
    let one = |mods: &[&str]| (1.0, mods.iter().map(|m| (*m).to_owned()).collect::<Vec<_>>());
    let sent = told(&mut p, id, "minecraft:scale", |p| {
        result(p, &wear(TALL_HAT));
        ticks(p, 1);
    });
    assert_eq!(sent, [one(&["t:tall"])]);
    assert_eq!(result(&mut p, &scale("get 10")), 20);
    assert_eq!(result(&mut p, &scale("modifier value get t:tall 10")), 10);
    result(&mut p, &scale("modifier add t:b 1 add_value"));
    let saved = p.s.mob_ref(id).expect("zombie").attrs.save();
    let entry = crate::attrs::saved_entry(&saved, "minecraft:scale");
    assert_eq!(entry, Some((Some(1.0), vec![("t:b".to_owned(), 1.0, 0)])), "the hat's modifier was saved");
    result(&mut p, &scale("modifier remove t:b"));
    result(&mut p, &scale("modifier remove t:tall"));
    ticks(&mut p, 2);
    assert_eq!(result(&mut p, &scale("get 10")), 10, "taken away while the hat stays");
    result(&mut p, &wear("minecraft:air"));
    ticks(&mut p, 1);
    result(&mut p, &wear(TALL_HAT));
    ticks(&mut p, 1);
    assert_eq!(result(&mut p, &scale("get 10")), 20, "worn again");
    let sent = told(&mut p, id, "minecraft:scale", |p| {
        result(p, &wear("minecraft:air"));
        ticks(p, 1);
    });
    assert_eq!(sent, [one(&[])], "back to its size");
}

/// `modifier remove` on what an armor stand or a mannequin wears: gone until the slot changes; and
/// the clients are told the attributes a worn item or `/data` changes. Before: the command did not
/// find the modifier, and the clients were told at the next pairing only.
#[test]
fn equipment_modifiers_of_a_living_decoration() {
    let (mut p, _dir) = new_world("m20-deco-modifiers");
    for kind in ["armor_stand", "mannequin"] {
        let one = format!("@e[type=minecraft:{kind},limit=1]");
        let chest = |item: &str| format!("item replace entity {one} armor.chest with minecraft:{item}");
        let armor = |op: &str| format!("attribute {one} minecraft:armor {op}");
        result(&mut p, &format!("summon minecraft:{kind} 4.5 -60 4.5"));
        ticks(&mut p, 2);
        let id = id_of(&mut p, &one);
        let plate = "minecraft:armor.chestplate";
        let sent = told(&mut p, id, "minecraft:armor", |p| run(p, &chest("iron_chestplate")));
        assert_eq!(sent, [(0.0, vec![plate.to_owned()])], "{kind}");
        assert_eq!(result(&mut p, &armor("get")), 6);
        let remove = armor(&format!("modifier remove {plate}"));
        let sent = told(&mut p, id, "minecraft:armor", |p| run(p, &remove));
        assert_eq!(sent, [(0.0, vec![])], "{kind}");
        refused(&mut p, &remove, "commands.attribute.failed.no_modifier");
        ticks(&mut p, 2);
        assert_eq!(result(&mut p, &armor("get")), 0, "{kind}: removed as long as the slot does not change");
        result(&mut p, &chest("air"));
        result(&mut p, &chest("iron_chestplate"));
        ticks(&mut p, 1);
        assert_eq!(result(&mut p, &armor("get")), 0, "{kind}: the same stack at the tick that looks");
        result(&mut p, &chest("air"));
        ticks(&mut p, 1);
        result(&mut p, &chest("iron_chestplate"));
        ticks(&mut p, 1);
        assert_eq!(result(&mut p, &armor("get")), 6, "{kind}: worn again");
        // A stack changed in place gives it back too, and the clients know.
        run(&mut p, &remove);
        let sent = told(&mut p, id, "minecraft:armor", |p| {
            run(p, &chest("iron_chestplate[damage=3]"));
            ticks(p, 1);
        });
        assert_eq!(sent.last(), Some(&(0.0, vec![plate.to_owned()])), "{kind}: a damaged one");
        let data = format!("data merge entity {one} {{attributes:[{{id:\"minecraft:scale\",base:2.0d}}]}}");
        let sent = told(&mut p, id, "minecraft:scale", |p| run(p, &data));
        assert_eq!(sent, [(2.0, vec![])], "{kind}: the clients keep its old size");
    }
}

/// A chestplate put on an armor stand by hand changes its armor for the clients at once. Before:
/// at the next pairing only.
#[test]
fn an_armor_stand_dressed_by_hand_tells_its_attributes() {
    let (mut p, _dir) = new_world("m20-dressed-stand");
    let [x, y, z] = p.s.pos;
    result(&mut p, &format!("summon minecraft:armor_stand {} {y} {z}", x + 1.0));
    let id = id_of(&mut p, "@e[type=minecraft:armor_stand,limit=1]");
    let hand = 36 + p.s.held as usize;
    p.s.slots[hand] = Some(stack("iron_chestplate", 1));
    let sent = told(&mut p, id, "minecraft:armor", |p| assert!(p.s.deco_interact(id, 0, [0.0; 3], false)));
    assert_eq!(sent, [(0.0, vec!["minecraft:armor.chestplate".to_owned()])]);
}

/// The player's speed holds the modifier of its sprint: told with any other change (a speed effect
/// received while sprinting replaces every modifier the client has), removed by the command until
/// the next sprint. Before: the client lost its sprint bonus with the first effect.
#[test]
fn the_sprint_is_part_of_the_players_speed() {
    let (mut p, _dir) = new_world("m20-sprint");
    let speed = |op: &str| format!("attribute @s minecraft:movement_speed {op}");
    let start_sprint = |p: &mut Probe| {
        let mut packet = Vec::new();
        for v in [p.s.peer.ids().player_command, p.s.player_id, 1, 0] {
            rc_proto::varint::write_varint(&mut packet, v);
        }
        assert!(p.s.life_packet(&packet), "command of the player ignored");
    };
    p.s.sync_attributes();
    let me = p.s.player_id;
    let sent = told(&mut p, me, "minecraft:movement_speed", |p| {
        start_sprint(p);
        ticks(p, 1);
        p.s.add_effect(crate::effects::Inst::new("minecraft:speed", 600, 0));
        ticks(p, 1);
    });
    let (sprint, effect) = ("minecraft:sprinting".to_owned(), "minecraft:effect.speed".to_owned());
    let base = f64::from(0.1f32);
    assert_eq!(sent, [(base, vec![sprint.clone()]), (base, vec![sprint.clone(), effect.clone()])]);
    assert!(p.s.remove_effect("minecraft:speed"));
    assert_eq!(result(&mut p, &speed("get 1000")), 130);
    assert_eq!(result(&mut p, &speed("modifier value get minecraft:sprinting 10")), 3);
    result(&mut p, &speed("modifier remove minecraft:sprinting"));
    ticks(&mut p, 2);
    assert_eq!(result(&mut p, &speed("get 1000")), 100, "removed until the next sprint");
    start_sprint(&mut p);
    assert_eq!(result(&mut p, &speed("get 1000")), 130);
}

/// A sprinting hit ends the sprint on the server: the player's client is told by the sprint flag of
/// its own entity (its key starts the sprint again) along with its speed. Before: the flag never
/// left, and the client would have run on at the walking speed.
#[test]
fn the_client_is_told_the_end_of_its_sprint() {
    let (mut p, _dir) = new_world("m20-sprint-flag");
    let me = p.s.player_id;
    ticks(&mut p, 1);
    let mut flags = Vec::new();
    for sprinting in [true, false] {
        let _ = p.take_events();
        p.s.life.vit.sprinting = sprinting;
        ticks(&mut p, 2);
        let sent = p.take_events().into_iter().filter_map(|e| match e {
            Event::Entity(rc_client::EntityEvent::Data { id, values }) if id == me => Some(values),
            _ => None,
        });
        flags.extend(sent.flatten().filter(|v| v.0 == 0).map(|v| v.1));
    }
    assert_eq!(flags, [Meta::Byte(8), Meta::Byte(0)]);
}

/// A freezing player is slowed down in proportion while there is a block under its feet, like the
/// mobs. Before: the powder snow never slowed the player that had left it.
#[test]
fn freezing_slows_the_player_down() {
    let (mut p, _dir) = new_world("m20-freezing");
    p.s.game_mode = 0;
    let speed = "attribute @s minecraft:movement_speed get 100000";
    let me = p.s.player_id;
    p.s.sync_attributes();
    p.s.life.vit.ticks_frozen = 142;
    let sent = told(&mut p, me, "minecraft:movement_speed", |p| ticks(p, 1));
    assert_eq!(sent, [(f64::from(0.1f32), vec!["minecraft:powder_snow".to_owned()])]);
    assert_eq!(result(&mut p, speed), 5000, "frozen: 0.1 - 0.05");
    p.s.life.vit.ticks_frozen = 72;
    ticks(&mut p, 1);
    assert_eq!(result(&mut p, speed), 7500, "half frozen");
    p.s.pos[1] += 10.0;
    p.s.life.vit.ticks_frozen = 72;
    ticks(&mut p, 1);
    assert_eq!(result(&mut p, speed), 10000, "above the air");
    p.s.pos[1] -= 10.0;
    p.s.life.vit.ticks_frozen = 1;
    ticks(&mut p, 1);
    assert_eq!(result(&mut p, speed), 10000, "thawed");
    // A spectator thaws too, instead of keeping its frost until it leaves the mode.
    p.s.life.vit.ticks_frozen = 4;
    p.s.game_mode = 3;
    ticks(&mut p, 2);
    assert_eq!((p.s.life.vit.ticks_frozen, result(&mut p, speed)), (0, 10000), "spectator");
}

/// Back from death: the attributes keep their base, lose the modifiers a command gave them, the
/// health is the maximum they leave, and the new entity does not sprint. Before: the modifiers
/// stayed and the health was always 20.
#[test]
fn death_takes_the_modifiers_of_the_attributes() {
    let (mut p, _dir) = new_world("m20-respawn");
    let health = |op: &str| format!("attribute @s minecraft:max_health {op}");
    result(&mut p, &health("base set 30"));
    result(&mut p, &health("modifier add t:a 8 add_value"));
    assert_eq!(result(&mut p, &health("get")), 38);
    p.s.life.vit.sprinting = true;
    p.s.life.vit.dead = true;
    p.s.life.vit.health = 0.0;
    p.s.perform_respawn();
    assert_eq!((p.s.life.vit.health, p.s.life.vit.sprinting), (30.0, false));
    assert_eq!(result(&mut p, &health("get")), 30);
    refused(&mut p, &health("modifier remove t:a"), "commands.attribute.failed.no_modifier");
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
        let own = compound(&[("burn_time", Nbt::Int(burn_time)), ("speed_multiplier", Nbt::Float(1.0))]);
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
         components:{\"minecraft:brewing_fuel\":{uses:3,speed_multiplier:1}}}]}",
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

// ---- body armor and saddle of a player --------------------------------------------------------

/// A saddle whose modifier counts while it is worn as a saddle.
const TOUGH_SADDLE: &str = "minecraft:saddle[attribute_modifiers=[{type:\"minecraft:armor_toughness\",id:\"t:s\",\
    amount:3,operation:\"add_value\",slot:\"saddle\"}]]";

/// A player has the body and saddle slots of every living entity: only what goes there is taken, it
/// is read back, it counts in the attributes, the observers see it, the player's file keeps it,
/// `/clear` and a death take it. Before: "the target does not have that slot".
#[test]
fn a_player_wears_body_armor_and_a_saddle() {
    let (mut p, _dir) = new_world("m20-player-body");
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    p.s.view = 8;
    p.s.sent.insert((0, 0));
    p.s.lan_broadcast_players(); // paired: the changes follow
    let _ = p.take_events();
    let (body, saddle) = (crate::player::BODY_SLOT, crate::player::SADDLE_SLOT);
    for (who, name) in [(None, "@s"), (Some(0), "Guest")] {
        result(&mut p, &format!("item replace entity {name} armor.body with minecraft:wolf_armor"));
        result(&mut p, &format!("item replace entity {name} saddle with {TOUGH_SADDLE}"));
        for (slot, item) in [("armor.body", "stone"), ("armor.body", "saddle"), ("saddle", "wolf_armor")] {
            let wrong = operator(&mut p, &format!("item replace entity {name} {slot} with minecraft:{item}"));
            assert!(!wrong.0, "{name}: {item} taken in {slot}");
        }
        for (slot, item) in [("armor.body", "wolf_armor"), ("armor.*", "wolf_armor"), ("saddle", "saddle")] {
            let read = format!("execute if items entity {name} {slot} minecraft:{item}");
            assert_eq!(result(&mut p, &read), 1, "{name}: {item} in {slot}");
        }
        let (values, file, path) = p.s.as_player(who, |s| {
            s.equipment_tick();
            let values = ["armor", "armor_toughness"].map(|a| s.player_attribute(&format!("minecraft:{a}")));
            (values, s.player_nbt(), s.pdata.path.clone())
        });
        assert_eq!(values, [11.0, 3.0], "{name}: armor of the wolf armor, toughness of the saddle");

        std::fs::create_dir_all(path.parent().expect("folder")).expect("player folder");
        std::fs::write(&path, crate::nbtio::encode_root(&file)).expect("player file");
        let world = path.ancestors().nth(3).expect("world");
        let uuid = p.s.as_player(who, |s| s.uuid);
        let read = crate::player::PlayerData::read(world, uuid).expect("player read");
        let worn = [body, saddle].map(|i| read.slots[i].as_ref().map(|s| s.id.clone()));
        assert_eq!(worn, ["minecraft:wolf_armor", "minecraft:saddle"].map(|id| Some(id.to_owned())), "{name}: file");
    }
    result(&mut p, "item replace entity @s hotbar.0 from entity Guest armor.body");
    assert_eq!(p.s.slots[36], Some(stack("wolf_armor", 1)));

    p.s.lan_guests_tick();
    let guest = p.s.as_player(Some(0), |s| s.player_id);
    let shown = p.take_events().into_iter().find_map(|e| match e {
        Event::Entity(rc_client::EntityEvent::Equipment { id, slots }) if id == guest => Some(slots),
        _ => None,
    });
    let shown: Vec<_> = shown.expect("told to the host").into_iter().map(|(k, s)| (k, s.is_some())).collect();
    assert_eq!(shown, [(6, true), (7, true)]);

    assert_eq!(result(&mut p, "clear @s minecraft:saddle"), 1);
    assert!(p.s.slots[saddle].is_none() && p.s.slots[body].is_some());
    p.s.as_player(Some(0), |s| s.ent_kill(E::Player));
    let left = p.s.as_player(Some(0), |s| s.slots.iter().flatten().count());
    let dropped = |id: &str| p.s.life.drops.iter().filter(|d| d.stack.id == id).count();
    assert_eq!((left, dropped("minecraft:wolf_armor"), dropped("minecraft:saddle")), (0, 1, 1), "a death");
    p.s.lan_close();
}

/// An item equippable on the body is put there by a right click, and a glider worn there keeps the
/// player in flight; one on the head, where it does not go, does not. Before: the click did
/// nothing, the glider counted on the head and not on the body.
#[test]
fn a_glider_counts_where_it_goes() {
    let (mut p, _dir) = new_world("m20-body-glider");
    let goes_on = |slot: &str| compound(&[("slot", Nbt::String(slot.into()))]);
    let cape = with(stack("elytra", 1), "equippable", goes_on("body"));
    let hand = 36 + p.s.held as usize;
    p.s.slots[hand] = Some(cape.clone());
    assert!(p.s.w8c_use_item(0), "the click did nothing");
    assert_eq!((&p.s.slots[hand], &p.s.slots[crate::player::BODY_SLOT]), (&None, &Some(cape)));
    let flies = |p: &mut Probe| {
        (p.s.on_ground, p.s.flying, p.s.proj_player.fall_flying) = (false, false, true);
        p.s.fall_flying_tick();
        p.s.proj_player.fall_flying
    };
    assert!(flies(&mut p), "worn on the body");
    p.s.slots[crate::player::BODY_SLOT] = None;
    p.s.slots[5] = Some(stack("elytra", 1));
    assert!(!flies(&mut p), "worn on the head");
}

/// The Ender chest cuts a stack written by a command to the maximum of its item. Before: five
/// swords in one slot.
#[test]
fn the_ender_chest_cuts_the_stack() {
    let (mut p, _dir) = new_world("m20-ender-cap");
    let [slot] = p.s.entity_slot_range(E::Player, "enderchest.0")[..] else { panic!("one slot") };
    assert!(p.s.slot_set(slot, Some(stack("diamond_sword", 5))));
    assert_eq!(p.s.slot_get(slot), Some(stack("diamond_sword", 1)));
}

/// The entity predicate on slots reads every slot the commands know. Before: the other hand was
/// missing from `weapon.*`, and the bags, the mounts' chests, the saddle and the cursor from all.
#[test]
fn the_slots_predicate_reads_every_slot() {
    let (mut p, _dir) = new_world("m20-slots-predicate");
    put(&mut p, Kind::Villager, 4.5, 4.5);
    put(&mut p, Kind::Donkey, 7.5, 4.5);
    result(&mut p, "item replace entity @s weapon.offhand with minecraft:shield");
    result(&mut p, "item replace entity @s saddle with minecraft:saddle");
    result(&mut p, "item replace entity @s player.cursor with minecraft:apple");
    result(&mut p, "item replace entity @e[type=minecraft:villager] mob.inventory.3 with minecraft:bread");
    result(&mut p, "item replace entity @e[type=minecraft:donkey] horse.chest with minecraft:chest");
    result(&mut p, "item replace entity @e[type=minecraft:donkey] horse.4 with minecraft:stone");
    let cases = [
        ("@s", "weapon.*", "shield"),
        ("@s", "saddle", "saddle"),
        ("@s", "player.cursor", "apple"),
        ("@e[type=minecraft:villager]", "mob.inventory.*", "bread"),
        ("@e[type=minecraft:donkey]", "horse.*", "stone"),
        ("@e[type=minecraft:donkey]", "horse.chest", "chest"),
    ];
    for (who, slots, item) in cases {
        let mut holds = |item: &str| {
            let test = format!("\"minecraft:slots\":{{\"{slots}\":{{items:\"minecraft:{item}\"}}}}");
            let predicate = format!("{{type:\"minecraft:entity_properties\",entity:\"this\",predicate:{{{test}}}}}");
            operator(&mut p, &format!("execute as {who} if predicate {predicate}")).0
        };
        assert!(holds(item), "{who} {slots}");
        assert!(!holds("dirt"), "{who} {slots}: dirt");
    }
}

/// A bag whose data lists more stacks than it has slots gathers them before it loses what does not
/// fit. Before: the list was cut first.
#[test]
fn an_overfull_bag_gathers_before_it_cuts() {
    let (mut p, _dir) = new_world("m20-overfull-bag");
    for (kind, name, size) in [(Kind::Pillager, "pillager", 5), (Kind::Piglin, "piglin", 8), (Kind::Villager, "villager", 8)] {
        let others = ["stone", "dirt", "apple", "stick", "sand", "clay", "flint"];
        let entry = |id: &str, count: i32| format!("{{id:\"minecraft:{id}\",count:{count}}}");
        let mut bag = vec![entry("bread", 40)];
        bag.extend(others[..size - 1].iter().map(|id| entry(id, 1)));
        bag.extend([entry("bread", 20), entry("gravel", 1)]);
        let inventory = bag.join(",");
        result(&mut p, &format!("summon minecraft:{name} 4.5 -60 4.5 {{NoAI:1b,Inventory:[{inventory}]}}"));
        let m = p.s.mobs.list.iter().find(|m| m.kind == kind).expect("summoned");
        let held: Vec<_> = (0..size + 3).map(|i| crate::mobs::gear::bag_get(m, i).cloned()).collect();
        assert_eq!((&held[0], &held[size - 1]), (&Some(stack("bread", 60)), &Some(stack(others[size - 2], 1))), "{name}");
        assert_eq!(held[size..], [None, None, None], "{name}: beyond its slots");
    }
}

/// The modifiers of the effects are found in a player's file whatever the form of their names.
/// Before: written without their namespace, they counted twice.
#[test]
fn saved_effect_modifiers_without_a_namespace() {
    let modifier = |id: &str| compound(&[("id", Nbt::String(id.into())), ("amount", Nbt::Double(0.2))]);
    let speed = compound(&[
        ("id", Nbt::String("movement_speed".into())),
        ("modifiers", Nbt::List(vec![modifier("effect.speed"), modifier("t:a")])),
    ]);
    let effect = compound(&[("id", Nbt::String("minecraft:speed".into())), ("duration", Nbt::Int(600))]);
    let mut file = compound(&[("attributes", Nbt::List(vec![speed])), ("active_effects", Nbt::List(vec![effect]))]);
    crate::effects::take_saved_modifiers(&mut file);
    let left = crate::nbtio::list(crate::nbtio::list(file.get("attributes"))[0].get("modifiers")).to_vec();
    assert_eq!(left, [modifier("t:a")]);
}

/// A worn item that hides its wearer from a species works in each of the eight equipment slots, the
/// body and the saddle of a player included, and only in the slot it is made for. Before: it had no
/// effect on the body nor as a saddle.
#[test]
fn an_item_hides_the_player_from_every_slot_it_goes_in() {
    let (mut p, _dir) = new_world("m20-visibility-slots");
    let zombie = crate::mobs::mob::Mob::new(Kind::Zombie, 98, 98, [4.5, -60.0, 0.5], 0.0, crate::mobs::jrand::JRand::new(3));
    let hides = compound(&[
        ("targeting_entity_types", Nbt::String("minecraft:zombie".into())),
        ("visibility", Nbt::Float(0.25)),
    ]);
    let made_for = |slot: &str| {
        let equippable = compound(&[("slot", Nbt::String(slot.into()))]);
        let components = compound(&[("minecraft:mob_visibility", hides.clone()), ("minecraft:equippable", equippable)]);
        Stack { components: Some(components), ..stack("stick", 1) }
    };
    for (k, name) in crate::mobs::mob::SLOT_NAMES.iter().enumerate() {
        let worn = crate::player::equipment_slot(p.s.held, k);
        let mut seen = |made: &str| {
            p.s.slots[worn] = Some(made_for(made));
            p.s.visibility(crate::mobs::mob::Ent::Player, &zombie)
        };
        assert_eq!(seen(name), 0.25, "{name}");
        assert_eq!(seen(if *name == "head" { "body" } else { "head" }), 1.0, "{name}: made for another slot");
        p.s.slots[worn] = None;
    }
    // The armor share of an invisible player: its four pieces of armor, nothing else.
    result(&mut p, "effect give @s minecraft:invisibility infinite");
    for (k, name) in crate::mobs::mob::SLOT_NAMES.iter().enumerate() {
        let worn = crate::player::equipment_slot(p.s.held, k);
        p.s.slots[worn] = Some(stack("stick", 1));
        let share = if (2..6).contains(&k) { 0.25f32 } else { 0.1 };
        let seen = p.s.visibility(crate::mobs::mob::Ent::Player, &zombie);
        assert_eq!(seen, 0.7 * f64::from(share), "{name}: invisible");
        p.s.slots[worn] = None;
    }
}

/// A map worn on the body or as a saddle is carried: its player stays on it and is sent it, and a
/// carved pumpkin worn there hides a guest from the host's map. Before: the bearer of the map was
/// dropped at every tick, nothing was sent, and the guest was shown.
#[test]
fn the_body_and_the_saddle_count_for_a_map() {
    let (mut p, _dir) = new_world("m20-map-slots");
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    let overworld = p.s.dim.name.clone();
    p.s.as_player(Some(0), |s| s.client_world = overworld);
    let worn = [("body", crate::player::BODY_SLOT), ("saddle", crate::player::SADDLE_SLOT)];
    let (host, host_name) = (p.s.uuid, p.s.name.clone());
    let shown = |p: &Probe, id: i32, who: &str| p.s.maps.maps[&id].decorations.iter().any(|(k, _)| k == who);
    let new_map = |p: &mut Probe| {
        let id = p.s.map_create(0.0, 0.0, 0, true, false);
        (id, with(stack("filled_map", 1), "map_id", Nbt::Int(id)))
    };
    for (name, slot) in worn {
        let (id, map) = new_map(&mut p);
        p.s.slots[slot] = Some(map);
        let _ = p.take_events();
        p.s.maps_tick();
        assert!(p.s.maps.maps[&id].holding.iter().any(|(who, _)| *who == host), "{name}: no longer a bearer");
        assert!(shown(&p, id, &host_name), "{name}: no marker");
        let sent = p.take_events().iter().any(|e| matches!(e, Event::MapData(m) if m.id == id));
        assert!(sent, "{name}: map not sent");
        p.s.slots[slot] = None;
    }
    for (name, slot) in worn {
        let (id, map) = new_map(&mut p);
        p.s.slots[36] = Some(map.clone());
        p.s.as_player(Some(0), |s| s.slots[36] = Some(map));
        for (hides, item) in [(false, "stone"), (true, "carved_pumpkin")] {
            p.s.as_player(Some(0), |s| {
                s.slots[slot] = Some(stack(item, 1));
                s.maps_tick();
            });
            p.s.maps_tick();
            assert_eq!(shown(&p, id, "Guest"), !hides, "{name}: {item}");
        }
        p.s.as_player(Some(0), |s| s.slots[slot] = None);
    }
    p.s.lan_close();
}

/// An item that breaks is announced for the slot it is worn in, the eight of them. Before: one worn
/// on the body or as a saddle passed for the item in the main hand.
#[test]
fn an_item_breaking_in_any_slot_is_announced_there() {
    let (mut p, _dir) = new_world("m20-break-events");
    p.s.game_mode = 0;
    let id = p.s.player_id;
    for held in [0, 4] {
        p.s.held = held;
        for (name, expected) in crate::mobs::mob::SLOT_NAMES.iter().zip([47, 48, 52, 51, 50, 49, 65, 68]) {
            let slot = crate::player::equipment_slot_named(held, name).expect("slot of a player");
            let worn = stack("wolf_armor", 1);
            let last = p.s.life.items.max_damage(&worn) - 1;
            p.s.slots[slot] = Some(with(worn, "damage", Nbt::Int(last)));
            let _ = p.take_events();
            p.s.hurt_item(slot, 1);
            assert_eq!(p.s.slots[slot], None, "{name}: not broken");
            let sent: Vec<i8> = p
                .take_events()
                .iter()
                .filter_map(|e| match e {
                    Event::Entity(rc_client::EntityEvent::Event { id: who, event }) if *who == id => Some(*event),
                    _ => None,
                })
                .collect();
            assert_eq!(sent, [expected], "{name}");
        }
    }
}

/// A bow and a crossbow find their arrow anywhere in the inventory, and take it there: hotbar, bag,
/// then feet, legs, chest, head, off hand, body and saddle. Before: an arrow worn in one of the four
/// armor slots, on the body or as a saddle was not found, and the weapon refused.
#[test]
fn a_weapon_finds_its_arrow_in_every_slot() {
    use crate::player::{BODY_SLOT, SADDLE_SLOT};
    let (mut p, _dir) = new_world("m20-ammo-slots");
    p.s.game_mode = 0;
    p.s.held = 0;
    // The off hand comes first (a held projectile), then the inventory in its order.
    let order = [45, 37, 44, 9, 35, 8, 7, 6, 5, BODY_SLOT, SADDLE_SLOT];
    let fire = |p: &mut Probe, weapon: &str| {
        p.s.slots[36] = Some(stack(weapon, 1));
        assert!(p.s.proj_use_item(0), "{weapon}: not handled");
        assert!(p.s.life.vit.using.is_some(), "{weapon}: refused");
        // Drawn for long enough: the bow is released, the crossbow loads by itself.
        p.s.life.vit.using = Some((0, crate::projectiles::weapons::USE_DURATION - 40));
        if weapon == "bow" {
            let _ = p.s.proj_release();
        } else {
            p.s.proj_use_tick();
            p.s.stop_using();
        }
    };
    for weapon in ["bow", "crossbow"] {
        for slot in order {
            p.s.slots.iter_mut().for_each(|s| *s = None);
            p.s.slots[slot] = Some(stack("arrow", 1));
            let before = p.s.proj.list.len();
            fire(&mut p, weapon);
            assert_eq!(p.s.slots[slot], None, "{weapon}: the arrow of slot {slot} was not taken");
            if weapon == "bow" {
                assert_eq!(p.s.proj.list.len(), before + 1, "slot {slot}: nothing shot");
            } else {
                let loaded = p.s.slots[36].as_ref().and_then(|s| crate::items::component(s, "minecraft:charged_projectiles"));
                assert_eq!(crate::nbtio::list(loaded).len(), 1, "slot {slot}: not loaded");
            }
        }
        // One arrow in every slot: they go in the game's order.
        p.s.slots.iter_mut().for_each(|s| *s = None);
        for slot in order {
            p.s.slots[slot] = Some(stack("arrow", 1));
        }
        for (i, slot) in order.into_iter().enumerate() {
            fire(&mut p, weapon);
            let left: Vec<usize> = order.into_iter().filter(|&s| p.s.slots[s].is_some()).collect();
            assert_eq!(left, order[i + 1..], "{weapon}: slot {slot} goes next");
        }
        p.s.slots[36] = Some(stack(weapon, 1));
        let _ = p.s.proj_use_item(0);
        assert!(p.s.life.vit.using.is_none(), "{weapon}: used without an arrow");
    }
}

/// The enchantments of what a player wears on the body or as a saddle act: those tied to where it
/// stands, and those of a guest when it is hit. Before: these two slots were left out.
#[test]
fn enchantments_act_on_the_body_and_the_saddle() {
    use crate::player::{BODY_SLOT, SADDLE_SLOT};
    use crate::tests_ecarts_m12_pack::{enchanted, world};
    let effects = serde_json::json!({"minecraft:location_changed": [{"effect": {
        "type": "minecraft:attribute", "id": "test:place", "attribute": "minecraft:armor",
        "amount": 3.0, "operation": "add_value"
    }}]});
    let mut p = world("m20-worn-slots", &[("place", effects)], &[]);
    let item = enchanted("minecraft:wolf_armor", "test:place", 1);
    let acting = |p: &Probe| p.s.life.attrs.mods.iter().filter(|m| m.id.starts_with("test:place")).count();
    for (name, slot) in [("body", BODY_SLOT), ("saddle", SADDLE_SLOT)] {
        p.s.slots[slot] = Some(item.clone());
        p.s.player_worn_tick();
        assert_eq!(acting(&p), 1, "{name}: no effect");
        p.s.slots[slot] = None;
        p.s.player_worn_tick();
        assert_eq!(acting(&p), 0, "{name}: effect kept");
    }
    let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [3.5, -60.0, 0.5]);
    let guest = p.s.as_player(Some(0), |s| {
        s.slots[BODY_SLOT] = Some(item.clone());
        s.slots[SADDLE_SLOT] = Some(item.clone());
        s.player_id
    });
    assert_eq!(p.s.other_enchanted_gear(E::OtherPlayer(guest)), [(6, item.clone()), (7, item)]);
    p.s.lan_close();
}
