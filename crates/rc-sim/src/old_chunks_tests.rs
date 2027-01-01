//! New terrain next to old chunks, and the parts an old chunk still lacks: a world of 26.2 (every
//! chunk of it is an old one) or of before 1.18 (nothing below 0), written by hand around chunks
//! asked from the generation thread. The 26.3 data cache and the client jar are required.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_worldgen::decor_region::Hm;

use super::*;
use crate::chunk::Chunk;
use crate::generation::DecorOrder;
use crate::generation::inflight_tests::{template, worker_in, worker_of};
use crate::nbtio;

struct World {
    data: Arc<rc_data::VersionData>,
    template: PathBuf,
    biomes: Vec<String>,
    dir: PathBuf,
    /// The template goes with the first world.
    first: bool,
}

impl World {
    fn new(tag: usize) -> World {
        let (data, template, biomes) = template(tag).expect("game data missing (rc-data cache and client jar)");
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-am3-old-{tag}-{}", std::process::id())));
        World { data, template, biomes, dir, first: true }
    }

    /// The same world settings in another folder.
    fn copy(&self, name: &str) -> World {
        let dir = rc_testdata::scratch(self.dir.with_extension(name));
        World { data: self.data.clone(), template: self.template.clone(), biomes: self.biomes.clone(), dir, first: false }
    }

    fn worker(&self) -> (Worker, crossbeam_channel::Receiver<Out>) {
        worker_in(&self.data, &self.template, &self.biomes, &self.dir)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        if self.first {
            let _ = std::fs::remove_dir_all(&self.template);
        }
    }
}

fn compound(fields: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.into())
}

/// Bounds of the terrain an old version made, in sections.
fn old_terrain(from: i32, to: i32) -> (&'static str, Nbt) {
    ("blending_data", compound(&[("min_section", Nbt::Int(from)), ("max_section", Nbt::Int(to))]))
}

/// Writes the chunk `at`: stone from `bottom` up to `top`, under grass, with `fields` over what the
/// generation would save.
fn write_plateau(w: &Worker, dir: &Path, at: (i32, i32), (bottom, top): (i32, i32), fields: &[(&str, Nbt)]) -> DecoChunk {
    let b = &w.dg.blocks;
    let mut c = DecoChunk::new(at.0, at.1, w.height.min_y, w.height.sections as i32 * 16);
    let (stone, grass) = ["stone", "grass_block"].map(|n| b.state_from_str(&format!("minecraft:{n}")).expect("block")).into();
    c.blocks.fill(b.default_state(b.k.air));
    for z in 0..16 {
        for x in 0..16 {
            for y in bottom..=top {
                let i = c.index(x, y, z);
                c.blocks[i] = if y == top { grass } else { stone };
            }
        }
    }
    c.prime_final_heightmaps(b);
    let mut root = w.conv().proto_nbt(&c, "minecraft:full", 0, &[]);
    // The height maps an old chunk lacks are computed from its blocks.
    nbtio::remove(&mut root, "Heightmaps");
    for (key, value) in fields {
        nbtio::set(&mut root, key, value.clone());
    }
    let path =
        crate::world::dimension_dir(dir, &w.dim_name).join("region").join(crate::region::region_name(at.0, at.1));
    crate::old_world_tests::write_raw(&path, at, &root);
    c
}

/// Surface of the terrain of a chunk the thread holds, before its decoration, by column.
fn relief(w: &Worker, at: (i32, i32)) -> [i16; 256] {
    w.chunk(at).expect("chunk held").heights[Hm::OceanFloorWg as usize]
}

fn full(outs: &[Out], at: (i32, i32)) -> &Chunk {
    let of = |o: &'_ Out| matches!(o, Out::Full(c, _) if (c.x, c.z) == at);
    match outs.iter().find(|o| of(o)) {
        Some(Out::Full(c, _)) => c,
        _ => panic!("chunk {at:?} not made"),
    }
}

