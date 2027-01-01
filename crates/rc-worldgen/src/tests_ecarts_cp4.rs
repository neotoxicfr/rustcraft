//! What the comparison of new terrain with the official game (`tools/compare/scenes/worldgen`) showed: the
//! ticks shape updates ask for, the generator of a region, what the pieces of structures save. Game data
//! absent: tests skipped, except `RUSTCRAFT_OPT_REQUIRE=1`.

use rc_proto::nbt::Nbt;

use crate::chunkgen::{DimGen, GenSpec, SourceSpec, WorldData};
use crate::decor_blocks::{Blocks, Dir, State};
use crate::decor_region::{BeData, DecoChunk, Region};
use crate::decor_rng::DecoRng;
use crate::rng::Rng;
use crate::structure::tests::{dim, world_data};
use crate::structure_place::{Placing, place_template};
use crate::template::{Mirror, Rot, TBlock, Template};
use crate::terrain::BiomeCache;

fn empty_chunks() -> Vec<DecoChunk> {
    (-1..=1).flat_map(|z| (-1..=1).map(move |x| DecoChunk::new(x, z, -64, 384))).collect()
}

fn region<'a>(chunks: &'a mut [DecoChunk], b: &'a Blocks) -> Region<'a> {
    let nine: [&mut DecoChunk; 9] =
        chunks.iter_mut().collect::<Vec<_>>().try_into().unwrap_or_else(|_| unreachable!("nine chunks"));
    Region::new(nine, b, 63, 1)
}

/// Places blocks as a template without known shape, its corner at `pos`.
fn place(w: &WorldData, r: &mut Region, palette: Vec<TBlock>, pos: [i32; 3]) {
    let size = std::array::from_fn(|i| 1 + palette.iter().map(|b| b.pos[i]).max().unwrap_or(0));
    let t = Template {
        size,
        cats: vec![[palette.len(); 2]],
        palettes: vec![palette],
        jigsaws: vec![Vec::new()],
        entities: Vec::new(),
    };
    let s = Placing {
        mirror: Mirror::None,
        rot: Rot::None,
        pivot: [0; 3],
        bbox: None,
        procs: Vec::new().into(),
        waterlog: false,
        seed: None,
        shared: false,
        known_shape: false,
        entities: None,
    };
    assert!(place_template(r, &w.blocks, &w.templates.transforms, 1, &t, pos, pos, &s, &mut DecoRng::legacy(1), 2));
}

fn state(b: &Blocks, text: &str) -> State {
    b.state_from_str(text).unwrap_or_else(|| panic!("no state {text}"))
}

/// What a template touches ticks once its chunk does, as in the game: the sand it carries and the sand it
/// touches fall, the water beside it flows, the leaves count again how far their trunk is, a cactus without
/// ground breaks. Nothing was scheduled: all of it stayed as the generation left it.
#[test]
fn what_a_template_touches_ticks() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let [stone, sand, water, leaves, trunk_leaves, cactus] = [
        "minecraft:stone",
        "minecraft:sand",
        "minecraft:water",
        "minecraft:oak_leaves",
        "minecraft:oak_leaves[distance=1]",
        "minecraft:cactus",
    ]
    .map(|text| state(b, text));
    let mut chunks = empty_chunks();
    let mut r = region(&mut chunks, b);
    // Around the template, not touched by one another.
    for (p, s) in [([7, 70, 8], water), ([8, 71, 8], sand), ([11, 70, 8], leaves), ([12, 71, 8], cactus)] {
        r.set_p(p, s, 2);
    }
    let block = |x: i32, state: State| TBlock { pos: [x, 0, 0], state, nbt: None };
    place(w, &mut r, vec![block(0, stone), block(1, sand), block(4, stone)], [8, 70, 8]);
    let named = |p: [i32; 3]| {
        let mut found: Vec<(&str, i32)> =
            r.chunks[4].block_ticks.iter().filter(|t| t.0 == p).map(|t| (b.block_name(t.1), t.2)).collect();
        found.dedup();
        found
    };
    assert_eq!(named([8, 71, 8]), [("sand", 2)], "above the template");
    assert_eq!(named([9, 70, 8]), [("sand", 2)], "in the template");
    assert_eq!(named([11, 70, 8]), [("oak_leaves", 1)]);
    assert_eq!(named([12, 71, 8]), [("cactus", 1)]);
    assert_eq!(named([8, 70, 8]), []);
    assert_eq!(r.chunks[4].fluid_ticks, [([7, 70, 8], 0, true)], "the water, after its own time");

    // Leaves against their trunk stay as they are.
    let log = state(b, "minecraft:oak_log");
    let mut chunks = empty_chunks();
    let mut r = region(&mut chunks, b);
    r.set_p([9, 70, 8], trunk_leaves, 2);
    place(w, &mut r, vec![block(0, log)], [8, 70, 8]);
    assert!(r.chunks[4].block_ticks.is_empty(), "{:?}", r.chunks[4].block_ticks);
}

