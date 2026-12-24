//! What the comparison of recipes, stations, loot and fishing with the official game showed apart
//! (`tools/compare/scenes/items`); the counts and slots expected are those its records gave. Fresh
//! flat world; the 26.3 data cache and the client jar are required (absent: FAILURE).

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_proto_v777::play::SoundRef;

use crate::blocks::probe::Probe;
use crate::compare_probe::level_from;
use crate::items::{component, set_component, unset_component};
use crate::menus::mode;
use crate::mobs::jrand::JRand;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;
use crate::projectiles::{PKind, Proj};

const AT: [i32; 3] = [0, -60, 2];

/// The level's generator and the sequences of the loot tables started from `n`, as in the scenes.
fn seeded(p: &mut Probe, n: i32) {
    level_from(&mut p.s, n.into());
    p.s.life.seqs.clear(Some((n, false, true)));
}

fn stack(id: &str, count: i32, components: &[(&str, Nbt)]) -> Stack {
    let mut s = Stack { id: format!("minecraft:{id}"), count, components: None };
    for (name, value) in components {
        set_component(&mut s, &format!("minecraft:{name}"), value.clone());
    }
    s
}

/// The items on the ground, taken away.
fn ground(p: &mut Probe) -> Vec<Stack> {
    p.s.life.drops.drain(..).map(|d| d.stack).collect()
}

/// `ground`, as `name*count`.
fn fallen(p: &mut Probe) -> Vec<String> {
    ground(p).iter().map(|s| format!("{}*{}", s.id.trim_start_matches("minecraft:"), s.count)).collect()
}

fn experience(p: &mut Probe) -> i32 {
    p.s.life.orbs.drain(..).map(|o| o.value * o.count).sum()
}

/// An enlarged map has its new number as soon as it is taken, wherever the click leaves it: under
/// the cursor, then thrown. Before: the old map until the next tick, and for good once put in a
/// chest or thrown.
#[test]
fn an_enlarged_map_is_finished_by_the_click_that_takes_it() {
    let (mut p, _dir) = new_world("cp11-maps");
    run(&mut p, "setblock 0 -60 2 cartography_table");
    let old = p.s.map_create(0.0, 0.0, 0, true, false);
    let click = |p: &mut Probe, slot: i16, button: i8, how: i32| {
        let (window, state) = p.s.life.menu.as_ref().map(|m| (m.window, m.state)).expect("table");
        p.s.on_click(window, state, slot, button, how, Vec::new(), None);
    };
    for thrown in [false, true] {
        assert!(p.s.use_block(AT), "table opened");
        p.s.slots[36] = Some(stack("filled_map", 1, &[("map_id", Nbt::Int(old))]));
        p.s.slots[37] = Some(stack("paper", 1, &[]));
        // The first two slots of the hotbar, then the result.
        click(&mut p, 30, 0, mode::QUICK_MOVE);
        click(&mut p, 31, 0, mode::QUICK_MOVE);
        click(&mut p, 2, 0, if thrown { mode::THROW } else { mode::PICKUP });
        let taken = if thrown { ground(&mut p).pop() } else { p.s.life.cursor(true).and_then(Option::take) };
        let taken = taken.expect("map taken");
        let new = component(&taken, "minecraft:map_id").and_then(Nbt::as_i64).expect("number") as i32;
        assert_ne!(new, old, "thrown {thrown}: still the old map");
        assert_eq!(p.s.maps.maps.get(&new).map(|m| m.scale), Some(1), "thrown {thrown}: enlarged");
        assert_eq!(component(&taken, "minecraft:map_post_processing"), None);
        p.s.close_menu(false);
    }
}

/// The numbers of the maps of the player's slots, the last slot of the hotbar first, and their counts.
fn maps_held(p: &Probe) -> Vec<(i32, i32)> {
    let number = |s: &Stack| component(s, "minecraft:map_id").and_then(Nbt::as_i64).expect("number") as i32;
    let held = p.s.slots[9..45].iter().rev().flatten().filter(|s| s.id == "minecraft:filled_map");
    held.map(|s| (number(s), s.count)).collect()
}