/// A plateau of 26.2 at 180 blocks: the new terrain starts at its height and goes back to its own
/// within the reach of the blending; further, nothing changes. Before, a cliff cut the world where
/// the explored part ended.
#[test]
fn new_terrain_meets_the_old_one() {
    let world = World::new(81);
    let plain = world.copy("plain");
    let far = (11, 0);
    let targets = [(1, 0), (4, 0), far];
    let (mut without, rx) = plain.worker();
    without.process(&targets);
    let far_plain = full(&rx.try_iter().collect::<Vec<_>>(), far).encode(&world.data, without.states(), without.height, 0);
    assert!(without.old_chunks.as_ref().is_some_and(|old| old.old.is_empty() && !targets.iter().any(|&p| old.near(p))));

    let (mut w, rx) = world.worker();
    for z in -2..=2 {
        write_plateau(&w, &world.dir, (0, z), (-60, 180), &[old_terrain(-4, 20)]);
    }
    w.process(&targets);
    let outs: Vec<Out> = rx.try_iter().collect();
    let (new, natural) = (relief(&w, (1, 0)), relief(&without, (1, 0)));
    for z in 0..16 {
        let (new, natural) = (new[z * 16], natural[z * 16]);
        assert!((new - 181).abs() <= 8, "first row at {new}, the plateau at 181 (in a new world: {natural})");
        assert!(natural < 150, "the seed of the test has mountains there: {natural}");
    }
    let mean = |heights: [i16; 256]| heights.iter().map(|&h| i32::from(h)).sum::<i32>() / 256;
    let (near, middle) = (mean(relief(&w, (1, 0))), mean(relief(&w, (4, 0))));
    let there = mean(relief(&without, (4, 0)));
    assert!(near > middle && middle > there, "slope {near}, {middle}, {there} in a new world");
    assert_eq!(full(&outs, far).encode(&world.data, w.states(), w.height, 0), far_plain, "a chunk out of reach");
    // The heights read leave for the old chunk the server holds.
    let sent = outs.iter().find_map(|o| if let Out::OldHeights(list) = o { Some(list) } else { None });
    let (_, heights) = sent.and_then(|l| l.iter().find(|(p, _)| *p == (0, 0))).expect("heights of the old chunk");
    // North and south of it are old chunks too: only the columns of the other two sides are read.
    assert_eq!(heights.iter().filter(|&&h| h == 180.0).count(), 8, "{heights:?}");
}

/// A world of 26.3 is bordered by chunks which only have their biomes: the terrain made there now is
/// theirs, not that of the biomes this version draws, and the next chunks see them.
#[test]
fn a_chunk_with_only_its_biomes_keeps_them() {
    let world = World::new(87);
    let (mut w, _rx) = world.worker();
    let cherry = compound(&[("palette", Nbt::List(vec![text("minecraft:cherry_grove")]))]);
    let sections = (-4..20).map(|y| compound(&[("Y", Nbt::Byte(y)), ("biomes", cherry.clone())])).collect();
    let fields = [
        ("DataVersion", Nbt::Int(5023)),
        ("status", Nbt::String(String::new())),
        ("Status", text("minecraft:biomes")),
        ("sections", Nbt::List(sections)),
    ];
    write_plateau(&w, &world.dir, (0, 0), (-60, 60), &fields);
    w.process(&[(0, 0)]);
    let cherry = w.dg.biome_names.iter().position(|n| n == "minecraft:cherry_grove").expect("biome") as u16;
    let of = |p| &w.chunk(p).expect("chunk held").biomes;
    assert!(of((0, 0)).iter().all(|&b| b == cherry), "biomes drawn again");
    assert!(!of((1, 0)).contains(&cherry), "the next chunk has its own");
    // Those of its blocks close to the border come from both.
    let next = &w.chunk((1, 0)).expect("chunk held").block_biomes;
    let seen = next.iter().flatten().filter(|s| (0..4096).any(|i| s.get(i) == cherry)).count();
    assert!(seen > 12, "{seen} sections of the next chunk with a block of cherry grove");
    assert!(relief(&w, (0, 0)).iter().any(|&h| h != 61), "terrain made");
}

/// The relief around old chunks does not depend on what was asked first, nor in how many batches.
#[test]
fn batches_do_not_change_the_blending() {
    let world = World::new(82);
    let run = |name: &str, order: DecorOrder, batches: &[&[(i32, i32)]]| {
        let world = world.copy(name);
        let (mut w, _rx) = world.worker();
        w.order = order;
        for (x, top) in [(0, 150), (1, 90)] {
            write_plateau(&w, &world.dir, (x, x), (-60, top), &[old_terrain(-4, 20)]);
        }
        for batch in batches {
            w.process(batch);
        }
        [(1, 0), (0, 1), (2, 1), (2, 2)].map(|p| (relief(&w, p), w.chunk(p).expect("chunk held").biomes.clone()))
    };
    let one = run("one", DecorOrder::Classes, &[&[(1, 0), (0, 1), (2, 1), (2, 2)]]);
    let several = run("several", DecorOrder::Sequential, &[&[(2, 2)], &[(0, 1)], &[(2, 1), (1, 0)]]);
    assert!(one == several);
}

