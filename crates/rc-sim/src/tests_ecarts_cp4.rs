//! What the comparison of new terrain with the official game showed on the server's side: the mobs of a new
//! chunk draw from the generator of its region, and what a save tells of them.

use rc_proto::nbt::Nbt;
use rc_worldgen::rng::Rng;

use crate::mobs::jrand::JRand;
use crate::nbtio;
use crate::portal_tests::open_new_world;
use crate::server::Server;

/// A generator lent the draws of a region gives them all, and finds its own back as they were.
#[test]
fn a_region_lends_its_draws() {
    let mut level = JRand::new(7);
    level.next_gaussian();
    let before = (level.state(), level);
    let (mut region, mut untouched) = (Rng::xoroshiro(11), level);
    let own = level.enter_region(region.clone());
    assert_eq!(level.next_int(), region.next_int());
    assert_eq!(level.next_int_bound(10), region.next_int_bounded(10));
    assert_eq!(level.next_long(), region.next_long());
    assert_eq!(level.next_bool(), region.next_bool());
    assert_eq!(level.next_float(), region.next_float());
    assert_eq!(level.next_double(), region.next_double());
    assert_eq!(level.next_gaussian(), region.next_gaussian());
    assert_eq!(level.leave_region(own).state(), region.state());
    assert_eq!(level.state(), before.0);
    // The second half of the pair of draws, kept aside.
    assert_eq!(level.next_gaussian(), untouched.next_gaussian());
}

/// What the generation decides of a mob. The time of the first egg is drawn by the hen itself.
fn drawn(s: &Server, id: i32) -> Vec<(String, Nbt)> {
    let m = s.mobs.list.get(s.mob_index(id).expect("indexed")).expect("mob");
    let Nbt::Compound(fields) = m.save() else { panic!("a compound") };
    fields.into_iter().filter(|(k, _)| !["UUID", "EggLayTime"].contains(&k.as_str())).collect()
}