/// A single quick move takes every map a pile gives, each finished before it is put away: one slot and
/// one new number for each. A crafting table loses a number after each map. Before: the maps piled
/// up while still to be finished, and the pile was given a single number.
#[test]
fn a_quick_move_finishes_each_map_of_a_pile() {
    let (mut p, _dir) = new_world("cp11-map-piles");
    let old = p.s.map_create(0.0, 0.0, 0, true, false);
    // With slot 9 alone free, the second map finds no room: finished all the same, it waits in the result.
    for (table, other, full) in [
        ("cartography_table", "paper", false),
        ("cartography_table", "glass_pane", false),
        ("cartography_table", "paper", true),
        ("crafting_table", "paper", false),
        ("crafting_table", "paper", true),
    ] {
        let what = format!("{table}, {other}, full {full}");
        run(&mut p, "setblock 0 -60 2 stone");
        run(&mut p, &format!("setblock 0 -60 2 {table}"));
        assert!(p.s.use_block(AT), "{what}: opened");
        p.s.slots[9..45].fill(full.then(|| stack("stone", 64, &[])));
        p.s.slots[9] = None;
        let last = p.s.maps.last_id.expect("a map drawn");
        let crafting = table == "crafting_table";
        let maps = stack("filled_map", 2, &[("map_id", Nbt::Int(old))]);
        let others = Some(stack(other, 2, &[]));
        let result = p
            .s
            .with_menu(true, |m, inv, env| {
                if crafting {
                    (1..10).for_each(|i| m.set(inv, i, others.clone()));
                    m.set(inv, 5, Some(maps));
                    m.update_result(env, inv);
                    0
                } else {
                    m.set(inv, 0, Some(maps));
                    m.set(inv, 1, others);
                    crate::stations::slots_changed(m, env, inv);
                    2
                }
            })
            .expect("menu");
        let click = |p: &mut Probe, how: i32| {
            let (window, state) = p.s.life.menu.as_ref().map(|m| (m.window, m.state)).expect("menu");
            p.s.on_click(window, state, result, 0, how, Vec::new(), None);
        };
        click(&mut p, mode::QUICK_MOVE);
        let second = last + if crafting { 3 } else { 2 };
        if full {
            assert_eq!(maps_held(&p), [(last + 1, 1)], "{what}");
            click(&mut p, mode::PICKUP);
            let taken = p.s.life.cursor(true).and_then(Option::take).expect("the second map");
            assert_eq!(component(&taken, "minecraft:map_id"), Some(&Nbt::Int(second)), "{what}");
            assert_eq!(p.s.maps.last_id, Some(second), "{what}: no other number");
        } else {
            assert_eq!(maps_held(&p), [(last + 1, 1), (second, 1)], "{what}");
            assert_eq!(p.s.maps.last_id, Some(second + i32::from(crafting)), "{what}: numbers used");
        }
        for id in [last + 1, second] {
            let m = p.s.maps.maps.get(&id).expect("map");
            assert_eq!((m.scale, m.locked), if other == "paper" { (1, false) } else { (0, true) }, "{what}");
        }
        assert_eq!(p.s.life.menu.as_ref().and_then(|m| m.get(&p.s.slots, if crafting { 5 } else { 0 })), None, "{what}");
        p.s.slots[9..45].fill(None);
        p.s.close_menu(false);
    }
}

/// Wear past the durability (a command, a pack, an older version) is read as worn out, no more, which
/// is what a repair adds to. Before: read as it is written.
#[test]
fn wear_past_the_durability_is_worn_out() {
    let (p, _dir) = new_world("cp11-wear");
    let items = &p.s.life.items;
    let worn = |by: i32| stack("golden_sword", 1, &[("damage", Nbt::Int(by))]);
    assert_eq!(items.damage(&worn(40)), 32);
    assert_eq!(items.damage(&worn(-3)), 0);
    assert_eq!(items.damage(&worn(20)), 20);
    assert_eq!(items.damage(&stack("golden_sword", 1, &[])), 0);
}

/// A treasure map with nothing to show takes no slot: the rest of the chest lies as if it had never
/// been drawn. Before: it was thrown away once the slots were shared out, and the others lay elsewhere.
#[test]
fn a_map_which_leads_nowhere_takes_no_slot() {
    let (mut p, _dir) = new_world("cp11-treasure");
    run(&mut p, "setblock 0 -60 2 chest{LootTable:\"minecraft:chests/shipwreck_map\",LootTableSeed:1L}");
    assert!(p.s.unpack_loot(AT, true));
    let Some(Nbt::List(items)) = p.s.block_entity(AT).and_then(|b| b.get("Items")).cloned() else { panic!("items") };
    let text =
        |e: &Nbt, k: &str| e.get(k).and_then(Nbt::as_str).unwrap_or("").trim_start_matches("minecraft:").to_owned();
    let number = |e: &Nbt, k: &str| e.get(k).and_then(Nbt::as_i64).unwrap_or(0);
    let mut held: Vec<_> = items.iter().map(|e| (number(e, "Slot"), text(e, "id"), number(e, "count"))).collect();
    held.sort();
    let expected = [(1, "feather", 1), (4, "paper", 2), (9, "paper", 1), (10, "feather", 1)].into_iter().chain([
        (12, "feather", 2),
        (22, "paper", 1),
        (23, "compass", 1),
    ]);
    assert_eq!(held, expected.map(|(slot, id, n)| (slot, id.to_owned(), n)).collect::<Vec<_>>());
}