/// A chunk of before 1.18 left at the step `target` of its generation, `plateau` being its terrain.
fn write_before_1_18(w: &Worker, dir: &Path, at: (i32, i32), target: &str, more: &[(&str, Nbt)]) -> DecoChunk {
    let mut fields = vec![
        ("status", text("minecraft:empty")),
        ("retrogen", crate::old_world_tests::below_zero_retrogen(target)),
        ("InhabitedTime", Nbt::Long(1234)),
        ("UpgradeData", compound(&[("Sides", Nbt::Byte(-1))])),
    ];
    fields.extend(more.iter().cloned());
    write_plateau(w, dir, at, (0, 100), &fields)
}

/// What the old version had left to do is done, and nothing else: a finished chunk only gets what
/// lies below 0, without any animal; one that had its terrain alone is decorated over its whole
/// height; one that had its biomes alone gets a new terrain under them. Time spent there and data
/// still to be upgraded stay. Before, all of them were treated as finished ones, with new animals.
#[test]
fn old_chunks_are_completed_from_the_step_they_had_reached() {
    let world = World::new(83);
    let (mut w, rx) = world.worker();
    let dir = &world.dir;
    let area = || old_terrain(0, 16);
    let (finished, decorated, bare, biomes_only) = ((0, 0), (8, 0), (16, 0), (24, 0));
    let before = write_before_1_18(&w, dir, finished, "minecraft:spawn", &[area()]);
    write_before_1_18(&w, dir, decorated, "minecraft:features", &[area()]);
    write_before_1_18(&w, dir, bare, "minecraft:terrain", &[area()]);
    // Its blocks were erased by the conversion, not its biomes.
    let cherry = compound(&[("palette", Nbt::List(vec![text("minecraft:cherry_grove")]))]);
    let sections = (0..16).map(|y| compound(&[("Y", Nbt::Byte(y)), ("noise_biomes", cherry.clone())])).collect();
    write_before_1_18(&w, dir, biomes_only, "minecraft:biomes", &[("sections", Nbt::List(sections))]);
    let all = [finished, decorated, bare, biomes_only];
    // Around them, finished ones: nothing new grows over the border.
    for (x, z) in all.iter().flat_map(|p| AROUND.map(|d| (p.0 + d.0, p.1 + d.1))) {
        write_before_1_18(&w, dir, (x, z), "minecraft:spawn", &[area()]);
    }
    // One more by itself, new chunks all around.
    let lone = (40, 0);
    write_before_1_18(&w, dir, lone, "minecraft:terrain", &[area()]);
    w.process(&[finished, decorated, bare, biomes_only, lone]);
    let outs: Vec<Out> = rx.try_iter().collect();
    let populated: Vec<(i32, i32)> =
        outs.iter().filter_map(|o| if let Out::Populated(p) = o { Some(*p) } else { None }).collect();
    assert_eq!(populated, [finished], "chunks without first animals");
    for p in all {
        let c = full(&outs, p);
        assert_eq!(c.inhabited_time, 1234, "{p:?}");
        assert!(c.root.get("UpgradeData").is_some() && c.root.get("retrogen").is_none(), "{p:?}");
        assert_eq!(c.root.get("blending_data").is_some(), p != biomes_only, "{p:?}");
    }
    // Blocks above the old bedrock that are not those of the plateau.
    let blocks = |p| &w.chunk(p).expect("chunk held").blocks;
    let from = before.index(0, 5, 0);
    let changed = |p| blocks(p)[from..].iter().zip(&before.blocks[from..]).filter(|(a, b)| a != b).count();
    assert_eq!((changed(finished), changed(decorated)), (0, 0), "a decorated chunk is not decorated again");
    assert!((1..20_000).contains(&changed(bare)), "{} blocks of decoration", changed(bare));
    let air = w.dg.blocks.default_state(w.dg.blocks.k.air);
    for p in all {
        let band = &blocks(p)[..before.index(0, 0, 0)];
        let solid = band.iter().filter(|&&s| s != air).count();
        assert!(solid * 10 > band.len() * 7, "{p:?}: {solid} blocks below 0");
    }
    let c = w.chunk(biomes_only).expect("chunk held");
    assert!(blocks(biomes_only)[before.index(0, 0, 0)..].iter().filter(|&&s| s != air).count() > 256 * 40, "no terrain above 0");
    let cherry = w.dg.biome_names.iter().position(|n| n == "minecraft:cherry_grove").expect("biome") as u16;
    assert!(c.biomes[16 * 16..16 * 80].iter().all(|&b| b == cherry), "old biomes changed");
    // Its heights leave with a chunk that comes out of the thread; none is read between old chunks.
    let heights = |p| nbtio::list(full(&outs, p).root.get("blending_data").and_then(|d| d.get("heights"))).to_vec();
    assert_eq!((heights(lone), heights(bare)), (vec![Nbt::Float(100.0); 16], Vec::new()));
    // The heights read on its edges are saved with an old chunk, and are no reason to save it.
    let mut c = full(&outs, finished).clone();
    c.dirty = false;
    write_old_heights(&mut c, &[70.0; 16]);
    let data = c.root.get("blending_data").expect("old terrain");
    assert_eq!(nbtio::list(data.get("heights")), vec![Nbt::Float(70.0); 16]);
    assert_eq!((nbtio::int(data, "max_section"), c.dirty), (Some(16), false));
    let mut c = full(&outs, biomes_only).clone();
    write_old_heights(&mut c, &[70.0; 16]);
    assert!(c.root.get("blending_data").is_none(), "no old terrain there any more");
}

