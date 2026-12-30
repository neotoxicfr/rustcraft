//! Blocks and block rules of 26.4.1: brittle ice under the feet of the living and beside blue ice,
//! icicles (placement, growth, melting, fall), ice crystals, and the rules it changed (mushrooms,
//! bone meal on a cut small dripleaf, a flow over a block, a wall under honey, fire in the way of a
//! spawn). Fresh flat world of `g6f01_tests`: the game's data and client jar are required.

use rc_client::Event;
use rc_data::PropKey;

use super::g6f01_tests::{W, Y, stack, world};
use super::{Dir, P};
use crate::mobs::nav::PathType;
use crate::mobs::species::Kind;

const ICICLE: &str = "minecraft:icicle";

fn age(w: &W, at: P) -> Option<i32> {
    let s = w.p.s.get(at);
    w.name(at).starts_with("minecraft:brittle_ice").then(|| w.p.s.view().get_int(s, PropKey::Age))
}

fn prop(w: &W, at: P, name: &str) -> String {
    let s = w.p.s.get(at);
    w.p.s.view().get_named(s, name).unwrap_or("?").to_owned()
}

fn level_events(evs: &[Event], kind: i32) -> Vec<P> {
    evs.iter()
        .filter_map(|e| match e {
            Event::LevelEvent { kind: k, pos, .. } if *k == kind => Some(*pos),
            _ => None,
        })
        .collect()
}

fn step(w: &mut W, at: P, who: &str) {
    let s = w.p.s.get(at);
    w.p.s.brittle_ice_step_on(at, s, who);
}

/// A step cracks brittle ice once every 24 ticks: its sound at each crack, its pieces at the first
/// one, "block changed" with the state it had; the fourth breaks it, without loot, and cracks the
/// brittle ice around it, not the frosted one.
#[test]
fn brittle_ice_cracks_at_each_step_then_breaks() {
    let mut w = world("brittle");
    let (at, beside, frosted) = ([5, Y, 5], [6, Y, 5], [5, Y, 6]);
    w.set(at, "minecraft:brittle_ice");
    w.set(beside, "minecraft:brittle_ice");
    let mut evs = w.events();
    evs.clear();
    for crack in 1..=3 {
        let before = w.p.s.get(at);
        w.p.s.mobs.rec.vib.log.clear();
        assert!(!w.p.s.step_on_block(at, false, Some(Kind::Pig)), "nothing burns the feet");
        assert_eq!(age(&w, at), Some(crack));
        let heard: Vec<_> = w.p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:block_change").collect();
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].3, Some(before), "the state it had");
        w.ticks(23, &mut evs);
        step(&mut w, at, "minecraft:pig");
        assert_eq!(age(&w, at), Some(crack), "cracked again within 24 ticks");
        w.ticks(1, &mut evs);
        assert_eq!(age(&w, at), Some(crack), "its own tick cracks nothing");
    }
    assert_eq!(w.sounds(&evs, "minecraft:block.brittle_ice.crack"), 3);
    assert_eq!(level_events(&evs, 2014), [at], "pieces at the first crack only");
    // Player: whatever they do, sneaking included.
    w.set(frosted, "minecraft:frosted_ice");
    let _ = w.events();
    w.p.s.step_on_block(at, true, None);
    assert_eq!(w.name(at), "minecraft:air", "broken, no water");
    let evs = w.events();
    assert_eq!(level_events(&evs, 2001), [at]);
    assert_eq!((age(&w, beside), w.name(frosted)), (Some(1), "minecraft:frosted_ice[age=0]".into()));
    assert!(w.p.s.life.drops.is_empty(), "no loot");
}

