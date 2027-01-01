//! Structure placement on hand-built chunks: writable box of a converted chunk, state of a piece
//! read back or written after its placement, templates without blocks, set lists of flat worlds.
//! Game data required (jar 26.3 and rc-data cache); absent: tests skipped, except
//! `RUSTCRAFT_OPT_REQUIRE=1`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rc_proto::nbt::Nbt;

use crate::chunkgen::DimGen;
use crate::decor::Ctx;
use crate::decor_blocks::Dir;
use crate::decor_data::DecorData;
use crate::decor_region::{BeData, DecoChunk, Region, Retro};
use crate::decor_rng::DecoRng;
use crate::structure::tests::{dim, single_biome, world_data};
use crate::structure::{Piece, Start};
use crate::structure_coded::CodedPiece;
use crate::structure_place::{Placing, place_start_zone, place_step, place_template};
use crate::structure_stronghold::{Door, ShKind, ShPiece};
use crate::template::{BBox, Mirror, Rot, TEntity, Template};

const SEED: i64 = 12345;

/// 3 × 3 chunks around (cx, cz): `layers` (block, first free y) from the bottom, air above, height
/// maps at the top of the last layer.
fn layered_chunks(dg: &DimGen, (cx, cz): (i32, i32), layers: &[(&str, i32)]) -> Vec<DecoChunk> {
    let b = &dg.blocks;
    let mut blocks = Vec::with_capacity((256 * dg.height) as usize);
    for &(name, top) in layers {
        let state = b.state_from_str(name).expect("layer block");
        blocks.resize((256 * (top - dg.min_y)) as usize, state);
    }
    blocks.resize((256 * dg.height) as usize, b.default_state(b.k.air));
    let ground = layers.last().expect("a layer").1 as i16;
    (0..9)
        .map(|i| {
            let mut c = DecoChunk::with_blocks(cx + i % 3 - 1, cz + i / 3 - 1, dg.min_y, dg.height, blocks.clone());
            c.heights = [[ground; 256]; 6];
            c
        })
        .collect()
}

fn region<'a>(dg: &'a DimGen, chunks: &'a mut [DecoChunk]) -> Region<'a> {
    let chunks: [&mut DecoChunk; 9] = chunks.iter_mut().collect::<Vec<_>>().try_into().expect("9 chunks");
    Region::new(chunks, &dg.blocks, dg.sea_level, dg.seed)
}

fn coded(bbox: BBox, data: CodedPiece) -> Piece {
    Piece::Coded { id: "test", bbox, data: Arc::new(data) }
}

/// Chunk of an old converted world being regenerated below y = 0: a structure born in a normal
/// neighbour only sees the regenerated band there. Above it nothing is written, and the piece must
/// not believe it placed something: a corridor marked as having its spawner would leave the next
/// chunk without one, a refused chest would keep its loot draw, and the untouched water of the old
/// chunk would receive ticks.
#[test]
fn pieces_in_a_converted_chunk_only_reach_the_regenerated_band() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(SEED));
    let (sg, t) = (dg.structures.clone().expect("structures"), dg.structure_terrain().expect("terrain"));
    let deco = dg.deco.clone().expect("decorator");
    let b = &dg.blocks;
    let structure = sg.defs.iter().position(|d| d.id == "minecraft:mineshaft").expect("mineshaft");
    for (y, reached) in [(-30, true), (2, false)] {
        let mut chunks = layered_chunks(&dg, (0, 0), &[("minecraft:stone", 80)]);
        chunks[4].retro = Some(Retro::default());
        // Water of the old chunk in a wall of the chest corridor.
        let wall = [8, y + 1, 5];
        let i = chunks[4].index(wall[0], wall[1], wall[2]);
        chunks[4].blocks[i] = b.default_state(b.k.water);
        let spider_placed = Arc::new(AtomicBool::new(false));
        let corridor = CodedPiece::MsCorridor {
            mesa: false,
            dir: Dir::South,
            rails: false,
            spider: true,
            sections: 1,
            spider_placed: spider_placed.clone(),
            depth: 1,
        };
        let chest_corridor = Arc::new(ShPiece {
            kind: ShKind::ChestHall,
            orient: Dir::South,
            door: Door::Opening,
            depth: 1,
            placed: Mutex::new(false),
        });
        let pieces = vec![
            coded(BBox::new([2, y, 2], [4, y + 2, 6]), corridor),
            coded(BBox::new([8, y, 4], [12, y + 4, 10]), CodedPiece::Stronghold(chest_corridor.clone())),
        ];
        let start =
            Start { structure, cx: 1, cz: 0, pieces, unread: Vec::new(), bbox: BBox::new([2, y, 2], [12, y + 4, 10]) };
        {
            let mut r = region(&dg, &mut chunks);
            let mut cx = Ctx::new(&mut r, &deco);
            let step = sg.defs[structure].step;
            place_step(&mut cx, &sg, t, &[(structure, vec![start])], step, &mut DecoRng::legacy(0), 1);
        }
        let c = &chunks[4];
        assert_eq!(spider_placed.load(Ordering::Relaxed), reached, "y {y}: spawner flag");
        assert_eq!(*chest_corridor.placed.lock().unwrap(), reached, "y {y}: chest flag");
        assert_eq!(c.be_data.len(), if reached { 2 } else { 0 }, "y {y}: {:?}", c.be_data);
        assert!(c.fluid_ticks.is_empty(), "y {y}: ticks on refused blocks {:?}", c.fluid_ticks);
        for (p, data) in &c.be_data {
            let block = match data {
                BeData::Spawner { .. } => b.k.spawner,
                _ => b.k.chest,
            };
            assert!(b.is(c.blocks[c.index(p[0], p[1], p[2])], block), "y {y}: {data:?} without its block at {p:?}");
        }
    }
}