/// What a barrel and a chest on rails hold is cut as in the game, which draws a spot for each empty slot
/// too, and goes through the slots of a cart twice. Before: other piles.
#[test]
fn scattered_contents_are_cut_like_the_game() {
    let (mut p, _dir) = new_world("cp11-scattered");
    for (n, piles, next) in
        [(1, vec![29, 12, 16, 6, 26, 11, 1], -626_851_445), (2, vec![17, 10, 23, 13, 27, 11], -1_858_723_896)]
    {
        run(
            &mut p,
            "setblock 0 -60 2 barrel{Items:[{Slot:1b,id:\"minecraft:dirt\",count:63},{Slot:26b,id:\"minecraft:dirt\",count:38}]}",
        );
        seeded(&mut p, n);
        assert!(p.s.player_destroy_block(AT));
        let expected: Vec<String> = piles.iter().map(|k| format!("dirt*{k}")).chain(["barrel*1".to_owned()]).collect();
        assert_eq!(fallen(&mut p), expected, "seed {n}");
        assert_eq!(p.s.life.rng.next_int(), next, "seed {n}: draws");
    }
    for (n, piles, next) in [(1, vec![10, 23, 28, 3], -342_389_666), (2, vec![27, 13, 24], -1_821_442_087)] {
        run(&mut p, "summon chest_minecart 2.5 -60 2.5 {Tags:[t],Items:[{Slot:2b,id:\"minecraft:dirt\",count:64}]}");
        seeded(&mut p, n);
        run(&mut p, "damage @e[tag=t,limit=1] 1000");
        let expected: Vec<String> =
            piles.iter().map(|k| format!("dirt*{k}")).chain(["chest_minecart*1".to_owned()]).collect();
        assert_eq!(fallen(&mut p), expected, "cart, seed {n}");
        assert_eq!(p.s.life.rng.next_int(), next, "cart, seed {n}: draws");
    }
}

/// A decorated pot which a command or a structure made without a face says so once picked up, as in the game: it
/// does not stack with one just crafted, which says nothing. Before: the same stack.
#[test]
fn a_pot_without_a_face_picked_up_says_it_has_no_sherd() {
    let (mut p, _dir) = new_world("cp11-pot");
    run(&mut p, "setblock 0 -60 2 decorated_pot");
    assert!(p.s.player_destroy_block(AT));
    let pots = ground(&mut p);
    assert_eq!(pots.len(), 1, "{pots:?}");
    assert_eq!(component(&pots[0], "minecraft:pot_decorations"), Some(&Nbt::Compound(Vec::new())));
}

/// A pot placed by hand has the faces of its item, four bricks when the stack says nothing: it comes
/// back as it was, by hand or picked in creative, stacks with a new one, and gives its bricks to a
/// pickaxe. One whose faces were taken off has none. Before: no face for a plain pot, whose item no
/// longer stacked and which gave no brick.
#[test]
fn a_pot_placed_by_hand_has_the_faces_of_its_item() {
    let (mut p, _dir) = new_world("cp11-pot-placed");
    let no_face = Nbt::Compound(Vec::new());
    let one = Nbt::Compound(vec![(
        "front".into(),
        Nbt::Compound(vec![("id".into(), Nbt::String("minecraft:angler_pottery_sherd".into()))]),
    )]);
    let cases = [
        ("plain", vec![], None, vec!["brick*1"; 4]),
        ("bare", vec![("pot_decorations", no_face.clone())], Some(no_face.clone()), vec![]),
        ("removed", vec![("!pot_decorations", no_face.clone())], Some(no_face), vec![]),
        ("one", vec![("pot_decorations", one.clone())], Some(one), vec!["angler_pottery_sherd*1"]),
    ];
    for (case, components, faces, broken) in cases {
        let mut pot = stack("decorated_pot", 1, &[]);
        for (name, value) in components {
            match name.strip_prefix('!') {
                Some(name) => unset_component(&mut pot, &format!("minecraft:{name}")),
                None => set_component(&mut pot, &format!("minecraft:{name}"), value),
            }
        }
        let place = |p: &mut Probe| {
            p.s.slots[36] = Some(pot.clone());
            p.s.on_use_item_on(0, [0, -61, 2], 1, [0.5, 1.0, 0.5], false, 1);
            assert_eq!(p.s.slots[36], None, "{case}: placed");
        };
        place(&mut p);
        p.s.game_mode = 1;
        p.s.pick_block(AT, false);
        let picked = p.s.slots[36].take().expect("picked");
        p.s.game_mode = 0;
        assert_eq!(component(&picked, "minecraft:pot_decorations"), faces.as_ref(), "{case}: picked");
        assert!(p.s.player_destroy_block(AT));
        assert_eq!(ground(&mut p), [picked], "{case}: by hand");
        place(&mut p);
        p.s.slots[36] = Some(stack("iron_pickaxe", 1, &[]));
        assert!(p.s.player_destroy_block(AT));
        assert_eq!(fallen(&mut p), broken, "{case}: with a pickaxe");
    }
}