/// The living that spare brittle ice are those of the tag `does_not_break_brittle_ice`; without
/// `mob_griefing` only players crack it.
#[test]
fn brittle_ice_is_spared_by_a_tag_and_a_rule() {
    let mut w = world("brittle-tag");
    let at = [5, Y, 5];
    let cracks = |w: &mut W, who: &str| {
        w.set(at, "minecraft:air");
        w.set(at, "minecraft:brittle_ice");
        w.ticks(30, &mut Vec::new());
        step(w, at, who);
        age(w, at) == Some(1)
    };
    for spared in ["minecraft:stray", "minecraft:frostbite"] {
        assert!(!cracks(&mut w, spared), "{spared}");
    }
    for who in ["minecraft:skeleton", "minecraft:armor_stand", "minecraft:mannequin", "minecraft:player"] {
        assert!(cracks(&mut w, who), "{who}");
    }
    w.cmd("gamerule mob_griefing false");
    assert!(!cracks(&mut w, "minecraft:skeleton"), "a mob without the rule");
    assert!(cracks(&mut w, "minecraft:player"), "a player without the rule");
}

/// Water beside blue ice, source or not, freezes into brittle ice, without a sound; above or below
/// it, water stays. Before 26.4.1 it stayed everywhere.
#[test]
fn water_beside_blue_ice_becomes_brittle_ice() {
    let mut w = world("blue-ice");
    w.set([5, Y, 5], "minecraft:blue_ice");
    let _ = w.events();
    w.set([5, Y, 6], "minecraft:water");
    assert_eq!(w.name([5, Y, 6]), "minecraft:brittle_ice[age=0]");
    assert!(level_events(&w.events(), 1501).is_empty());
    w.set([5, Y + 1, 5], "minecraft:water");
    assert!(w.name([5, Y + 1, 5]).starts_with("minecraft:water"), "above the blue ice");
    // Water already there when the ice comes.
    w.set([10, Y, 10], "minecraft:water");
    w.set([11, Y, 10], "minecraft:blue_ice");
    assert_eq!(w.name([10, Y, 10]), "minecraft:brittle_ice[age=0]");
}

/// Fire holds on the last block of the world but one, not above the last one, where 26.3 used the
/// lighter for nothing.
#[test]
fn no_fire_above_the_world() {
    let mut w = world("fire-height");
    let (bottom, blocks) = w.p.s.dim.height.bottom_and_blocks();
    let top = bottom + blocks - 1;
    w.set([5, top - 1, 5], "minecraft:stone");
    assert!(w.p.s.fire_can_be_placed([5, top, 5], Dir::North), "last cell of the world");
    w.set([8, top, 8], "minecraft:stone");
    assert!(!w.p.s.fire_can_be_placed([8, top + 1, 8], Dir::North), "above the world");
}

/// What a liquid flows over breaks with its effect and its loot, for lava too, whose hiss comes
/// first. Before 26.4.1 lava burnt the loot and neither showed the break.
#[test]
fn a_flow_breaks_the_block_it_takes() {
    for (liquid, hiss) in [("water", 0), ("lava", 1)] {
        let mut w = world(&format!("flow-{liquid}"));
        // One way out only, taken by a torch.
        w.cmd(&format!("fill 4 {Y} 4 7 {Y} 6 minecraft:stone"));
        w.set([6, Y, 5], "minecraft:torch");
        w.set([5, Y, 5], "minecraft:air");
        let _ = w.events();
        w.set([5, Y, 5], &format!("minecraft:{liquid}"));
        let mut evs = Vec::new();
        w.ticks(31, &mut evs);
        let gone = [6, Y, 5];
        assert!(w.name(gone).starts_with(&format!("minecraft:{liquid}")), "{liquid}: {}", w.name(gone));
        assert_eq!(level_events(&evs, 2001), [gone], "{liquid}");
        assert_eq!(level_events(&evs, 1501).len(), hiss, "{liquid}");
        let torches = w.p.s.life.drops.iter().filter(|d| d.stack.id == "minecraft:torch").count();
        assert_eq!(torches, 1, "{liquid}: loot");
    }
}

