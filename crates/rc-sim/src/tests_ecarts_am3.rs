//! Old worlds met by the server: chunks saved without their light, portals and points of interest
//! of chunks the conversion left unfinished. The terrain around old chunks: `old_chunks_tests.rs`.
//! The 26.3 data cache and the client jar are required (absent: FAILURE).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_client::Event;
use rc_proto::nbt::Nbt;

use crate::blocks::{P, flag};
use crate::dims::OVERWORLD;
use crate::newworld::{NewWorld, Preset, create_world};
use crate::poi::{Occupancy, PoiType};
use crate::portal_tests::{open_world, open_world_session};
use crate::server::Server;
use crate::{nbtio, storage};

/// A flat world (ground at -61) in a folder of its own.
fn flat_world(tag: &str) -> (Server, PathBuf) {
    let data = Arc::new(rc_testdata::version_data().expect("26.3 version data missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-am3-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = 3;
    w.preset = Preset::Flat;
    create_world(&dir, &data, &w).expect("world creation");
    (open_world(&dir, data), dir)
}

/// Saves and closes the world, changes its files, then opens it again.
fn reopened(mut s: Server, dir: &Path, change: impl FnOnce(&Path)) -> Server {
    s.stop_gen();
    s.stop_parked();
    s.save(true);
    let data = s.data.clone();
    drop(s);
    change(dir);
    open_world(dir, data)
}

fn put(s: &mut Server, at: P, block: &str) {
    let state = s.default_state(block);
    s.set_block(at, state, flag::ALL);
    assert_eq!(s.get(at), state, "{block} at {at:?}");
}

fn square(from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
    (from.0..=to.0).flat_map(|x| (from.1..=to.1).map(move |z| (x, z))).collect()
}

/// Rewrites the saved chunk `c` of the Overworld.
fn rewrite(dir: &Path, c: (i32, i32), change: impl FnOnce(&mut Nbt)) {
    let path = crate::world::dimension_dir(dir, OVERWORLD).join("region").join(crate::region::region_name(c.0, c.1));
    let bytes = crate::old_world_tests::read_raw(&path, c).expect("saved chunk");
    let mut root = nbtio::parse_root(&bytes).expect("chunk");
    change(&mut root);
    crate::old_world_tests::write_raw(&path, c, &root);
}

fn is_marked_lit(s: &Server, c: (i32, i32)) -> bool {
    let chunk = s.chunks[&c].as_ref().expect("loaded chunk");
    chunk.light_on && nbtio::int(&chunk.root, "isLightOn") == Some(1)
}

/// A dark hall under a roof, torches on both sides of a chunk border and at the corner of four
/// chunks.
fn build_hall(s: &mut Server) {
    s.load_now(&square((60, 60), (67, 65)));
    for x in 62 * 16..66 * 16 {
        for z in 62 * 16..64 * 16 {
            put(s, [x, -50, z], "minecraft:stone");
        }
    }
    for at in [[63 * 16 - 1, -60, 62 * 16 + 8], [64 * 16, -60, 63 * 16], [65 * 16 + 5, -55, 63 * 16 + 15]] {
        put(s, [at[0], at[1] - 1, at[2]], "minecraft:stone");
        put(s, at, "minecraft:glowstone");
    }
    for _ in 0..3 {
        s.game_tick();
        s.tick += 1;
    }
    s.poll_gen();
}

/// Sky and block light of the hall and of what surrounds it.
fn light_of_the_hall(s: &Server) -> Vec<(i32, i32)> {
    let mut light = Vec::new();
    for x in 61 * 16 + 8..66 * 16 + 8 {
        for z in 61 * 16 + 8..64 * 16 + 8 {
            for y in -61..-44 {
                light.push((s.light_at([x, y, z], true), s.light_at([x, y, z], false)));
            }
        }
    }
    light
}

/// "Optimize World" with the cached data erased removes the light of every chunk: the game lights
/// them again when it reads them. Before, the world stayed as dark as the empty sheets say (full
/// sky light everywhere, underground included, no light from any block).
#[test]
fn light_erased_from_the_files_is_computed_again() {
    let (mut s, dir) = flat_world("erased-light");
    build_hall(&mut s);
    let before = light_of_the_hall(&s);
    assert!(before.contains(&(0, 15)) && before.contains(&(15, 0)), "a hall lit by its own blocks");
    let mut s = reopened(s, &dir, |dir| {
        let (_, work) = storage::refresh_level(dir, None, crate::packs::OpenRules::default()).expect("level.dat");
        storage::optimize(dir, true, &work);
        rewrite(dir, (63, 62), |root| assert!(root.get("isLightOn").is_none(), "light not erased"));
    });
    s.load_now(&square((60, 60), (67, 65)));
    assert_eq!(light_of_the_hall(&s), before);
    assert!(is_marked_lit(&s, (63, 62)) && s.chunks[&(63, 62)].as_ref().is_some_and(|c| c.dirty), "to be saved lit");
    // Kept from then on.
    let mut s = reopened(s, &dir, |dir| {
        rewrite(dir, (63, 62), |root| assert_eq!(nbtio::int(root, "isLightOn"), Some(1), "saved without its mark"));
    });
    s.load_now(&square((60, 60), (67, 65)));
    assert_eq!(light_of_the_hall(&s), before);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Removes the light of a loaded chunk, as a conversion leaves it.
fn darken(s: &mut Server, c: (i32, i32)) {
    let chunk = s.chunks.get_mut(&c).and_then(Option::as_mut).expect("loaded chunk");
    chunk.light_on = false;
    nbtio::remove(&mut chunk.root, "isLightOn");
    for sheet in chunk.sky.iter_mut().chain(chunk.block.iter_mut()) {
        *sheet = None;
    }
    chunk.dirty = false;
}

/// A chunk whose neighbour is not there yet is lit with what is known, without the mark that would
/// make it final; the neighbour's arrival completes it, for the players who hold it too.
#[test]
fn a_chunk_lit_without_its_neighbour_is_lit_again_when_it_comes() {
    let (s, dir) = flat_world("missing-neighbour");
    let data = s.data.clone();
    drop(s);
    let (mut s, session) = open_world_session(&dir, data);
    build_hall(&mut s);
    let before = light_of_the_hall(&s);
    // The torch at the border of (62, 62) reaches (63, 62).
    let lit_from_the_west = [63 * 16, -60, 62 * 16 + 8];
    assert_eq!(s.light_at(lit_from_the_west, false), 14);
    let west = s.chunks.remove(&(62, 62)).expect("loaded chunk");
    darken(&mut s, (63, 62));
    s.light_unlit_chunks(&[(63, 62)]);
    assert!(!is_marked_lit(&s, (63, 62)), "final light without a neighbour");
    assert!(s.light_at(lit_from_the_west, false) < 14);
    assert_eq!(s.light_at([64 * 16 - 1, -60, 63 * 16 - 1], false), 13, "light of the chunks that are there");
    s.chunks.insert((62, 62), west);
    while session.events.try_recv().is_ok() {}
    s.sent.insert((63, 62));
    s.light_unlit_chunks(&[(62, 62)]);
    assert!(is_marked_lit(&s, (63, 62)));
    assert_eq!(light_of_the_hall(&s), before);
    let mut told = std::iter::from_fn(|| session.events.try_recv().ok());
    assert!(told.any(|e| matches!(e, Event::LightUpdate { x: 63, z: 62, .. })), "the client keeps the first light");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The light of a chunk lit when it is read crosses into the neighbours that kept theirs, and only
/// it: the rest of their light is not computed again.
#[test]
fn a_lit_neighbour_receives_the_light_that_crosses_the_border() {
    let (mut s, dir) = flat_world("lit-neighbour");
    build_hall(&mut s);
    let from_the_east = [64 * 16 - 1, -60, 63 * 16 - 1];
    assert_eq!(s.light_at(from_the_east, false), 13);
    darken(&mut s, (62, 62));
    let east = s.chunks.get_mut(&(63, 62)).and_then(Option::as_mut).expect("loaded chunk");
    east.block.fill(None);
    s.light_unlit_chunks(&[(62, 62)]);
    let row = |x: i32| s.light_at([63 * 16 + x, -60, 62 * 16 + 8], false);
    assert_eq!((0..8).map(row).collect::<Vec<_>>(), [14, 13, 12, 11, 10, 9, 8, 7]);
    assert_eq!(s.light_at(from_the_east, false), 0, "computed again as a whole");
    assert!(is_marked_lit(&s, (62, 62)));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The light a neighbour was saved with stays out of a chunk lit when it is read: a dark seam next
/// to its torch and under the edge of a roof, until a block changes there.
#[test]
fn the_saved_light_of_a_neighbour_leaves_a_dark_seam_until_a_block_changes() {
    let (mut s, dir) = flat_world("dark-seam");
    build_hall(&mut s);
    // A small roof over the border of (61, 62): its cells get the sky from the west only.
    let under_roof = [61 * 16, -60, 62 * 16 + 8];
    for (x, z) in (0..6).flat_map(|x| (3..14).map(move |z| (x, z))) {
        put(&mut s, [61 * 16 + x, -58, 62 * 16 + z], "minecraft:stone");
        if x == 5 || z == 3 || z == 13 {
            put(&mut s, [61 * 16 + x, -59, 62 * 16 + z], "minecraft:stone");
            put(&mut s, [61 * 16 + x, -60, 62 * 16 + z], "minecraft:stone");
        }
    }
    for _ in 0..3 {
        s.game_tick();
        s.tick += 1;
    }
    let beside_torch = [63 * 16, -60, 62 * 16 + 8];
    assert_eq!((s.light_at(beside_torch, false), s.light_at(under_roof, true)), (14, 14));
    let west_of_torch = [63 * 16 - 1, -60, 62 * 16 + 8];
    let mut s = reopened(s, &dir, |dir| {
        for c in [(61, 62), (63, 62)] {
            rewrite(dir, c, |root| nbtio::remove(root, "isLightOn"));
        }
    });
    s.load_now(&square((60, 60), (67, 65)));
    assert!(is_marked_lit(&s, (63, 62)) && is_marked_lit(&s, (61, 62)), "not lit");
    assert_eq!(s.light_at(west_of_torch, false), 15, "the neighbour keeps its light");
    assert_eq!(s.light_at(beside_torch, false), 0, "saved light of the blocks crossed the border");
    assert_eq!(s.light_at(under_roof, true), 0, "saved light of the sky crossed the border");
    assert_eq!(s.light_at([61 * 16 + 8, -60, 62 * 16 + 1], true), 15, "open sky of the chunk itself");
    // A block placed on the seam then broken lets the light of the neighbour in.
    for block in ["minecraft:stone", "minecraft:air"] {
        for at in [beside_torch, under_roof] {
            put(&mut s, at, block);
        }
        for _ in 0..3 {
            s.game_tick();
            s.tick += 1;
        }
    }
    assert_eq!((s.light_at(beside_torch, false), s.light_at(under_roof, true)), (14, 14), "still dark");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a block adds to a neighbour read with its light, while the chunk still waits for another
/// one, stays in the chunk when that one comes; the light the neighbour was read with stays out,
/// but for the cells where it went down in between.
#[test]
fn light_added_next_to_an_incomplete_chunk_is_kept_when_it_is_completed() {
    let (mut s, dir) = flat_world("added-light");
    build_hall(&mut s);
    // Torches of the west neighbour at the border: the one of the hall, and one to be put out for a
    // while. In between, a wall keeps the lights apart.
    let read = [63 * 16 - 1, -60, 62 * 16 + 8];
    let put_out = [63 * 16 - 1, -60, 63 * 16 + 8];
    let added = [63 * 16 - 1, -60, 63 * 16 - 1];
    put(&mut s, put_out, "minecraft:glowstone");
    for z in [63 * 16 - 4, 63 * 16 + 3] {
        for (x, y) in (-16..16).flat_map(|x| (-60..-50).map(move |y| (x, y))) {
            put(&mut s, [63 * 16 + x, y, z], "minecraft:stone");
        }
    }
    let ticks = |s: &mut Server| {
        for _ in 0..3 {
            s.game_tick();
            s.tick += 1;
        }
    };
    ticks(&mut s);
    let mut s = reopened(s, &dir, |dir| {
        for z in [62, 63] {
            rewrite(dir, (63, z), |root| nbtio::remove(root, "isLightOn"));
        }
    });
    // Every neighbour of the two unlit chunks but those of the east.
    let east = [(64, 61), (64, 62), (64, 63), (64, 64)];
    let there: Vec<_> = square((60, 60), (67, 65)).into_iter().filter(|c| !east.contains(c)).collect();
    s.load_now(&there);
    let beside = |s: &Server, at: P| s.light_at([at[0] + 1, at[1], at[2]], false);
    assert!(!is_marked_lit(&s, (63, 62)) && !is_marked_lit(&s, (63, 63)), "final light without a neighbour");
    assert_eq!([read, put_out].map(|at| beside(&s, at)), [0, 0], "saved light crossed the border");
    put(&mut s, added, "minecraft:glowstone");
    put(&mut s, put_out, "minecraft:stone");
    ticks(&mut s);
    put(&mut s, put_out, "minecraft:glowstone");
    ticks(&mut s);
    assert_eq!([added, put_out].map(|at| beside(&s, at)), [14, 14], "light of the changed blocks");
    s.load_now(&east);
    assert!(is_marked_lit(&s, (63, 62)) && is_marked_lit(&s, (63, 63)), "not lit");
    assert_eq!([added, put_out].map(|at| beside(&s, at)), [14, 14], "lost when the last neighbour came");
    assert_eq!(beside(&s, read), 0, "the light it was read with came in");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The surface of a world of before 1.18 is left at the first step of the generation, its blocks
/// kept: a player who comes back from the Nether finds the old portal, no second one is built.
#[test]
fn portals_of_unfinished_chunks_are_found() {
    let (mut s, dir) = flat_world("old-portal");
    let (at, exit) = ([1040, 70, 980], [1000, 70, 1000]);
    s.load_now(&[(65, 61)]);
    for p in (0..2).flat_map(|w| (0..3).map(move |h| [at[0] + w, at[1] + h, at[2]])) {
        let state = s.default_state("minecraft:nether_portal");
        s.set_block(p, state, flag::CLIENTS | flag::KNOWN_SHAPE);
    }
    let mut s = reopened(s, &dir, |dir| {
        rewrite(dir, (65, 61), |root| {
            let step = Nbt::Compound(vec![("target_status".into(), Nbt::String("minecraft:spawn".into()))]);
            nbtio::set(root, "Status", Nbt::String("minecraft:empty".into()));
            nbtio::set(root, "below_zero_retrogen", step);
        });
    });
    assert_eq!(s.find_closest_portal(exit, false), Some(at));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Points of interest rebuilt from the blocks: walked along x, then up, then along z; and what was
/// recorded where there still is one is kept as it was, even if the block became another one.
#[test]
fn rebuilt_points_of_interest_keep_their_records_and_the_order_of_the_game() {
    let (mut s, dir) = flat_world("poi");
    let c = (62, 62);
    s.load_now(&[c]);
    // Same section, one column: the higher one is first along z.
    let (first, second) = ([1000, -50, 1001], [1000, -60, 1002]);
    let changed = [1003, -60, 1003];
    for at in [first, second] {
        put(&mut s, at, "minecraft:composter");
    }
    put(&mut s, changed, "minecraft:lectern");
    let mut s = reopened(s, &dir, |dir| {
        let path = crate::world::dimension_dir(dir, OVERWORLD).join("poi").join(crate::region::region_name(c.0, c.1));
        let old = crate::old_world_tests::snbt(&format!(
            r#"{{DataVersion: {}, Sections: {{"-4": {{Valid: 0b, Records: [
                {{pos: [I; {}, {}, {}], type: "minecraft:farmer", free_tickets: 0}}]}}}}}}"#,
            crate::chunk::DATA_VERSION, changed[0], changed[1], changed[2]
        ));
        crate::old_world_tests::write_raw(&path, c, &old);
    });
    s.load_now(&[c]);
    let farmer = |t: PoiType| t == PoiType::Farmer;
    let found = s.poi_in_range(farmer, [1000, -55, 1001], 12, Occupancy::Any);
    let found: Vec<(P, i32)> = found.iter().map(|r| (r.pos, r.free)).collect();
    assert!(found.len() == 3 && found.contains(&(changed, 0)), "record of the changed block lost: {found:?}");
    let s = reopened(s, &dir, |dir| {
        let path = crate::world::dimension_dir(dir, OVERWORLD).join("poi").join(crate::region::region_name(c.0, c.1));
        let saved = nbtio::parse_root(&crate::old_world_tests::read_raw(&path, c).expect("saved")).expect("compound");
        let section = saved.get("Sections").and_then(|s| s.get("-4")).expect("section");
        let at = |r: &Nbt| match r.get("pos") {
            Some(Nbt::IntArray(p)) => [p[0], p[1], p[2]],
            _ => panic!("record without a position"),
        };
        let order: Vec<P> = nbtio::list(section.get("Records")).iter().map(at).collect();
        assert_eq!(order, [first, second, changed]);
    });
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A block placed in the terrain of an older version, further than two chunks from the edge of the
/// explored part, reaches the generation: the new terrain blends into what was built there. Before,
/// it saw it after the next save only.
#[test]
fn blocks_placed_in_old_terrain_reach_the_generation() {
    let (mut s, dir) = flat_world("placed");
    // The 25 chunks around `inside`, and nothing further.
    let inside = (62, 62);
    s.load_now(&square((60, 60), (64, 64)));
    let sent = |s: &Server| s.generator.as_ref().expect("generation").block_changes.last_sent();
    s.send_block_changes_to_generator();
    let before = sent(&s);
    let at = [inside.0 * 16 + 8, -50, inside.1 * 16 + 8];
    put(&mut s, at, "minecraft:gold_block");
    s.send_block_changes_to_generator();
    assert_eq!(sent(&s), before, "terrain of this version");
    let c = s.chunks.get_mut(&inside).and_then(Option::as_mut).expect("loaded");
    let bounds = [("min_section".into(), Nbt::Int(-4)), ("max_section".into(), Nbt::Int(20))];
    nbtio::set(&mut c.root, "blending_data", Nbt::Compound(bounds.into()));
    put(&mut s, at, "minecraft:stone");
    s.send_block_changes_to_generator();
    assert_eq!(sent(&s), before + 1, "terrain of an older version");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