/// The blocks which only tick when a template or a tree takes away what they need, each with the delay of the
/// game: a path of a village under the leaves of a tree turns into dirt, a stalactite falls, coral dies. They
/// stayed as they were for ever, most of them having no random tick.
#[test]
fn what_a_template_unsettles_ticks_at_its_own_pace() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    const AT: [i32; 3] = [8, 70, 8];
    let (up, down, east) = ([0, 1, 0], [0, -1, 0], [1, 0, 0]);
    // The block, what else is there, where the template puts which block, the delay of the tick asked for.
    type Case<'a> = (&'a str, &'a [([i32; 3], &'a str)], [i32; 3], &'a str, Option<i32>);
    let cases: &[Case] = &[
        ("dirt_path", &[], up, "stone", Some(1)),
        ("dirt_path", &[], up, "spruce_leaves", Some(1)),
        ("dirt_path", &[], up, "oak_fence_gate", None),
        ("dirt_path", &[], east, "stone", None),
        ("farmland", &[], up, "stone", Some(1)),
        ("farmland", &[], up, "wheat", None),
        ("observer[facing=east]", &[], east, "stone", Some(2)),
        ("observer[facing=east,powered=true]", &[], east, "stone", None),
        ("observer[facing=west]", &[], east, "stone", None),
        ("chorus_plant", &[(down, "stone")], east, "stone", Some(1)),
        ("chorus_plant", &[(down, "end_stone")], east, "stone", None),
        ("chorus_plant", &[(down, "end_stone"), (up, "stone"), ([-1, 0, 0], "chorus_plant")], east, "stone", Some(1)),
        ("chorus_flower", &[(down, "end_stone")], east, "stone", None),
        ("chorus_flower", &[([-1, 0, 0], "chorus_plant")], east, "stone", Some(1)),
        ("chorus_flower", &[], up, "stone", None),
        ("big_dripleaf_stem", &[(down, "clay")], up, "stone", Some(1)),
        ("big_dripleaf_stem", &[(down, "clay")], up, "big_dripleaf", None),
        ("pale_hanging_moss", &[], east, "stone", Some(1)),
        ("pale_hanging_moss", &[(up, "pale_oak_leaves")], east, "stone", None),
        ("pointed_dripstone[vertical_direction=down]", &[], up, "cobweb", Some(2)),
        ("pointed_dripstone[vertical_direction=down]", &[], up, "stone", None),
        ("pointed_dripstone[vertical_direction=down]", &[], east, "stone", None),
        ("sulfur_spike[vertical_direction=up]", &[], down, "cobweb", Some(1)),
        ("sulfur_spike[vertical_direction=up]", &[], down, "sulfur_spike[vertical_direction=up]", None),
        ("icicle[vertical_direction=down]", &[], up, "cobweb", Some(2)),
        ("twisting_vines", &[], down, "cobweb", Some(1)),
        ("twisting_vines_plant", &[], down, "stone", None),
        ("weeping_vines", &[], up, "cobweb", Some(1)),
        ("cave_vines_plant", &[], up, "cobweb", Some(1)),
        ("cave_vines", &[], up, "cave_vines_plant", None),
        ("kelp", &[], down, "magma_block", Some(1)),
        ("kelp", &[], down, "stone", None),
        ("tube_coral_block", &[([-1, 0, 0], "water")], east, "stone", None),
        ("dead_tube_coral_block", &[], east, "stone", None),
        ("fire_coral[waterlogged=true]", &[(down, "stone")], east, "stone", None),
        ("horn_coral_fan[waterlogged=false]", &[], down, "cobweb", None),
    ];
    let ticks = |&(block, around, to, template, _): &Case| {
        let named = |n: &str| state(b, &format!("minecraft:{n}"));
        let cell = |by: [i32; 3]| std::array::from_fn(|i| AT[i] + by[i]);
        let mut chunks = empty_chunks();
        let mut r = region(&mut chunks, b);
        for (by, s) in around {
            r.set_p(cell(*by), named(s), 2);
        }
        r.set_p(AT, named(block), 2);
        place(w, &mut r, vec![TBlock { pos: [0; 3], state: named(template), nbt: None }], cell(to));
        let id = b.block_id(&format!("minecraft:{}", block.split('[').next().unwrap_or(block)));
        let at: Vec<_> = r.chunks[4].block_ticks.iter().filter(|t| t.0 == AT).copied().collect();
        assert!(at.iter().all(|t| Some(t.1) == id), "{block}: {at:?}");
        at.first().map(|t| t.2)
    };
    for case in cases {
        assert_eq!(ticks(case), case.4, "{case:?}");
    }
    // Out of water, coral dies after a time drawn from the generator of the region.
    for (block, around) in [
        ("tube_coral_block", None),
        ("horn_coral_fan[waterlogged=false]", Some((down, "stone"))),
        ("brain_coral_wall_fan[facing=east,waterlogged=false]", Some(([-1, 0, 0], "stone"))),
    ] {
        let delay = ticks(&(block, around.as_slice(), east, "stone", None));
        let mut chunks = empty_chunks();
        let drawn = 60 + region(&mut chunks, b).region_rng.next_int_bounded(40);
        assert_eq!(delay, Some(drawn), "{block}");
    }
}