/// An icicle placed against its support is `attached`, one under another icicle is not; two tips
/// facing each other never merge.
#[test]
fn icicle_placement() {
    let mut w = world("icicle-place");
    w.p.s.pos = [10.5, f64::from(Y), 12.5];
    let roof = [12, Y + 4, 12];
    w.set(roof, "minecraft:stone");
    w.hold(stack(ICICLE, 64));
    w.p.s.pitch = -40.0; // looking up
    w.click(roof, Dir::Down, [0.5, 0.0, 0.5]);
    let (a, b) = ([12, Y + 3, 12], [12, Y + 2, 12]);
    assert_eq!(w.name(a), "minecraft:icicle[attached=true,thickness=tip,vertical_direction=down,waterlogged=false]");
    w.click(a, Dir::Down, [0.5, 0.0, 0.5]);
    assert_eq!(w.name(b), "minecraft:icicle[attached=false,thickness=tip,vertical_direction=down,waterlogged=false]");
    assert_eq!(w.name(a), "minecraft:icicle[attached=true,thickness=frustum,vertical_direction=down,waterlogged=false]");
    let c = [12, Y, 12];
    w.click([12, Y - 1, 12], Dir::Up, [0.5, 1.0, 0.5]);
    assert_eq!(w.name(c), "minecraft:icicle[attached=true,thickness=tip,vertical_direction=up,waterlogged=false]");
}

/// Under packed ice, random ticks lengthen the icicle by its tip, down to five blocks, and never
/// raise one from the ground nor merge with the one that stands there; under another block, beside
/// a light or above magma it does not grow.
#[test]
fn icicle_grows_under_packed_ice() {
    let mut w = world("icicle-grow");
    let tip = format!("{ICICLE}[vertical_direction=down,thickness=tip]");
    let columns = [([2, 4], "packed_ice"), ([5, 4], "blue_ice"), ([8, 4], "packed_ice"), ([14, 14], "packed_ice")];
    for ([x, z], roof) in columns {
        w.set([x, Y + 8, z], &format!("minecraft:{roof}"));
        w.set([x, Y + 7, z], &tip);
    }
    // The third above an icicle standing two cells below, the last beside a light.
    w.set([8, Y + 4, 4], "minecraft:stone");
    w.set([8, Y + 5, 4], &format!("{ICICLE}[vertical_direction=up,thickness=tip]"));
    w.set([14, Y + 7, 15], "minecraft:glowstone");
    w.ticks(2, &mut Vec::new());
    for _ in 0..4_000 {
        for ([x, z], _) in columns {
            let top = [x, Y + 7, z];
            let s = w.p.s.get(top);
            w.p.s.random_tick(s, top);
        }
    }
    let length = |w: &W, [x, z]: [i32; 2]| {
        (0..8)
            .take_while(|&i| {
                let at = [x, Y + 7 - i, z];
                w.name(at).starts_with(ICICLE) && prop(w, at, "vertical_direction") == "down"
            })
            .count()
    };
    assert_eq!(columns.map(|(at, _)| length(&w, at)), [5, 1, 2, 1]);
    assert_eq!(w.name([2, Y, 4]), "minecraft:air", "nothing rises from the ground");
    assert_eq!((prop(&w, [8, Y + 6, 4], "thickness"), prop(&w, [8, Y + 5, 4], "thickness")), ("tip".into(), "tip".into()));
}