/// The loot of a block reads what its removal leaves in it: what fell on the ground is no longer there,
/// for a table of a pack which copies the contents. A shulker box, which scatters nothing, keeps them.
/// Before: every stack twice, on the ground and in the block given back.
#[test]
fn what_a_broken_block_scattered_is_not_in_its_loot() {
    let (mut p, _dir) = new_world("cp11-copied");
    let slots = |id: &str| format!("Items:[{{Slot:0b,id:\"minecraft:{id}\",count:1}}]");
    let sealed = "LootTable:\"test:sealed\"".to_owned();
    p.s.life.pack.insert_test_file(
        "test:loot_table/sealed",
        r#"{"pools":[{"rolls":1,"entries":[{"type":"minecraft:item","name":"minecraft:dirt"}]}]}"#,
    );
    for (block, held, scatters) in [
        ("chest", slots("dirt"), true),
        ("chest", sealed, true),
        ("barrel", slots("dirt"), true),
        ("hopper", slots("dirt"), true),
        ("furnace", slots("dirt"), true),
        ("brewing_stand", slots("dirt"), true),
        ("chiseled_bookshelf", slots("book"), true),
        ("decorated_pot", "item:{id:\"minecraft:dirt\",count:1}".to_owned(), true),
        ("shulker_box", slots("dirt"), false),
    ] {
        let table = format!(
            r#"{{"pools":[{{"rolls":1,"entries":[{{"type":"minecraft:item","name":"minecraft:{block}","modifier":
                {{"type":"minecraft:copy_components","source":"block_entity",
                  "include":["minecraft:container","minecraft:container_loot"]}}}}]}}]}}"#
        );
        p.s.life.pack.insert_test_file(&format!("loot_table/blocks/{block}"), &table);
        p.s.slots[36] = Some(stack("netherite_pickaxe", 1, &[]));
        run(&mut p, &format!("setblock 0 -60 2 {block}{{{held}}}"));
        assert!(p.s.player_destroy_block(AT));
        let on_ground = ground(&mut p);
        let given = on_ground.iter().find(|s| s.id.ends_with(block)).unwrap_or_else(|| panic!("{block}: {on_ground:?}"));
        assert_eq!(on_ground.len(), 1 + usize::from(scatters), "{block} {held}: {on_ground:?}");
        assert_eq!(component(given, "minecraft:container").is_none(), scatters, "{block} {held}: {given:?}");
        assert_eq!(component(given, "minecraft:container_loot"), None, "{block} {held}: {given:?}");
    }
}

/// A crafter whose loot is still sealed scatters nothing once broken. Before: its loot.
#[test]
fn a_sealed_crafter_scatters_nothing() {
    let (mut p, _dir) = new_world("cp11-crafter");
    run(&mut p, "setblock 0 -60 2 crafter{LootTable:\"minecraft:chests/igloo_chest\",LootTableSeed:5L}");
    assert!(p.s.player_destroy_block(AT));
    assert_eq!(fallen(&mut p), ["crafter*1"]);
}

