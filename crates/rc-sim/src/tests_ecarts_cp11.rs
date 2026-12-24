//! What the comparison of recipes, stations, loot and fishing with the official game showed apart
//! (`tools/compare/scenes/items`); the counts and slots expected are those its records gave. Fresh
//! flat world; the 26.3 data cache and the client jar are required (absent: FAILURE).

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_proto_v777::play::SoundRef;

use crate::blocks::probe::Probe;
use crate::compare_probe::level_from;
use crate::items::{component, set_component};
use crate::menus::mode;
use crate::mobs::jrand::JRand;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};
use crate::player::Stack;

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

fn sounds(p: &Probe, events: &[Event], name: &str) -> usize {
    let id = p.s.sound_id(name).expect("known sound");
    events.iter().filter(|e| matches!(e, Event::Sound(s) if s.sound == SoundRef::Id(id))).count()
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

/// Wear past the durability (a command, a pack, an older version) counts as worn out, no more: two
/// such swords repaired together give what two broken ones give. Before: less, or nothing.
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

/// A plain decorated pot picked up says that it has no sherd, as in the game: it does not stack with one just
/// crafted, which says nothing. Before: the same stack.
#[test]
fn a_plain_pot_picked_up_says_it_has_no_sherd() {
    let (mut p, _dir) = new_world("cp11-pot");
    run(&mut p, "setblock 0 -60 2 decorated_pot");
    assert!(p.s.player_destroy_block(AT));
    let pots = ground(&mut p);
    assert_eq!(pots.len(), 1, "{pots:?}");
    assert_eq!(component(&pots[0], "minecraft:pot_decorations"), Some(&Nbt::Compound(Vec::new())));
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

/// A frog summoned with a variant shows it, and what it kills gives its froglight, a frog without a
/// variant included. Before: all were shown temperate, and one without a variant gave nothing.
#[test]
fn a_summoned_frog_has_its_variant() {
    let (mut p, _dir) = new_world("cp11-frog");
    let known = p.s.regs.entries("minecraft:frog_variant").to_vec();
    let cases = [
        (",variant:\"minecraft:cold\"", "cold", "verdant"),
        (",variant:\"minecraft:warm\"", "warm", "pearlescent"),
        ("", "temperate", "ochre"),
    ];
    for (n, (tag, variant, light)) in cases.into_iter().enumerate() {
        run(&mut p, &format!("summon frog 4.5 -60 2.5 {{Tags:[f{n}],NoAI:1b{tag}}}"));
        run(&mut p, &format!("summon magma_cube 2.5 -60 2.5 {{Tags:[t{n}],Size:0}}"));
        let frog = p.s.mobs.list.iter().rfind(|m| m.kind == Kind::Frog).expect("frog");
        assert_eq!(known[frog.variant as usize].trim_start_matches("minecraft:"), variant);
        run(&mut p, &format!("damage @e[tag=t{n},limit=1] 1000 mob_attack by @e[tag=f{n},limit=1]"));
        assert_eq!(fallen(&mut p), [format!("{light}_froglight*1")], "{variant}");
    }
}

/// An item and a projectile thrown into the water splash once: the sound, and the event a sculk sensor
/// hears. One which appears in it does not. Before: silent.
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
        let made = (sounds(p, &events, "minecraft:entity.generic.splash"), heard);
        ground(p);
        made
    };
    assert_eq!(splashes(&mut p, "summon item 1.5 -59.5 5.5 {Item:{id:\"minecraft:stone\",count:1}}"), (1, 1), "item");
    assert_eq!(
        splashes(&mut p, "summon item 1.5 -61.5 5.5 {Item:{id:\"minecraft:stone\",count:1}}"),
        (0, 0),
        "item in it"
    );
    assert_eq!(splashes(&mut p, "summon arrow 1.5 -59 5.5"), (1, 1), "arrow");
    assert_eq!(splashes(&mut p, "summon snowball 1.5 -59 5.5 {Motion:[0.0,-0.2,0.0]}"), (1, 1), "snowball");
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