/// Beside a light or one or two cells above magma, the random tick of a hanging icicle makes it
/// fall from there, its first piece excepted; one that cannot fall breaks. It lands with its own
/// sound.
#[test]
fn icicle_melts_and_falls() {
    let mut w = world("icicle-melt");
    let hang = |w: &mut W, x: i32| {
        w.set([x, Y + 6, 4], "minecraft:packed_ice");
        w.set([x, Y + 5, 4], &format!("{ICICLE}[vertical_direction=down,thickness=frustum,attached=true]"));
        w.set([x, Y + 4, 4], &format!("{ICICLE}[vertical_direction=down,thickness=tip]"));
    };
    let tick = |w: &mut W, at: P| {
        let s = w.p.s.get(at);
        w.p.s.random_tick(s, at);
    };
    hang(&mut w, 2);
    tick(&mut w, [2, Y + 4, 4]);
    assert!(w.p.s.bs.entities.list.is_empty(), "falls in the cold");
    for (x, below) in [(4, 3), (6, 2)] {
        hang(&mut w, x);
        w.set([x, Y + below, 4], "minecraft:magma_block");
        tick(&mut w, [x, Y + 5, 4]);
        assert!(w.p.s.bs.entities.list.is_empty(), "its first piece falls");
        tick(&mut w, [x, Y + 4, 4]);
        if below == 2 {
            assert_eq!(w.p.s.bs.entities.list.len(), 1, "the piece above the magma falls");
            assert_eq!(w.name([x, Y + 4, 4]), "minecraft:air");
            assert!(w.name([x, Y + 5, 4]).starts_with(ICICLE), "the piece above it stays");
        } else {
            // A tip with something right under it cannot fall: broken.
            assert!(w.p.s.bs.entities.list.is_empty());
            assert_eq!(w.name([x, Y + 4, 4]), "minecraft:air");
        }
    }
    let mut evs = Vec::new();
    w.ticks(20, &mut evs);
    assert_eq!(level_events(&evs, 1055).len(), 1, "sound of its landing");
}

/// The ice crystal holds on the face clicked, whatever it is, and drops off when it goes.
#[test]
fn ice_crystal_hangs_on_a_face() {
    let mut w = world("ice-crystal");
    let wall = [5, Y + 1, 5];
    w.set(wall, "minecraft:stone");
    w.hold(stack("minecraft:ice_crystal", 4));
    for (face, at) in [(Dir::West, [4, Y + 1, 5]), (Dir::Up, [5, Y + 2, 5])] {
        w.click(wall, face, [0.5, 0.5, 0.5]);
        assert_eq!(w.name(at), format!("minecraft:ice_crystal[facing={},waterlogged=false]", face.name()));
    }
    w.set(wall, "minecraft:air");
    assert_eq!([w.name([4, Y + 1, 5]), w.name([5, Y + 2, 5])], ["minecraft:air", "minecraft:air"]);
}

/// A mushroom stays and is placed in the light; it only spreads in the dark, or on the ground that
/// lifts the rule. Before 26.4.1 light took it away.
#[test]
fn mushrooms_bear_the_light() {
    let mut w = world("mushroom");
    let at = [5, Y, 5];
    assert!(w.p.s.raw_brightness(at) >= 13, "a lit cell");
    w.hold(stack("minecraft:brown_mushroom", 4));
    w.click([5, Y - 1, 5], Dir::Up, [0.5, 1.0, 0.5]);
    assert_eq!(w.name(at), "minecraft:brown_mushroom");
    w.set([4, Y, 5], "minecraft:stone");
    assert_eq!(w.name(at), "minecraft:brown_mushroom", "a neighbour changes");
    let count = |w: &W| {
        (0..16 * 16 * 2)
            .filter(|i| w.name([i % 16, Y + i / 256, i / 16 % 16]) == "minecraft:brown_mushroom")
            .count()
    };
    for _ in 0..2_000 {
        let s = w.p.s.get(at);
        w.p.s.random_tick(s, at);
    }
    assert_eq!(count(&w), 1, "spreads in the light");
    w.cmd(&format!("fill 0 {} 0 15 {} 15 minecraft:mycelium", Y - 1, Y - 1));
    for _ in 0..2_000 {
        let s = w.p.s.get(at);
        w.p.s.random_tick(s, at);
    }
    assert!(count(&w) > 1, "does not spread on mycelium");
}