/// A furnace or a brewing stand its chunk has not woken yet (saved so by the generator, at the edge of
/// what is loaded) throws its contents too once destroyed, and the furnace its experience. Before:
/// nothing but the block.
#[test]
fn a_station_not_woken_yet_scatters_its_contents() {
    let (mut p, _dir) = new_world("cp11-asleep");
    let used = "RecipesUsed:{\"minecraft:iron_ingot_from_smelting_iron_ore\":10}";
    let items = |slot: i32| format!("Items:[{{Slot:{slot}b,id:\"minecraft:diamond\",count:1}}]");
    for (block, data, xp) in [
        ("furnace", format!("{},{used}", items(2)), 7),
        ("blast_furnace", items(2), 0),
        ("smoker", items(2), 0),
        ("brewing_stand", items(4), 0),
    ] {
        for asleep in [false, true] {
            run(&mut p, &format!("setblock 0 -60 2 {block}{{{data}}}"));
            if asleep {
                p.s.life.furnaces.remove(&AT);
                p.s.life.brewers.remove(&AT);
            }
            run(&mut p, "setblock 0 -60 2 air destroy");
            let mut given = fallen(&mut p);
            given.sort();
            let mut expected = [format!("{block}*1"), "diamond*1".to_owned()];
            expected.sort();
            assert_eq!((given, experience(&mut p)), (expected.to_vec(), xp), "{block}, asleep {asleep}");
        }
    }
}

/// A furnace gives the experience of each recipe it cooked apart: 10 steaks and 10 pork chops are worth
/// 3.5 each, so 3 or 4 points twice, in orbs of 3 and 1. Before: always 7 once broken, nothing drawn, and
/// one orb of 7; a recipe written without its namespace gave nothing.
#[test]
fn a_furnace_draws_the_experience_of_each_recipe_apart() {
    let (mut p, _dir) = new_world("cp11-cooked");
    let items = "Items:[{Slot:2b,id:\"minecraft:dirt\",count:1}]";
    for (way, chop) in [
        ("broken", "\"minecraft:cooked_porkchop\""),
        ("asleep", "\"minecraft:cooked_porkchop\""),
        ("taken", "\"minecraft:cooked_porkchop\""),
        ("taken", "cooked_porkchop"),
    ] {
        let furnace = format!("furnace{{{items},RecipesUsed:{{\"minecraft:cooked_beef\":10,{chop}:10}}}}");
        let mut totals = std::collections::BTreeSet::new();
        for seed in 1..=20 {
            run(&mut p, &format!("setblock 0 -60 2 {furnace}"));
            // Far apart: the first draws of neighbouring seeds are alike.
            seeded(&mut p, seed * 100_000_007);
            if way == "taken" {
                assert!(p.s.use_block(AT));
                let (window, state) = (p.s.current_window(), p.s.life.menu.as_ref().expect("menu").state);
                p.s.on_click(window, state, 2, 0, mode::QUICK_MOVE, Vec::new(), None);
                p.s.close_menu(false);
                p.s.life.furnaces.remove(&AT);
                run(&mut p, "setblock 0 -60 2 air");
            } else {
                if way == "asleep" {
                    p.s.life.furnaces.remove(&AT);
                }
                assert!(p.s.player_destroy_block(AT));
            }
            ground(&mut p);
            assert!(p.s.life.orbs.iter().all(|o| matches!(o.value, 1 | 3)), "{way} {chop}, seed {seed}");
            totals.insert(experience(&mut p));
        }
        assert_eq!(totals.into_iter().collect::<Vec<_>>(), [6, 7, 8], "{way} {chop}");
    }
}

/// The state an item gives its block (honey of a hive) is not kept again in the block's data. Before:
/// written under `components`, for good.
#[test]
fn the_state_of_an_item_is_not_kept_in_the_data_of_its_block() {
    let (mut p, _dir) = new_world("cp11-state");
    let honey = Nbt::Compound(vec![("honey_level".into(), Nbt::String("5".into()))]);
    p.s.slots[36] = Some(stack("beehive", 1, &[("block_state", honey)]));
    p.s.on_use_item_on(0, [0, -61, 2], 1, [0.5, 1.0, 0.5], false, 1);
    let hive = p.s.block_entity(AT).expect("hive");
    assert_eq!(hive.get("components"), None);
}

/// A brewing stand just placed counts no total time nor fuel; one whose data say nothing of them has
/// those of a brew. Before: always these.
#[test]
fn a_new_brewing_stand_has_no_total() {
    let (mut p, _dir) = new_world("cp11-brewer");
    for (data, totals) in [("", [0, 0]), ("{Fuel:0b}", [400, 20])] {
        run(&mut p, "setblock 0 -60 2 stone");
        run(&mut p, &format!("setblock 0 -60 2 brewing_stand{data}"));
        let brewer = &p.s.life.brewers[&AT];
        assert_eq!([brewer.total_brew, brewer.total_fuel], totals, "{data}");
    }
}