/// A ladder or a sea pickle which loses its support goes with its water: the save held a tick of water where
/// none is left. A lantern asks for that tick before it goes, in the game too.
#[test]
fn what_goes_at_once_leaves_no_tick_of_water() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    const AT: [i32; 3] = [8, 70, 8];
    let (down, west) = ([8, 69, 8], [7, 70, 8]);
    for (block, support, template, stays, ticks) in [
        ("ladder[facing=east,waterlogged=true]", west, "cobweb", false, 0),
        ("ladder[facing=east,waterlogged=true]", west, "stone", true, 1),
        ("ladder[facing=east,waterlogged=false]", west, "stone", true, 0),
        ("sea_pickle[waterlogged=true]", down, "cobweb", false, 0),
        ("sea_pickle[waterlogged=true]", down, "stone", true, 1),
        ("lantern[hanging=false,waterlogged=true]", down, "cobweb", false, 1),
    ] {
        let mut chunks = empty_chunks();
        let mut r = region(&mut chunks, b);
        r.set_p(AT, state(b, &format!("minecraft:{block}")), 2);
        let placed = state(b, &format!("minecraft:{template}"));
        place(w, &mut r, vec![TBlock { pos: [0; 3], state: placed, nbt: None }], support);
        assert_eq!(!b.is_air(r.get_p(AT)), stays, "{block} against {template}");
        let mut flows: Vec<_> = r.chunks[4].fluid_ticks.iter().filter(|t| t.0 == AT).collect();
        flows.dedup();
        assert_eq!(flows.len(), ticks, "{block} against {template}: {flows:?}");
    }
}

/// A mob placed by a command takes the draws of the live world, one after the other: a mark with those of its
/// region would give the same mob again in the next chunk, and at the next command.
#[test]
fn a_mob_placed_in_the_live_world_leaves_the_draws_to_it() {
    let Some(w) = world_data() else { return };
    let mut chunks = empty_chunks();
    let mut r = region(&mut chunks, &w.blocks);
    let state = r.region_rng.state();
    let mark = |r: &mut Region| {
        let witch = crate::structure_entities::finalized(r, "minecraft:witch", [8.5, 70.0, 8.5]);
        witch.get("rc_finalize_structure").cloned()
    };
    assert_eq!(mark(&mut r), Some(Nbt::Compound(vec![("random".into(), Nbt::LongArray(state))])));
    r.live_log = Some(Vec::new());
    assert_eq!(mark(&mut r), Some(Nbt::Byte(1)));
}

/// The faces of a volume come along z, then y, then x: the order in which the ticks are scheduled.
#[test]
fn faces_come_axis_after_axis() {
    let mut met = Vec::new();
    // A corner of three cells.
    let full = [[0, 0, 0], [1, 0, 0], [0, 0, 1]];
    crate::shape_update::faces(&mut met, [2, 1, 2], |_, p| full.contains(&p), |met, p, d| met.push((p, d)));
    let expected = [
        ([0, 0, 0], Dir::North),
        ([0, 0, 1], Dir::South),
        ([1, 0, 0], Dir::North),
        ([1, 0, 0], Dir::South),
        ([0, 0, 0], Dir::Down),
        ([0, 0, 0], Dir::Up),
        ([1, 0, 0], Dir::Down),
        ([1, 0, 0], Dir::Up),
        ([0, 0, 1], Dir::Down),
        ([0, 0, 1], Dir::Up),
        ([0, 0, 0], Dir::West),
        ([1, 0, 0], Dir::East),
        ([0, 0, 1], Dir::West),
        ([0, 0, 1], Dir::East),
    ];
    assert_eq!(met, expected);
}