/// The bottom of an old terrain is solid: what is made under it closes right below 0.
#[test]
fn the_part_below_zero_joins_the_old_bottom() {
    let world = World::new(84);
    let (mut w, rx) = world.worker();
    let air = w.dg.blocks.default_state(w.dg.blocks.k.air);
    let empty = |c: &DecoChunk| c.blocks[c.index(0, -3, 0)..c.index(0, 0, 0)].iter().filter(|&&s| s == air).count();
    // The first chunk with a cave there when it is made without its old terrain.
    let alone = |x: i32| {
        write_before_1_18(&w, &world.dir, (x, 0), "minecraft:spawn", &[old_terrain(0, 16)]);
        let raw = w.dim.read_raw("region", &[(x, 0)]).pop().and_then(|(_, r)| r.ok().flatten()).expect("saved");
        let (old, _, _) = w.conv().from_nbt(&raw).expect("readable");
        empty(&w.dg.retro_terrain(&old, None).expect("completed"))
    };
    let (x, alone) = (0..200).map(|x| (x, alone(x))).find(|&(_, n)| n > 250).expect("a cave under y = 0");
    w.process(&[(x, 0)]);
    drop(rx);
    let joined = empty(w.chunk((x, 0)).expect("chunk held"));
    assert!(joined * 4 < alone, "{joined} empty blocks right below 0, {alone} without the old terrain");
}