/// In the world of every state nothing can be broken: a hive stays and gives nothing, like any other
/// block. Before: it gave its loot and stayed.
#[test]
fn a_hive_which_cannot_go_gives_nothing() {
    let (mut p, _dir) = new_world("cp11-hive");
    run(&mut p, "setblock 0 -60 2 beehive");
    for (fixed, given) in [(true, vec![]), (false, vec!["beehive*1"])] {
        p.s.debug_world = fixed;
        p.s.player_destroy_block(AT);
        assert_eq!(fallen(&mut p), given, "fixed {fixed}");
        p.s.debug_world = false;
    }
}

/// The experience of a creaking heart is drawn before its resin. Before: after it, another amount.
#[test]
fn a_creaking_heart_gives_its_experience_first() {
    let (mut p, _dir) = new_world("cp11-heart");
    for (n, resin, xp) in [(1, 2, 20), (2, 3, 23)] {
        seeded(&mut p, n);
        run(&mut p, "setblock 0 -60 2 creaking_heart[natural=true] strict");
        assert!(p.s.player_destroy_block(AT));
        assert_eq!((fallen(&mut p), experience(&mut p)), (vec![format!("resin_clump*{resin}")], xp), "seed {n}");
    }
}

/// A count a table draws below zero is nothing, to which Looting adds. Before: Looting first made up
/// for what was missing, and a magma cube gave less cream.
#[test]
fn looting_adds_to_nothing_not_to_less() {
    let (mut p, _dir) = new_world("cp11-looting");
    p.s.slots[36] = Some(stack(
        "diamond_sword",
        1,
        &[("enchantments", Nbt::Compound(vec![("minecraft:looting".into(), Nbt::Int(3))]))],
    ));
    seeded(&mut p, 2);
    run(&mut p, "summon magma_cube 2.5 -60 2.5 {Tags:[t],Size:3}");
    run(&mut p, "damage @e[tag=t,limit=1] 1000 player_attack by @p");
    assert_eq!(fallen(&mut p), ["magma_cream*1"]);
}

/// `spawn_mobs` off, no monster comes with another creature: a strider has no rider. Before: the
/// rule was only read where creatures appear by themselves.
#[test]
fn no_rider_comes_when_mobs_do_not_spawn() {
    let (mut p, _dir) = new_world("cp11-rider");
    run(&mut p, "difficulty hard");
    let riders = |p: &mut Probe| {
        p.s.mobs.rng = JRand::new(5);
        let before = p.s.next_entity;
        for _ in 0..200 {
            run(p, "summon strider 2.5 -60 2.5");
        }
        p.s.mobs.list.iter().filter(|m| m.id > before && m.kind == Kind::ZombifiedPiglin).count()
    };
    assert!(riders(&mut p) > 0, "no rider with the rule on: the test shows nothing");
    run(&mut p, "gamerule spawn_mobs false");
    assert_eq!(riders(&mut p), 0);
}

/// Both rules let monsters come: the creaking of a heart, at night, waits for them. Before: the heart
/// did not read `spawn_mobs`.
#[test]
fn no_creaking_comes_when_mobs_do_not_spawn() {
    let (mut p, _dir) = new_world("cp11-creaking");
    seeded(&mut p, 1);
    run(&mut p, "time set midnight");
    run(&mut p, "gamerule spawn_mobs false");
    run(&mut p, "fill 4 -60 4 4 -58 4 pale_oak_log[axis=y]");
    run(&mut p, "setblock 4 -59 4 creaking_heart[axis=y,natural=true]");
    let comes = |p: &mut Probe| {
        (0..300).any(|_| {
            p.s.game_tick();
            p.s.tick += 1;
            p.s.mobs.list.iter().any(|m| m.kind == Kind::Creaking)
        })
    };
    assert!(!comes(&mut p), "rule off");
    run(&mut p, "gamerule spawn_mobs true");
    assert!(comes(&mut p), "no creaking with the rule on: the test shows nothing");
}

/// The same for the endermite of a thrown pearl. Before: the pearl did not read `spawn_mobs`.
#[test]
fn no_endermite_comes_when_mobs_do_not_spawn() {
    let (mut p, _dir) = new_world("cp11-pearl");
    let mut endermites = |rule: bool| {
        run(&mut p, &format!("gamerule spawn_mobs {rule}"));
        for seed in 0..100 {
            let id = p.s.proj_new_id();
            let mut pearl = Proj::new(PKind::EnderPearl, id, [2.5, -59.9, 2.5], stack("ender_pearl", 1, &[]));
            pearl.owner = Some(p.s.uuid);
            pearl.vel = [0.0, -0.5, 0.0];
            pearl.rng = JRand::new(seed * 7919);
            p.s.proj_add(pearl);
            p.s.life.vit.health = 20.0;
            for _ in 0..3 {
                p.s.game_tick();
                p.s.tick += 1;
            }
            assert!(p.s.proj.list.is_empty(), "the pearl has landed");
        }
        p.s.mobs.list.iter().filter(|m| m.kind == Kind::Endermite).count()
    };
    assert_eq!(endermites(false), 0);
    assert!(endermites(true) > 0, "no endermite with the rule on: the test shows nothing");
}