/// Spawner flag of the piece, when it is a spider corridor of a mineshaft.
fn spider_flag(p: &Piece) -> Option<&AtomicBool> {
    let Piece::Coded { data, .. } = p else { return None };
    match &**data {
        CodedPiece::MsCorridor { spider: true, spider_placed, .. } => Some(spider_placed),
        _ => None,
    }
}

/// A spider corridor crosses chunk borders: once its spawner is placed and recorded in the
/// starting chunk, a new generator (restart, start cache cleared) takes the flag back, otherwise
/// the next chunk of the corridor receives a second spawner. A recorded "not placed" never
/// cancels a flag set since.
#[test]
fn corridor_spawner_flag_is_read_back_after_a_restart() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(SEED));
    let square = (-40..=40).flat_map(|x| (-40..=40).map(move |z| (x, z)));
    let (chunk, structure, piece) = square
        .filter_map(|(x, z)| {
            dg.structure_starts(x, z).iter().find_map(|s| {
                let piece = s.pieces.iter().position(|p| spider_flag(p).is_some())?;
                Some(((x, z), s.structure, piece))
            })
        })
        .next()
        .expect("a mineshaft with a spider corridor");
    let flag = |dg: &DimGen, set: Option<bool>| {
        let starts = dg.structure_starts(chunk.0, chunk.1);
        let start = starts.iter().find(|s| s.structure == structure).expect("same start");
        let flag = spider_flag(&start.pieces[piece]).expect("same corridor");
        if let Some(v) = set {
            flag.store(v, Ordering::Relaxed);
        }
        flag.load(Ordering::Relaxed)
    };
    let before = dg.structures_nbt(chunk.0, chunk.1);
    flag(&dg, Some(true));
    let after = dg.structures_nbt(chunk.0, chunk.1);
    let restore = |dg: &DimGen, saved: &Nbt| {
        let (sg, t) = (dg.structures.as_ref().unwrap(), dg.structure_terrain().unwrap());
        super::restore_placement_state(sg, chunk.0, chunk.1, t, &dg.blocks, saved);
    };
    restore(&dg, &before);
    assert!(flag(&dg, None), "flag set since cancelled by an older record");
    let restarted = dim(w, Some(SEED));
    restore(&restarted, &before);
    assert!(!flag(&restarted, None), "flag set from a record without spawner");
    restore(&restarted, &after);
    assert!(flag(&restarted, None), "recorded flag not read back");
}