/// The structures the chunks on the disk recorded go on in the new chunks around them, and nothing
/// else comes out of them: here a start the seed draws in one chunk is recorded in the next one.
/// In the Nether nothing tells the chunks of an older version from the others. Before, the
/// generator drew the starts of the explored part again: that of the seed went on past the edge,
/// the recorded one stopped there.
#[test]
fn recorded_structures_go_on_past_the_explored_part() {
    let world = World::new(85);
    let cases = [
        ("minecraft:overworld", "minecraft:mineshaft", "minecraft:oak_planks", None),
        ("minecraft:overworld", "minecraft:mineshaft", "minecraft:oak_planks", Some(old_terrain(-4, 20))),
        ("minecraft:the_nether", "minecraft:fortress", "minecraft:nether_bricks", None),
    ];
    for (i, (dimension, structure, brick, old)) in cases.into_iter().enumerate() {
        let worker = |name: &str| {
            let world = world.copy(&format!("{name}{i}"));
            let made = worker_of(dimension, &world.data, &world.template, &world.biomes, &world.dir);
            (world, made.0, made.1)
        };
        let (_plain, mut natural, _rx) = worker("natural");
        let sg = natural.dg.structures.clone().expect("structures");
        let of = |c: &DecoChunk| {
            let references = c.structures.as_ref().and_then(|s| s.get("References")).and_then(|r| r.get(structure));
            let Some(Nbt::LongArray(keys)) = references else { return Vec::new() };
            keys.iter().map(|&k| (k as i32, (k >> 32) as i32)).collect::<Vec<_>>()
        };
        let count = |w: &Worker, at| {
            let b = &w.dg.blocks;
            let brick = b.block_id(brick).expect("block");
            w.chunk(at).expect("chunk held").blocks.iter().filter(|&&s| b.is(s, brick)).count()
        };
        // A start of the seed and a chunk its last pieces reach, two chunks away or more.
        let far = |start: &rc_worldgen::structure::Start| {
            let chunks = start.pieces.iter().rev().map(|p| (p.bbox().center()[0] >> 4, p.bbox().center()[2] >> 4));
            chunks.filter(|c| (c.0 - start.cx).abs() > 2 || (c.1 - start.cz).abs() > 2).take(12).collect::<Vec<_>>()
        };
        let (from, edge) = (0..4096)
            .map(|k| (k % 64 - 32, k / 64 - 32))
            .find_map(|p: (i32, i32)| {
                let starts = natural.dg.structure_starts(p.0, p.1);
                let start = starts.iter().find(|s| sg.defs[s.structure].id == structure)?;
                let edge = far(start).into_iter().find(|&at| {
                    natural.process(&[at]);
                    of(natural.chunk(at).expect("chunk held")) == [p] && count(&natural, at) > 0
                })?;
                Some((p, edge))
            })
            .expect("a start that goes far");
        let record = natural.dg.structures_nbt(from.0, from.1);
        let beside = (from.0 + (from.0 - edge.0).signum(), from.1 + (from.1 - edge.1).signum());
        let fields = |more: &[(&'static str, Nbt)]| {
            old.iter().map(|(k, v)| (*k, v.clone())).chain(more.iter().cloned()).collect::<Vec<_>>()
        };

        let (world_without, mut without, _rx) = worker("without");
        write_plateau(&without, &world_without.dir, from, (10, 40), &fields(&[]));
        without.process(&[edge]);
        assert_eq!(of(without.chunk(edge).expect("chunk held")), [], "{dimension}: a start the disk does not have");
        assert_eq!(count(&without, edge), 0, "{dimension}");

        let (world_with, mut with, _rx) = worker("with");
        write_plateau(&with, &world_with.dir, from, (10, 40), &fields(&[]));
        write_plateau(&with, &world_with.dir, beside, (10, 40), &fields(&[("structures", record)]));
        with.process(&[edge]);
        assert_eq!(of(with.chunk(edge).expect("chunk held")), [beside], "{dimension}: the recorded start");
        assert!(count(&with, edge) > 0, "{dimension}: its pieces");
    }
}

/// A chunk with a damaged section is made again as if it had never been saved: what it recorded of
/// its structures is lost with it, and the fortress that starts there comes back whole, down to the
/// spawner that was already placed; so is one that had recorded nothing. Before, the new terrain took
/// the recorded pieces, without their spawner, or no fortress at all. Read alone or among the chunks
/// made again, finished or not.
#[test]
fn a_damaged_chunk_loses_its_recorded_structures() {
    let world = World::new(86);
    let nether = "minecraft:the_nether";
    let worker = |name: &str| {
        let world = world.copy(name);
        let (w, rx) = worker_of(nether, &world.data, &world.template, &world.biomes, &world.dir);
        (world, w, rx)
    };
    let spawners = |w: &Worker, at| {
        let b = &w.dg.blocks;
        let spawner = b.block_id("minecraft:spawner").expect("block");
        w.chunk(at).expect("chunk held").blocks.iter().filter(|&&s| b.is(s, spawner)).count()
    };
    let (_plain, mut natural, _rx) = worker("natural");
    // Two fortresses of the seed and a chunk where each puts a spawner: right next to the chunk it
    // starts in, then out of what is made for that chunk.
    let mut find = |distance: std::ops::RangeInclusive<i32>| {
        (0..16_384).map(|k| (k % 128 - 64, k / 128 - 64)).find_map(|p: (i32, i32)| {
            if !natural.dg.may_start_a_structure(p) {
                return None;
            }
            let record = natural.dg.structures_nbt(p.0, p.1);
            let pieces = nbtio::list(record.get("starts")?.get("minecraft:fortress")?.get("Children")).to_vec();
            pieces.iter().filter(|n| n.get("Mob").is_some()).find_map(|throne| {
                let Some(Nbt::IntArray(bb)) = throne.get("BB") else { panic!("piece without a box") };
                let at = ((bb[0] + bb[3]) >> 5, (bb[2] + bb[5]) >> 5);
                if !distance.contains(&(at.0 - p.0).abs().max((at.1 - p.1).abs())) {
                    return None;
                }
                natural.process(&[at]);
                (spawners(&natural, at) == 1).then(|| (p, at, natural.dg.structures_nbt(p.0, p.1)))
            })
        })
    };
    let cases = [find(1..=2).expect("a spawner next to its start"), find(5..=8).expect("a spawner far from its start")];
    let packed = compound(&[
        ("palette", Nbt::List(vec![text("minecraft:stone"), text("minecraft:dirt")])),
        ("data", Nbt::LongArray(vec![0; 3])),
    ]);
    let damage = || ("sections", Nbt::List(vec![compound(&[("Y", Nbt::Byte(1)), ("block_states", packed.clone())])]));
    for (i, (p, at, mut record)) in cases.into_iter().enumerate() {
        // A structure of a pack that is gone: only a chunk that was read keeps it.
        let Some(Nbt::Compound(starts)) = nbtio::get_mut(&mut record, "starts") else { panic!("no starts") };
        starts.push(("other:castle".into(), compound(&[("id", text("other:castle"))])));
        let recorded = || ("structures", record.clone());
        let status = |s: &str| ("status", text(s));
        let runs = [
            ("sound", vec![recorded()], 0),
            ("sound-bare", vec![], 0),
            ("damaged", vec![recorded(), damage()], 1),
            ("damaged-bare", vec![damage()], 1),
            ("damaged-unfinished", vec![recorded(), damage(), status("minecraft:biomes")], 1),
            ("unknown-status-bare", vec![status("other:polished")], 1),
        ];
        for (name, fields, expected) in runs {
            let (world, mut w, _rx) = worker(&format!("{name}{i}"));
            write_plateau(&w, &world.dir, p, (10, 40), &fields);
            w.process(&[at]);
            assert_eq!(spawners(&w, at), expected, "{name}: spawners in {at:?} of the fortress of {p:?}");
            if name.starts_with("damaged")
                && let Some(c) = w.chunk(p)
            {
                let starts = c.structures.as_ref().and_then(|s| s.get("starts")).expect("starts of the new chunk");
                assert!(starts.get("minecraft:fortress").is_some() && starts.get("other:castle").is_none(), "{name}");
            }
        }
    }
}

/// Sets of chunks by squares, across region borders.
#[test]
fn chunk_sets_hold_squares() {
    let mut set = ChunkSet::default();
    for p in [(-1, -1), (40, 33)] {
        set.insert_around(p, 3);
        assert!(set.holds_around(p, 3) && !set.holds_around(p, 4) && !set.holds_around((p.0 + 1, p.1), 3));
    }
    let mut all: Vec<(i32, i32)> = set.iter().collect();
    all.sort_unstable();
    let square = |(x, z): (i32, i32)| (-3..=3).flat_map(move |dx| (-3..=3).map(move |dz| (x + dx, z + dz)));
    assert_eq!(all, square((-1, -1)).chain(square((40, 33))).collect::<Vec<_>>());
}

/// Only the chunks that may hold old terrain are parsed.
#[test]
fn old_chunks_are_told_from_their_bytes() {
    let of = |fields: &[(&str, Nbt)]| crate::chunk::may_be_old(&nbtio::encode_root(&compound(fields)));
    let current = ("DataVersion", Nbt::Int(crate::chunk::DATA_VERSION));
    assert!(!of(&[("status", text("minecraft:full")), current.clone()]));
    assert!(of(&[("status", text("minecraft:full"))]), "no version");
    assert!(of(&[("DataVersion", Nbt::Int(5121))]) && !of(&[("DataVersion", Nbt::Int(5122))]));
    assert!(of(&[current.clone(), old_terrain(0, 16)]));
    assert!(of(&[("retrogen", compound(&[])), current.clone()]));
    // Of this version: read for the structure starts it holds.
    let holds_starts = |starts: &[(&str, Nbt)]| {
        let structures = compound(&[("starts", compound(starts))]);
        let fields = compound(&[("status", text("minecraft:full")), current.clone(), ("structures", structures)]);
        crate::chunk::holds_starts(&nbtio::encode_root(&fields))
    };
    let start =
        |id: &str, pieces: &[(&str, Nbt)]| [("minecraft:igloo", compound(&[&[("id", text(id))], pieces].concat()))];
    let igloo = start("minecraft:igloo", &[("Children", Nbt::List(vec![compound(&[("id", text("iglu"))])]))]);
    assert!(holds_starts(&igloo) && !holds_starts(&start("INVALID", &[])));
}