/// The ways of writing a variant: its namespace is `minecraft` when none is written, or an empty one.
const COLD_AND_WARM: [(&str, &str); 7] = [
    ("variant:\"minecraft:cold\"", "cold"),
    ("variant:\"minecraft:warm\"", "warm"),
    ("variant:cold", "cold"),
    ("variant:\"warm\"", "warm"),
    ("variant:\":cold\"", "cold"),
    ("variant:\"other:cold\"", "temperate"),
    ("", "temperate"),
];

/// The variants of the last two of `kind` which came, in their order.
fn last_two(p: &Probe, kind: Kind) -> [i32; 2] {
    let mut last = p.s.mobs.list.iter().filter(|m| m.kind == kind).map(|m| (m.id, m.variant)).collect::<Vec<_>>();
    last.sort_unstable();
    let last = &last[last.len() - 2..];
    [last[0].1, last[1].1]
}

/// A frog summoned with a variant, or given one by `/data merge`, shows it, and what it kills gives its
/// froglight, a frog without a variant included; an unknown variant changes nothing. Before: all were
/// shown temperate, one without a variant gave nothing, and a name without its namespace was unknown.
#[test]
fn a_summoned_frog_has_its_variant() {
    let (mut p, _dir) = new_world("cp11-frog");
    let known = p.s.regs.entries("minecraft:frog_variant").to_vec();
    for (n, (tag, variant)) in COLD_AND_WARM.into_iter().enumerate() {
        let light = match variant {
            "cold" => "verdant",
            "warm" => "pearlescent",
            _ => "ochre",
        };
        run(&mut p, &format!("summon frog 4.5 -60 2.5 {{Tags:[f{n}],NoAI:1b,{tag}}}"));
        run(&mut p, &format!("summon frog 4.5 -60 2.5 {{Tags:[g{n}],NoAI:1b}}"));
        if !tag.is_empty() {
            run(&mut p, &format!("data merge entity @e[tag=g{n},limit=1] {{{tag}}}"));
        }
        let shown = last_two(&p, Kind::Frog);
        for (way, frog, shown) in [("summon", "f", shown[0]), ("merge", "g", shown[1])] {
            let tagged = format!("{frog}{n}");
            run(&mut p, &format!("summon magma_cube 2.5 -60 2.5 {{Tags:[t{tagged}],Size:0}}"));
            assert_eq!(known[shown as usize], format!("minecraft:{variant}"), "{way} {tag}");
            run(&mut p, &format!("damage @e[tag=t{tagged},limit=1] 1000 mob_attack by @e[tag={tagged},limit=1]"));
            assert_eq!(fallen(&mut p), [format!("{light}_froglight*1")], "{way} {tag}");
        }
    }
}

/// The same for a zombie nautilus, which has no cold variant. Before: always temperate when summoned,
/// and a name without its namespace was unknown.
#[test]
fn a_summoned_zombie_nautilus_has_its_variant() {
    let (mut p, _dir) = new_world("cp11-nautilus");
    let known = p.s.regs.entries("minecraft:zombie_nautilus_variant").to_vec();
    for (n, (tag, variant)) in COLD_AND_WARM.into_iter().enumerate() {
        let variant = if variant == "warm" { "warm" } else { "temperate" };
        run(&mut p, &format!("summon zombie_nautilus 4.5 -60 2.5 {{NoAI:1b,{tag}}}"));
        run(&mut p, &format!("summon zombie_nautilus 4.5 -60 2.5 {{Tags:[g{n}],NoAI:1b}}"));
        if variant == "warm" {
            run(&mut p, &format!("data merge entity @e[tag=g{n},limit=1] {{{tag}}}"));
        }
        let shown = last_two(&p, Kind::ZombieNautilus).map(|v| known[v as usize].trim_start_matches("minecraft:"));
        assert_eq!(shown, [variant; 2], "{tag}");
    }
}