/// The generator of a region comes from that of its world, which is the old one in the Nether and in the End:
/// the health of their first animals, the sand of their structures.
#[test]
fn a_region_draws_from_the_generator_of_its_world() {
    let Some(w) = world_data() else { return };
    let seed = 20261011;
    for (settings, dimension, old) in [
        ("minecraft:overworld", "minecraft:overworld", false),
        ("minecraft:nether", "minecraft:the_nether", true),
        ("minecraft:end", "minecraft:the_end", true),
    ] {
        let spec = GenSpec::Noise { settings: settings.into(), source: SourceSpec::MultiNoise(settings.into()) };
        let spec = if dimension == "minecraft:the_end" {
            GenSpec::Noise { settings: settings.into(), source: SourceSpec::TheEnd }
        } else {
            spec
        };
        let dg = DimGen::new(w, &spec, dimension, seed).expect("generator");
        let world = if old { Rng::legacy(seed) } else { Rng::xoroshiro(seed) }.fork_positional();
        let mut expected = world.from_hash_of("minecraft:worldgen_region_random").fork_positional().at(-48, 0, 80);
        let mut drawn = dg.region_random(-3, 5);
        assert_eq!([(); 4].map(|()| drawn.next_int()), [(); 4].map(|()| expected.next_int()), "{dimension}");
    }
}

/// A container of a template without a loot table draws a seed all the same, but does not keep it.
#[test]
fn only_a_loot_table_keeps_a_seed() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let chest = |x: i32, table: Option<&str>| {
        let mut f = vec![("id".to_owned(), Nbt::String("minecraft:chest".into()))];
        f.extend(table.map(|t| ("LootTable".to_owned(), Nbt::String(t.into()))));
        TBlock { pos: [x, 0, 0], state: state(b, "minecraft:chest"), nbt: Some(Nbt::Compound(f)) }
    };
    let mut chunks = empty_chunks();
    let mut r = region(&mut chunks, b);
    place(w, &mut r, vec![chest(0, None), chest(2, Some("minecraft:chests/igloo_chest"))], [6, 70, 8]);
    let seeds: Vec<Option<i64>> = r.chunks[4]
        .be_data
        .iter()
        .map(|(_, d)| match d {
            BeData::Raw(n) => n.get("LootTableSeed").and_then(Nbt::as_i64),
            _ => panic!("the fields of the template are expected"),
        })
        .collect();
    let mut rng = DecoRng::legacy(1);
    rng.next_long();
    assert_eq!(seeds, [None, Some(rng.next_long())]);
}

/// The children of the start `id` of the chunk `at`, as saved.
fn children(dg: &DimGen, id: &str, at: (i32, i32)) -> Vec<Nbt> {
    let n = dg.structures_nbt(at.0, at.1);
    match n.get("starts").and_then(|s| s.get(id)).and_then(|s| s.get("Children")) {
        Some(Nbt::List(children)) => children.clone(),
        _ => panic!("no {id} in {at:?}"),
    }
}

/// First chunk with a start `id` around the origin.
fn born(dg: &DimGen, id: &str) -> (i32, i32) {
    let sg = dg.structures.as_ref().expect("structures");
    (0..60)
        .flat_map(|ring: i32| (-ring..=ring).flat_map(move |x| (-ring..=ring).map(move |z| (x, z))))
        .find(|&(x, z)| dg.structure_starts(x, z).iter().any(|s| sg.defs[s.structure].id == id))
        .unwrap_or_else(|| panic!("no {id}"))
}

/// The corridors of a mineshaft save how far they are from its room, a crossing its direction as a byte.
#[test]
fn a_mineshaft_saves_how_deep_its_pieces_are() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(20261011));
    let at = born(&dg, "minecraft:mineshaft");
    let pieces = children(&dg, "minecraft:mineshaft", at);
    let depth = |p: &Nbt| p.get("GD").and_then(Nbt::as_i64);
    assert_eq!(depth(&pieces[0]), Some(0), "the room");
    assert!(pieces[1..].iter().all(|p| depth(p).is_some_and(|d| (1..=9).contains(&d))), "{pieces:?}");
    assert!(pieces.iter().any(|p| depth(p) > Some(2)));
    let mut crossings = 0;
    for p in &pieces {
        if p.get("id").and_then(Nbt::as_str) == Some("minecraft:mscrossing") {
            assert!(matches!(p.get("D"), Some(Nbt::Byte(0..=3))), "{p:?}");
            crossings += 1;
        }
    }
    assert!(crossings > 0);
}