/// Bone meal does nothing to a small dripleaf cut in two by a command. Before 26.4.1 the half grew.
#[test]
fn half_a_small_dripleaf_takes_no_bone_meal() {
    let mut w = world("dripleaf");
    let at = [5, Y, 5];
    w.set([5, Y - 1, 5], "minecraft:clay");
    let half = w.p.s.state_with("minecraft:small_dripleaf", &[("half".into(), "lower".into())]).expect("state");
    w.p.s.set_block(at, half, 2 | 16);
    assert!(!w.p.s.small_dripleaf_bone_meal(half, at));
    assert_eq!(w.p.s.get(at), half);
    let upper = w.p.s.state_with("minecraft:small_dripleaf", &[("half".into(), "upper".into())]).expect("state");
    w.p.s.set_block([5, Y + 1, 5], upper, 2 | 16);
    assert!(w.p.s.small_dripleaf_bone_meal(half, at));
    assert!(w.name(at).contains("dripleaf_stem") || w.name(at).contains("big_dripleaf"), "{}", w.name(at));
}

/// The sides of a wall under honey rise as under a full block (tag `wall_side_shape_override`).
/// Before 26.4.1 the honey, narrower than its cell, left them low.
#[test]
fn a_wall_rises_under_honey() {
    let mut w = world("honey-wall");
    w.set([5, Y, 5], "minecraft:cobblestone_wall");
    w.set([6, Y, 5], "minecraft:cobblestone_wall");
    assert_eq!(prop(&w, [5, Y, 5], "east"), "low");
    w.set([5, Y + 1, 5], "minecraft:honey_block");
    assert_eq!(prop(&w, [5, Y, 5], "east"), "tall");
}

/// Path types come from the `pathfinding/*` tags, the first of them in the order of the types.
#[test]
fn path_types_follow_the_tags() {
    let w = world("path-tags");
    let s = &w.p.s;
    let of = |name: &str| {
        let block = s.data.blocks.iter().position(|b| b.name == format!("minecraft:{name}")).expect("block");
        s.tag_bits.path_type(block as u32)
    };
    for (name, path) in [
        ("air", Some(PathType::Open)),
        ("oak_trapdoor", Some(PathType::Trapdoor)),
        ("lily_pad", Some(PathType::Trapdoor)),
        ("big_dripleaf", Some(PathType::Trapdoor)),
        ("powder_snow", Some(PathType::PowderSnow)),
        ("activator_rail", Some(PathType::Rail)),
        ("cactus", Some(PathType::Damaging)),
        ("sweet_berry_bush", Some(PathType::Damaging)),
        ("oak_leaves", Some(PathType::Leaves)),
        ("honey_block", Some(PathType::StickyHoney)),
        ("cocoa", Some(PathType::Cocoa)),
        ("wither_rose", Some(PathType::DamageCautious)),
        ("icicle", Some(PathType::DamageCautious)),
        ("pointed_dripstone", Some(PathType::DamageCautious)),
        ("stone", None),
        ("oak_fence", None),
        ("water", None),
    ] {
        assert_eq!(of(name), path, "{name}");
    }
}

/// No mob appears on honey any more; on brittle ice, polar bears only, as on any ice.
#[test]
fn spawns_on_honey_and_brittle_ice() {
    let mut w = world("spawn-on");
    let (honey, ice, stone) = ([3, Y, 3], [5, Y, 5], [7, Y, 7]);
    w.set(honey, "minecraft:honey_block");
    w.set(ice, "minecraft:brittle_ice");
    w.set(stone, "minecraft:stone");
    let on = |at: P, kind: Kind| w.p.s.valid_spawn_on(at, kind);
    assert_eq!([honey, ice, stone].map(|p| on(p, Kind::Zombie)), [false, false, true]);
    assert!(on(ice, Kind::PolarBear));
}

/// The iron golem the villagers call never stands on brittle ice, as on the other ices.
#[test]
fn no_golem_is_called_on_brittle_ice() {
    let mut w = world("golem-ice");
    let at = [4, Y + 1, 4];
    for (block, ground) in [("stone", Some(at)), ("brittle_ice", None)] {
        for x in 0..9 {
            w.set([x, Y, 4], &format!("minecraft:{block}"));
        }
        // From one block above the ground to that ground, no lower.
        assert_eq!(w.p.s.legacy_golem_ground([4, Y + 1, 4], 0), ground, "{block}");
    }
}