/// Buried treasure: once the chest is placed, the piece's recorded box is the chest's block,
/// no longer the provisional height 90 of the start.
#[test]
fn buried_treasure_saves_the_position_of_its_chest() {
    let Some(w) = world_data() else { return };
    let dg = single_biome(w, SEED, "minecraft:beach");
    let sg = dg.structures.clone().expect("structures");
    let square = (-24..=24).flat_map(|x| (-24..=24).map(move |z| (x, z)));
    let start = square
        .filter_map(|(x, z)| {
            dg.structure_starts(x, z).iter().find(|s| sg.defs[s.structure].id == "minecraft:buried_treasure").cloned()
        })
        .next()
        .expect("buried treasure in a beach world");
    let origin = (start.cx, start.cz);
    let mut chunks = layered_chunks(&dg, origin, &[("minecraft:stone", 60), ("minecraft:sand", 64)]);
    chunks[4].structures = Some(dg.structures_nbt(origin.0, origin.1));
    let saved_box = |c: &DecoChunk| {
        let starts = c.structures.as_ref().and_then(|s| s.get("starts")).expect("starts");
        let children = starts.get("minecraft:buried_treasure").and_then(|s| s.get("Children"));
        let Some(Nbt::List(children)) = children else { panic!("treasure missing: {starts:?}") };
        let Some(Nbt::IntArray(b)) = children[0].get("BB") else { panic!("box missing") };
        b.clone()
    };
    let (x, z) = (origin.0 * 16 + 9, origin.1 * 16 + 9);
    assert_eq!(saved_box(&chunks[4]), [x, 90, z, x, 90, z], "before the placement");
    let deco = dg.deco.clone().expect("decorator");
    {
        let mut r = region(&dg, &mut chunks);
        let mut cx = Ctx::new(&mut r, &deco);
        let min = [origin.0 * 16, dg.min_y + 1, origin.1 * 16];
        let zone = BBox::new(min, [min[0] + 15, dg.min_y + dg.height - 1, min[2] + 15]);
        place_start_zone(&mut cx, &sg, &start, &mut DecoRng::legacy(5), zone, false, None);
    }
    let c = &mut chunks[4];
    let chest = c.be_data.iter().map(|(p, _)| *p).next().expect("chest placed");
    assert_eq!(chest, [x, 60, z], "chest on the first stone");
    dg.refresh_placement_state(c);
    assert_eq!(saved_box(c), [x, 60, z, x, 60, z], "after the placement");
}

/// A template with entities only places nothing when its entities are ignored: the placement is
/// then refused, and it succeeds when they are placed.
#[test]
fn template_without_blocks_needs_its_entities_placed() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(SEED));
    let stand = Nbt::Compound(vec![("id".into(), Nbt::String("minecraft:armor_stand".into()))]);
    let t = Template {
        size: [1, 1, 1],
        palettes: vec![Vec::new()],
        cats: vec![[0, 0]],
        jigsaws: vec![Vec::new()],
        entities: vec![TEntity { pos: [0.5, 0.0, 0.5], block_pos: [0, 0, 0], nbt: stand }],
    };
    for (entities, placed) in [(None, false), (Some(None), true)] {
        let mut chunks = layered_chunks(&dg, (0, 0), &[("minecraft:stone", 64)]);
        let s = Placing {
            mirror: Mirror::None,
            rot: Rot::None,
            pivot: [0, 0, 0],
            bbox: None,
            procs: Vec::new().into(),
            waterlog: true,
            seed: None,
            shared: false,
            known_shape: true,
            entities,
        };
        let done = {
            let mut r = region(&dg, &mut chunks);
            let (tr, at) = (&w.templates.transforms, [8, 70, 8]);
            place_template(&mut r, &dg.blocks, tr, 1, &t, at, at, &s, &mut DecoRng::legacy(1), 2)
        };
        assert_eq!((done, chunks[4].entities.len()), (placed, usize::from(placed)));
    }
}

/// Flat world whose structure list is a tag: the tag file read with the generation data gives the
/// sets to keep (without it, the list came out empty and the world had no structure at all).
#[test]
fn flat_world_keeps_the_sets_of_a_tag_file() {
    let Some(w) = world_data() else { return };
    let root = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-flat-set-tag-{}", std::process::id())));
    let folder = root.join("data/minecraft/tags/worldgen/structure_set");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("only_villages.json"), r#"{"values":["minecraft:villages"]}"#).unwrap();
    // A folder without any feature is refused as decoration data.
    let features = root.join("data/minecraft/worldgen/feature");
    std::fs::create_dir_all(&features).unwrap();
    std::fs::write(features.join("any.json"), "{}").unwrap();
    let data = DecorData::from_dir(&root).unwrap();
    let mut dg = dim(w, None);
    let sg = Arc::get_mut(dg.structures.as_mut().expect("structures")).expect("generator not shared");
    assert_eq!(sg.sets.len(), 2, "strongholds and villages of the classic flat world");
    sg.keep_flat_sets(&data, Some(&["#only_villages".to_owned()]));
    let kept: Vec<&str> = sg.sets.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(kept, ["minecraft:villages"]);
}