/// An item and a projectile thrown into the water splash once: the sound, and the event a sculk sensor
/// hears, with the volume of what splashes (ambient for an item, hostile for a shulker's bullet, neutral
/// for the others). One which appears in it does not, nor an orb, which splashes in no case. Before: silent.
#[test]
fn what_is_thrown_into_the_water_splashes() {
    let (mut p, _dir) = new_world("cp11-splash");
    run(&mut p, "fill -1 -63 3 3 -61 7 water");
    let splashes = |p: &mut Probe, what: &str| {
        p.s.mobs.rec.vib.log.clear();
        run(p, what);
        let mut events = Vec::new();
        for _ in 0..40 {
            p.s.game_tick();
            p.s.tick += 1;
            events.extend(p.take_events());
        }
        let heard = p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:splash").count();
        let id = p.s.sound_id("minecraft:entity.generic.splash").expect("known sound");
        let made = events.iter().filter_map(|e| match e {
            Event::Sound(s) if s.sound == SoundRef::Id(id) => Some(s.category),
            _ => None,
        });
        let made = (made.collect::<Vec<_>>(), heard);
        ground(p);
        made
    };
    assert_eq!(splashes(&mut p, "summon item 1.5 -59.5 5.5 {Item:{id:\"minecraft:stone\",count:1}}"), (vec![8], 1), "item");
    assert_eq!(
        splashes(&mut p, "summon item 1.5 -61.5 5.5 {Item:{id:\"minecraft:stone\",count:1}}"),
        (vec![], 0),
        "item in it"
    );
    assert_eq!(splashes(&mut p, "summon arrow 1.5 -59 5.5"), (vec![6], 1), "arrow");
    assert_eq!(splashes(&mut p, "summon snowball 1.5 -59 5.5 {Motion:[0.0,-0.2,0.0]}"), (vec![6], 1), "snowball");
    assert_eq!(
        splashes(&mut p, "summon shulker_bullet 1.5 -59 5.5 {Motion:[0.0,-0.2,0.0]}"),
        (vec![5], 1),
        "shulker's bullet"
    );
    assert_eq!(splashes(&mut p, "summon experience_orb 1.5 -59 5.5 {Value:1s}"), (vec![], 0), "orb");
    assert!(p.s.life.orbs.iter().any(|o| o.pos[1] < -60.0), "the orb went into the water");
}

/// An item the water reaches where it floats splashes there, not where its movement then takes it.
#[test]
fn an_item_the_water_reaches_splashes_where_it_was() {
    let (mut p, _dir) = new_world("cp11-flooded");
    run(&mut p, "summon item 1.2 -59.5 5.5 {Item:{id:\"minecraft:stone\",count:1},NoGravity:1b,Motion:[0.2,0.0,0.0]}");
    p.s.game_tick();
    let before = p.s.life.drops[0].pos;
    run(&mut p, "setblock 1 -60 5 water");
    p.take_events();
    p.s.game_tick();
    assert_ne!(p.s.life.drops[0].pos, before, "it moves");
    let id = p.s.sound_id("minecraft:entity.generic.splash").expect("known sound");
    let at = p.take_events().into_iter().find_map(|e| match e {
        Event::Sound(s) if s.sound == SoundRef::Id(id) => s.pos,
        _ => None,
    });
    assert_eq!(at, Some(before));
}

/// Unbreaking is drawn before the pitch of the reeling-in. Before: after it, another draw spared the rod.
#[test]
fn a_rod_wears_before_it_sounds() {
    let (mut p, _dir) = new_world("cp11-rod");
    let rod =
        stack("fishing_rod", 1, &[("enchantments", Nbt::Compound(vec![("minecraft:unbreaking".into(), Nbt::Int(3))]))]);
    let mut told = 0;
    for n in 1..=40 {
        p.s.slots[36] = Some(rod.clone());
        assert!(p.s.fishing_rod_use(0));
        p.s.own_hook_mut().expect("bobber").p.on_ground = true; // reeled in from the ground: 2 of wear
        level_from(&mut p.s, n);
        let mut same = JRand::new(n);
        let expected = (0..2).filter(|_| same.next_float() >= 0.75).count() as i32;
        let late = {
            let mut after = JRand::new(n);
            after.next_float();
            (0..2).filter(|_| after.next_float() >= 0.75).count() as i32
        };
        told += i32::from(expected != late);
        assert!(p.s.fishing_rod_use(0));
        assert_eq!(p.s.life.items.damage(p.s.slots[36].as_ref().expect("rod")), expected, "seed {n}");
    }
    assert!(told > 0, "no seed tells the two orders apart");
}