/// An ocean ruin saves the height at which it was set down on the sea floor: its start, read again, would
/// otherwise be at the height of its draw, far above. Like every piece made of a template, it faces north.
#[test]
fn an_ocean_ruin_saves_where_it_was_placed() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(20261011));
    let id = "minecraft:ocean_ruin_cold";
    let at = born(&dg, id);
    let high = |piece: &Nbt| {
        let Some(Nbt::IntArray(bb)) = piece.get("BB") else { panic!("no box") };
        assert_eq!(piece.get("O"), Some(&Nbt::Int(2)));
        (bb[1], piece.get("TPY").and_then(Nbt::as_i64).unwrap_or_default() as i32)
    };
    let mut around: Vec<(i32, i32)> = Vec::new();
    for s in dg.structure_starts(at.0, at.1).iter() {
        let [lo, hi] = [s.bbox.min, s.bbox.max].map(|p| (p[0] >> 4, p[2] >> 4));
        around.extend((lo.0 - 1..=hi.0 + 1).flat_map(|x| (lo.1 - 1..=hi.1 + 1).map(move |z| (x, z))));
    }
    around.push(at);
    around.sort_unstable();
    around.dedup();
    let mut cache = BiomeCache::default();
    dg.prepare_biomes(&mut cache, &around);
    let mut chunks: hashbrown::HashMap<(i32, i32), DecoChunk> = around
        .iter()
        .map(|&(x, z)| {
            let mut c = dg.terrain(x, z, &cache, None);
            c.structures = Some(dg.structures_nbt(x, z));
            ((x, z), c)
        })
        .collect();
    let before = high(&children(&dg, id, at)[0]);
    assert_eq!(before, (90, 90));
    for &(x, z) in &around {
        let nine: Vec<(i32, i32)> = (0..9).map(|i| (x + i % 3 - 1, z + i / 3 - 1)).collect();
        if !nine.iter().all(|p| chunks.contains_key(p)) {
            continue;
        }
        let mut picked: Vec<DecoChunk> = nine.iter().map(|p| chunks.remove(p).expect("there")).collect();
        dg.decorate(picked.iter_mut().collect::<Vec<_>>().try_into().unwrap_or_else(|_| unreachable!("nine chunks")));
        chunks.extend(picked.into_iter().map(|c| ((c.cx, c.cz), c)));
    }
    let mut c = chunks.remove(&at).expect("the chunk of the start");
    dg.refresh_placement_state(&mut c);
    let saved = c.structures.expect("structures");
    let Some(Nbt::List(pieces)) =
        saved.get("starts").and_then(|s| s.get(id)).and_then(|s| s.get("Children"))
    else {
        panic!("no start any more")
    };
    let after = high(&pieces[0]);
    assert_eq!(after.0, after.1);
    assert!((20..63).contains(&after.0), "on the sea floor: {after:?}");
}

/// Up to 26.3 the cell (32, 32) lay at the same distance from two biomes, and the game kept that of
/// the search before, on the same thread. Since 26.4.1 the distance above an interval counts one more:
/// halfway between two points of the list, the upper one is nearer, and nothing depends on the order
/// of the searches there any more. Not one cell of the square is tied.
#[test]
fn no_cell_of_the_nether_lies_between_two_biomes_any_more() {
    let Some(w) = world_data() else { return };
    let spec = GenSpec::Noise {
        settings: "minecraft:nether".into(),
        source: SourceSpec::MultiNoise("minecraft:nether".into()),
    };
    let dg = DimGen::new(w, &spec, "minecraft:the_nether", 987654321).expect("generator");
    let t = dg.structure_terrain().expect("noise");
    let crate::biome::BiomeSource::MultiNoise(list) = &t.source else { panic!("a list of climates") };
    let mut ctx = crate::sampler::Ctx::cached();
    let mut tied = |x, z| list.tied_biomes(crate::biome::BiomeSource::climate_at(&t.g, &mut ctx, x, 0, z));
    assert_eq!(tied(8, 8), 1, "the cell (32, 32)");
    for (x, z) in (0..64 * 64).map(|i| (i & 63, i >> 6)) {
        assert_eq!(tied(x, z), 1, "the cell ({}, {})", x * 4, z * 4);
    }
}