/// Each block 26.4.1 adds gives its item when mined, brittle ice under Silk Touch only, a double
/// slab two of them.
#[test]
fn the_new_blocks_drop_themselves() {
    use crate::block_loot::Breaker;
    let mut w = world("new-loot");
    let pickaxe = stack("minecraft:diamond_pickaxe", 1);
    let mut mined = |state: &str| {
        w.set([4, Y, 4], state);
        let s = w.p.s.get([4, Y, 4]);
        let drops = w.p.s.block_drops([4, Y, 4], s, pickaxe.as_ref(), Breaker::Nobody);
        drops.into_iter().map(|d| (d.id, d.count)).collect::<Vec<_>>()
    };
    for block in [
        "calcite_pillar",
        "calcite_slab",
        "calcite_stairs",
        "calcite_wall",
        "chiseled_packed_ice",
        "chiseled_soulshale",
        "ice_crystal",
        "icicle",
        "packed_ice_brick_slab",
        "packed_ice_brick_stairs",
        "packed_ice_brick_wall",
        "packed_ice_bricks",
        "polished_calcite",
        "polished_calcite_brick_slab",
        "polished_calcite_brick_stairs",
        "polished_calcite_brick_wall",
        "polished_calcite_bricks",
        "polished_calcite_slab",
        "polished_calcite_stairs",
        "polished_calcite_wall",
        "snow_brick_slab",
        "snow_brick_stairs",
        "snow_brick_wall",
        "snow_bricks",
    ] {
        let block = format!("minecraft:{block}");
        assert_eq!(mined(&block), [(block.clone(), 1)]);
    }
    assert_eq!(mined("minecraft:snow_brick_slab[type=double]"), [("minecraft:snow_brick_slab".to_owned(), 2)]);
    assert_eq!(mined("minecraft:brittle_ice"), []);
}

/// Their recipes, on the grid and at the stonecutter.
#[test]
fn the_new_blocks_are_crafted_and_cut() {
    let w = world("new-recipes");
    let life = &w.p.s.life;
    let crafted = |item: &str, cells: &[usize]| {
        let mut grid = vec![None; 9];
        cells.iter().for_each(|&c| grid[c] = stack(&format!("minecraft:{item}"), 1));
        life.recipes.craft(&life.items, &grid, 3, &|_| None).map(|(_, out)| (out.id, out.count))
    };
    let (square, column, row) = ([0, 1, 3, 4], [0, 3], [0, 1, 2]);
    for (item, cells, out, count) in [
        ("snow_block", &square[..], "snow_bricks", 4),
        ("packed_ice", &square[..], "packed_ice_bricks", 4),
        ("calcite", &square[..], "polished_calcite", 4),
        ("polished_calcite", &square[..], "polished_calcite_bricks", 4),
        ("packed_ice_brick_slab", &column[..], "chiseled_packed_ice", 1),
        ("calcite", &column[..], "calcite_pillar", 2),
        ("snow_bricks", &row[..], "snow_brick_slab", 6),
    ] {
        assert_eq!(crafted(item, cells), Some((format!("minecraft:{out}"), count)), "{item}");
    }
    let cut = |from: &str| {
        let items = &w.p.s.data.registry("minecraft:item").expect("items").entries;
        let from = items.iter().position(|e| *e == format!("minecraft:{from}")).expect("item") as i32;
        let cut = life.stations.stonecut.iter().filter(|(ing, ..)| ing.contains(&from));
        cut.map(|(_, out, _)| out.id.trim_start_matches("minecraft:").to_owned()).collect::<std::collections::BTreeSet<_>>()
    };
    let packed = ["chiseled_packed_ice", "packed_ice_brick_slab", "packed_ice_brick_stairs", "packed_ice_brick_wall"];
    assert_eq!(cut("packed_ice_bricks"), packed.map(String::from).into());
    assert_eq!(cut("snow_bricks"), Default::default());
    assert!(cut("calcite").contains("polished_calcite_brick_wall"));
}