/// The first animals of a chunk come from the seed alone: whatever the world drew before, the same ones
/// stand there, and its generator is left where it was.
#[test]
fn the_first_animals_come_from_the_seed() {
    let Some((mut s, dir)) = open_new_world("cp4-first-animals", 987654321) else { return };
    let chunks: Vec<(i32, i32)> = (0..12).flat_map(|x| (0..12).map(move |z| (x, z))).collect();
    s.load_now(&chunks);
    let mut placed = [7, 8].map(|seed| {
        s.mobs.rng = JRand::new(seed);
        let before: Vec<i32> = s.mobs.list.iter().map(|m| m.id).collect();
        for &c in &chunks {
            s.spawn_original_mobs(c);
        }
        assert_eq!(s.mobs.rng.state(), JRand::new(seed).state());
        let mut added: Vec<i32> = s.mobs.list.iter().map(|m| m.id).filter(|id| !before.contains(id)).collect();
        added.sort_unstable();
        added.into_iter().map(|id| drawn(&s, id)).collect::<Vec<_>>()
    });
    assert!(placed[0].len() > 4, "{} animals", placed[0].len());
    let second = std::mem::take(&mut placed[1]);
    assert_eq!(placed[0], second);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A mob placed by a structure is finalised at its first load with the draws of its region, from where the
/// terrain left them; the next one of the chunk follows it when the mark says so. The generator of the world
/// does not move.
#[test]
fn structure_mobs_draw_from_their_region() {
    let Some((mut s, dir)) = open_new_world("cp4-structure-mobs", 1) else { return };
    let mut region = Rng::xoroshiro(20261011);
    region.next_long();
    let pos = s.pos;
    let mark = |field: &str, value: Nbt| Nbt::Compound(vec![(field.into(), value)]);
    let mut by_hand = region.clone();
    let expected = [(); 2].map(|()| {
        let spread = by_hand.next_double() - by_hand.next_double();
        (0.114_850_000_000_000_01 * spread, by_hand.next_float() < 0.05)
    });
    let level = s.mobs.rng.state();
    for (at, from) in [mark("random", Nbt::LongArray(region.state())), mark("next", Nbt::Byte(1))].into_iter().enumerate() {
        let e = Nbt::Compound(vec![
            ("id".into(), Nbt::String("minecraft:elder_guardian".into())),
            ("Pos".into(), Nbt::List(pos.iter().map(|&v| Nbt::Double(v)).collect())),
            ("PersistenceRequired".into(), Nbt::Byte(1)),
            ("rc_finalize_structure".into(), from),
        ]);
        s.next_entity += 1;
        let id = s.next_entity;
        let id = s.adopt_with_passengers(id, &e, None).expect("adopted");
        let m = s.mobs.list.get(s.mob_index(id).expect("indexed")).expect("mob");
        let bonus = m.attrs.follow.mods.iter().find(|m| m.0 == "minecraft:random_spawn_bonus").map(|m| m.1);
        assert_eq!((bonus, m.left_handed), (Some(expected[at].0), expected[at].1), "mob {at}");
    }
    assert_eq!(s.mobs.rng.state(), level);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The cat of a village has its follow bonus in its template: it keeps it, and the next draw of the region is
/// its hand.
#[test]
fn a_mob_which_has_its_follow_bonus_draws_none() {
    let Some((mut s, dir)) = open_new_world("cp4-follow-bonus", 1) else { return };
    let region = Rng::xoroshiro(20261011);
    let mut by_hand = region.clone();
    let left = by_hand.next_float() < 0.05;
    let bonus = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:random_spawn_bonus".into())),
        ("amount".into(), Nbt::Double(-0.049_836_381_764_253_01)),
        ("operation".into(), Nbt::String("add_multiplied_base".into())),
    ]);
    let follow = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:follow_range".into())),
        ("base".into(), Nbt::Double(16.0)),
        ("modifiers".into(), Nbt::List(vec![bonus])),
    ]);
    let e = Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:iron_golem".into())),
        ("Pos".into(), Nbt::List(s.pos.iter().map(|&v| Nbt::Double(v)).collect())),
        ("attributes".into(), Nbt::List(vec![follow])),
        ("rc_finalize_structure".into(), Nbt::Compound(vec![("random".into(), Nbt::LongArray(region.state()))])),
    ]);
    s.next_entity += 1;
    let id = s.next_entity;
    let id = s.adopt_with_passengers(id, &e, None).expect("adopted");
    let m = s.mobs.list.get(s.mob_index(id).expect("indexed")).expect("mob");
    let kept: Vec<f64> = m.attrs.follow.mods.iter().map(|m| m.1).collect();
    assert_eq!((kept, m.left_handed), (vec![-0.049_836_381_764_253_01], left));
    let after = s.mobs.region_rng.as_ref().expect("left where the mob ends").state();
    assert_eq!(after, by_hand.state(), "one draw");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chunk not finished yet names the blocks to tick in full, the plain names of our table included:
/// without its namespace the cave air of a mineshaft would be read as no block at all by other tools.
#[test]
fn ticks_of_unfinished_chunks_name_their_block_in_full() {
    let Some((s, dir)) = open_new_world("cp4-tick-names", 1) else { return };
    let generator = s.generator.as_ref().expect("a generator");
    let dg = generator.built_generator(&s.dim.name).expect("the generator of the overworld");
    let mut chunk = rc_worldgen::decor_region::DecoChunk::new(0, 0, -64, 384);
    let blocks = &*dg.blocks;
    let [air, sand] = ["minecraft:cave_air", "minecraft:sand"].map(|n| blocks.block_id(n).expect("a block"));
    chunk.block_ticks = vec![([1, 5, 1], air, 0), ([2, 5, 1], sand, 2)];
    let conv = crate::generation_nbt::Conv::new(&s.data, &s.states, blocks, s.dim.height, &dg.biome_names);
    let root = conv.proto_nbt(&chunk, "minecraft:features", 0, &[]);
    let Some(Nbt::List(ticks)) = root.get("block_ticks") else { panic!("no ticks") };
    let names: Vec<_> = ticks.iter().map(|t| t.get("i").and_then(Nbt::as_str)).collect();
    assert_eq!(names, [Some("minecraft:cave_air"), Some("minecraft:sand")]);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A place without room left (a claimed bed, a portal, which has no holder) is saved without its count, like in
/// the game; one with room left tells how many.
#[test]
fn a_full_point_of_interest_saves_no_count() {
    let Some((mut s, dir)) = open_new_world("cp4-poi", 1) else { return };
    let at = [s.pos[0].floor() as i32, 200, s.pos[2].floor() as i32];
    let c = (at[0] >> 4, at[2] >> 4);
    s.load_now(&[c]);
    // A nether portal has no holder, a composter one.
    for (p, block) in [(at, "minecraft:nether_portal"), ([at[0], 202, at[2]], "minecraft:composter")] {
        let state = s.default_state(block);
        s.set_block(p, state, crate::blocks::flag::CLIENTS | crate::blocks::flag::KNOWN_SHAPE);
    }
    let mut jobs = Vec::new();
    s.poi_save_jobs(&mut jobs);
    let saved = jobs
        .iter()
        .find_map(|j| match j {
            crate::save::Job::Chunk { path, cx, cz, nbt } if (*cx, *cz) == c && path.to_string_lossy().contains("poi") => {
                Some(nbtio::parse_root(nbt).expect("nbt"))
            }
            _ => None,
        })
        .expect("the chunk's points");
    let Some(Nbt::List(records)) = saved.get("Sections").and_then(|s| s.get("12")).and_then(|s| s.get("Records")) else {
        panic!("no records: {saved:?}")
    };
    let mut held: Vec<_> = records
        .iter()
        .map(|r| (r.get("type").and_then(Nbt::as_str).unwrap_or_default(), nbtio::int(r, "free_tickets")))
        .collect();
    held.sort_unstable();
    assert_eq!(held, [("minecraft:farmer", Some(1)), ("minecraft:nether_portal", None)]);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `/loot spawn` puts each pile down whole, at the place asked for, to be picked up half a second later:
/// it was spilled like a broken chest, in several piles around the block.
#[test]
fn loot_spawned_by_a_command_lands_where_asked() {
    let Some((mut s, dir)) = open_new_world("cp4-loot-spawn", 1) else { return };
    let src = s.server_source();
    assert!(s.perform(src, "loot spawn 8.25 200.0 8.75 loot minecraft:blocks/stone").0);
    let [item] = &s.life.drops[..] else { panic!("{} items", s.life.drops.len()) };
    assert_eq!((item.pos, item.vel[1], item.pickup_delay), ([8.25, 200.0, 8.75], 0.2, 10));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `/place structure` draws in the live world: the same structure at the same place has other mobs and another
/// fallen roof each time, unlike the generation, which its seed decides. With the generator of the world in the
/// same state, all of it comes back.
#[test]
fn a_structure_placed_by_a_command_draws_from_the_world() {
    use crate::mobs::species::Kind;
    let mut placed = Vec::new();
    for (i, seed) in [1, 2, 1].into_iter().enumerate() {
        let Some((mut s, dir)) = open_new_world(&format!("cp4-place-structure-{i}"), 1) else { return };
        let src = s.server_source();
        let mut place = |id: &str, x: i32| {
            let c = x >> 4;
            // The ground first, so that nothing but the placement draws.
            s.load_now(&(c - 2..c + 5).flat_map(|x| (-2..5).map(move |z| (x, z))).collect::<Vec<_>>());
            s.bs.rng = crate::blocks::JavaRandom::new(seed);
            s.mobs.rng = JRand::new(seed);
            s.perform(src.clone(), &format!("place structure minecraft:{id} {x} 100 8")).0
        };
        assert!(place("swamp_hut", 8));
        // None goes where the ground is under the level of the sea.
        let pyramid = (1..40).map(|i| i * 64).find(|&x| place("desert_pyramid", x)).expect("ground for a pyramid");
        let mobs: Vec<_> = (s.mobs.list.iter())
            .filter(|m| [Kind::Witch, Kind::Cat].contains(&m.kind))
            .map(|m| m.attrs.follow.mods.iter().find(|m| m.0 == "minecraft:random_spawn_bonus").expect("finalised").1)
            .collect();
        assert_eq!(mobs.len(), 2, "a witch and her cat");
        // Sand to brush is sand somewhere in the same room: the world does not draw it.
        let kinds = ["minecraft:sand", "minecraft:suspicious_sand", "minecraft:sandstone"].map(|n| s.default_state(n));
        let mut sand = Vec::new();
        for x in pyramid..pyramid + 21 {
            for z in 0..21 {
                for y in -64..200 {
                    if let Some(k) = kinds.iter().position(|&k| k == s.get([x, y, z])) {
                        sand.push(([x, y, z], k == 2));
                    }
                }
            }
        }
        placed.push((mobs, sand));
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(placed[0].0 != placed[1].0, "the mobs: {:?}", placed[0].0);
    assert!(placed[0].1 != placed[1].1, "the sand of the fallen roof");
    assert!(placed[0] == placed[2], "the same draws");
}

/// The sides a carpet of pale moss grows over a wall are drawn in the live world too: a feature placed again at
/// the same place, bone meal included, does not always give the same ones.
#[test]
fn a_feature_placed_again_draws_other_sides() {
    let Some((mut s, dir)) = open_new_world("cp4-moss-carpet", 1) else { return };
    let src = s.server_source();
    let at = [s.pos[0].floor() as i32, 200, s.pos[2].floor() as i32];
    let c = (at[0] >> 4, at[2] >> 4);
    s.load_now(&(-1..=1).flat_map(|x| (-1..=1).map(move |z| (c.0 + x, c.1 + z))).collect::<Vec<_>>());
    let flags = crate::blocks::flag::CLIENTS | crate::blocks::flag::KNOWN_SHAPE;
    let [air, stone] = ["minecraft:air", "minecraft:stone"].map(|n| s.default_state(n));
    let put = |s: &mut Server, by: [i32; 3], state| s.set_block(std::array::from_fn(|i| at[i] + by[i]), state, flags);
    put(&mut s, [0, -1, 0], stone);
    for side in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
        put(&mut s, side, stone);
        put(&mut s, [side[0], 1, side[2]], stone);
    }
    let carpet = "{type:\"minecraft:simple_block\",to_place:{id:\"minecraft:pale_moss_carpet\"}}";
    let mut grown = std::collections::BTreeSet::new();
    for seed in 0..12 {
        put(&mut s, [0, 1, 0], air);
        put(&mut s, [0, 0, 0], air);
        s.bs.rng = crate::blocks::JavaRandom::new(seed);
        assert!(s.perform(src.clone(), &format!("place feature {carpet} {} {} {}", at[0], at[1], at[2])).0);
        grown.insert(s.get([at[0], at[1] + 1, at[2]]));
    }
    assert!(grown.len() > 3, "{} sorts of sides", grown.len());
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The water a structure placed in the live world takes in, or touches, waits for as long as it takes to flow: the
/// stairs and fences of a wreck set down in the sea let theirs out five ticks later. They did at once.
#[test]
fn liquids_a_structure_touches_flow_at_their_own_pace() {
    let Some((mut s, dir)) = open_new_world("cp4-flows", 1) else { return };
    let src = s.server_source();
    let water = s.default_state("minecraft:water");
    // The first sea to the east.
    let x = (0..60).map(|i| 168 + 160 * i).find(|&x| {
        s.load_now(&(-2..4).flat_map(|i| (-2..4).map(move |z| ((x >> 4) + i, z))).collect::<Vec<_>>());
        [62, 50].iter().all(|&y| s.get([x, y, 8]) == water)
    });
    let x = x.expect("a sea");
    let waits = |s: &Server, chunk: (i32, i32)| {
        let all = s.bs.fluid_ticks.chunk_ticks(chunk);
        all.iter().map(|t| (t.pos, t.kind, t.at - s.time)).collect::<Vec<_>>()
    };
    let mut soaked = 0;
    for id in ["shipwreck", "ruined_portal_ocean"] {
        s.bs.fluid_ticks = Default::default();
        s.bs.rng = crate::blocks::JavaRandom::new(1);
        assert!(s.perform(src.clone(), &format!("place structure minecraft:{id} {x} 60 8")).0, "{id}");
        for chunk in (-6..=6).flat_map(|i| (-6..=6).map(move |z| ((x >> 4) + i, z))) {
            for (at, kind, delay) in waits(&s, chunk) {
                assert_eq!((kind, delay), (1, 5), "{id}, {at:?}");
                soaked += u32::from(s.get(at) != water);
            }
        }
    }
    assert!(soaked > 0, "nothing holds water");

    // What a feature left, by kind and by dimension: a spring or the crack of a geode asks for no time.
    for (dimension, slow) in [("minecraft:overworld", 30), ("minecraft:the_nether", 10)] {
        if s.dim.name != dimension {
            s.enter_world(dimension);
        }
        let at = [s.pos[0].floor() as i32, 100, s.pos[2].floor() as i32];
        let c = (at[0] >> 4, at[2] >> 4);
        s.load_now(&[c]);
        s.bs.fluid_ticks = Default::default();
        let (wd, _) = s.place_data().expect("generation data");
        let mut left = rc_worldgen::decor_region::DecoChunk::new(c.0, c.1, 0, 256);
        for y in 0..8 {
            left.fluid_ticks.push(([at[0], 100 + i32::from(y), at[2]], y % 2, y > 3));
        }
        s.deco_finish(&[left], &wd.blocks);
        let mut left = waits(&s, c);
        left.sort_unstable();
        let delays: Vec<i64> = left.iter().map(|t| t.2).collect();
        assert_eq!(delays, [0, 0, 0, 0, 5, slow, 5, slow], "{dimension}");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The damage of a mob, and whether a save tells of its damage and of its armor: as `entities/attributes` of
/// `tools/compare` has the official game answer.
#[test]
fn damage_which_follows_the_size_the_age_or_the_kind() {
    let Some((mut s, dir)) = open_new_world("cp4-damage", 1) else { return };
    s.load_now(&[(0, 0)]);
    for (summoned, merged, damage, armor) in [
        // A phantom of the night: its size has not changed.
        ("phantom 8.5 200 8.5", "", (2.0, false), false),
        ("phantom 8.5 200 8.5 {size:0}", "", (2.0, false), false),
        ("phantom 8.5 200 8.5 {size:3}", "", (9.0, true), false),
        ("phantom 8.5 200 8.5 {size:3,Tags:[it]}", "{size:0}", (6.0, true), false),
        ("rabbit 8.5 200 8.5", "", (3.0, true), false),
        ("rabbit 8.5 200 8.5 {RabbitType:99}", "", (8.0, true), true),
        ("goat 8.5 200 8.5", "", (2.0, true), false),
        ("slime 8.5 200 8.5 {Size:3}", "", (4.0, true), false),
        ("magma_cube 8.5 200 8.5 {Size:1}", "", (2.0, true), true),
    ] {
        let src = s.server_source();
        assert!(s.perform(src.clone(), &format!("summon minecraft:{summoned}")).0, "{summoned}");
        if !merged.is_empty() {
            assert!(s.perform(src, &format!("data merge entity @e[tag=it,limit=1] {merged}")).0);
        }
        let m = s.mobs.list.iter().max_by_key(|m| m.id).expect("summoned");
        let saved = m.save();
        let written = |name: &str| {
            nbtio::list(saved.get("attributes")).iter().any(|a| a.get("id").and_then(Nbt::as_str) == Some(name))
        };
        let found = ((m.attrs.attack.value(), written("minecraft:attack_damage")), written("minecraft:armor"));
        assert_eq!(found, (damage, armor), "{summoned} {merged}");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
