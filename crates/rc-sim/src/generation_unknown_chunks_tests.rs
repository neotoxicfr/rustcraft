//! Saved chunks this program cannot read, or not entirely, met by the generation though they may be
//! sound: unknown compression (a server with its own), disk failure, newer version, blocks and
//! biomes of a pack or a mod that is gone.

use std::path::Path;

use rc_proto::nbt::Nbt;

use super::Out;
use super::inflight_tests::{template, worker_in};
use crate::region::{local_index, region_name};
use crate::tests_ecarts_m24::{hold, raw_region};

fn region_folder(world: &Path) -> std::path::PathBuf {
    crate::world::dimension_dir(world, "minecraft:overworld").join("region")
}

/// What the generation makes, refuses and writes for `targets`, in that order, then what it refuses
/// for the time being only.
type Outcome = [Vec<(i32, i32)>; 4];

fn generate(w: &mut super::Worker, rx: &crossbeam_channel::Receiver<Out>, targets: &[(i32, i32)]) -> Outcome {
    w.process(targets);
    w.flush();
    let mut outcome = Outcome::default();
    for out in rx.try_iter() {
        match out {
            Out::Full(c, _) => outcome[0].push((c.x, c.z)),
            Out::Refused(p, later) => {
                outcome[1].push(p);
                if later {
                    outcome[3].push(p);
                }
            }
            Out::Proto(p, _) => outcome[2].push(p),
            _ => {}
        }
    }
    outcome
}

/// Such a chunk next to the one asked for is never generated over: the chunk asked for is refused,
/// a distant one is still made, and nothing around is written. It was taken as absent: a new
/// proto-chunk was made there and written over the player's.
#[test]
fn chunks_in_an_unknown_compression_are_never_generated_over() {
    let (data, template, biomes) = template(43).expect("26.3 data missing (rc-data cache and client jar)");
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gen-unknown-chunks-{}", std::process::id())));
    let (mut w, rx) = worker_in(&data, &template, &biomes, &dir);
    let region = region_folder(&dir).join(region_name(1, 0));
    raw_region(&region, &[(local_index(1, 0), 9, b"unknown", None)]);
    let [made, refused, written, later] = generate(&mut w, &rx, &[(0, 0), (30, 0)]);
    assert_eq!(refused, [(0, 0)], "the chunk whose generation reaches the unknown one is refused");
    assert!(later.is_empty(), "asked again for nothing: {later:?}");
    assert_eq!(made, [(30, 0)], "only the distant chunk is made");
    assert!(!written.contains(&(1, 0)), "the unknown chunk was made again and written");
    drop(w);
    let _ = std::fs::remove_dir_all(&template);
}

fn compound(fields: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

/// A chunk of a newer version (one more than ours) at `status`, its sections in a form we do not know.
fn newer((x, z): (i32, i32), status: &str) -> Nbt {
    let section = compound(&[("Y", Nbt::Int(0)), ("block_states", compound(&[("runs", Nbt::Int(1))]))]);
    compound(&[
        ("DataVersion", Nbt::Int(crate::chunk::DATA_VERSION + 1)),
        ("xPos", Nbt::Int(x)),
        ("zPos", Nbt::Int(z)),
        ("Status", Nbt::String(status.into())),
        ("sections", Nbt::List(vec![section])),
    ])
}

fn stream(root: &Nbt) -> Vec<u8> {
    crate::nbtio::zlib(&crate::nbtio::encode_root(root))
}

/// The disk fails to give a chunk (its external stream held by another program) or a whole region
/// file: nothing is generated over them, and the chunks asked for are made once the disk gives them.
/// They were taken as absent.
#[test]
fn chunks_the_disk_failed_to_give_are_never_generated_over() {
    let (data, template, biomes) = template(44).expect("26.3 data missing (rc-data cache and client jar)");
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gen-failed-chunks-{}", std::process::id())));
    let (mut w, rx) = worker_in(&data, &template, &biomes, &dir);
    let folder = region_folder(&dir);
    // Nothing is built there: made again once read.
    let mut unfinished = newer((1, 0), "minecraft:empty");
    crate::nbtio::set(&mut unfinished, "DataVersion", Nbt::Int(crate::chunk::DATA_VERSION));
    raw_region(&folder.join(region_name(1, 0)), &[(local_index(1, 0), 0x82, b"", None)]);
    let external = folder.join("c.1.0.mcc");
    std::fs::write(&external, stream(&unfinished)).expect("external stream");
    let whole = folder.join(region_name(110, 0));
    raw_region(&whole, &[(local_index(110, 10), 9, b"unknown", None)]);
    let held = [hold(&external), hold(&whole)];
    if held.iter().all(Option::is_some) {
        let [made, refused, written, later] = generate(&mut w, &rx, &[(0, 0), (30, 0), (100, 0)]);
        assert_eq!(refused, [(0, 0), (100, 0)], "the chunks whose generation reaches what the disk failed to give");
        assert_eq!(later, refused, "to be asked for again");
        assert_eq!(made, [(30, 0)], "only the distant chunk is made");
        assert!(!written.iter().any(|&(x, _)| x == 1 || x >= 96), "made again and written: {written:?}");
        drop(held);
        let [made, refused, ..] = generate(&mut w, &rx, &[(0, 0), (100, 0)]);
        assert_eq!((made.len(), refused.len()), (2, 0), "the disk gives them now");
    }
    drop(w);
    let _ = std::fs::remove_dir_all(&template);
}

/// A chunk of a newer version that this one cannot read is never generated over, whether its
/// sections or its status are unknown; one whose generation had not begun is made again.
#[test]
fn unreadable_chunks_of_a_newer_version_are_never_generated_over() {
    let (data, template, biomes) = template(45).expect("26.3 data missing (rc-data cache and client jar)");
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gen-newer-chunks-{}", std::process::id())));
    let (mut w, rx) = worker_in(&data, &template, &biomes, &dir);
    let saved = [((1, 0), "minecraft:full"), ((13, 0), "minecraft:polished"), ((25, 0), "minecraft:biomes")];
    let streams = saved.map(|(p, status)| (local_index(p.0, p.1), stream(&newer(p, status))));
    let chunks: Vec<_> = streams.iter().map(|(i, s)| (*i, 2, &s[..], None)).collect();
    raw_region(&region_folder(&dir).join(region_name(1, 0)), &chunks);
    let [made, refused, written, _] = generate(&mut w, &rx, &[(0, 0), (12, 0), (24, 0)]);
    assert_eq!(refused, [(0, 0), (12, 0)]);
    assert_eq!(made, [(24, 0)]);
    assert!(!written.contains(&(1, 0)) && !written.contains(&(13, 0)), "made again and written: {written:?}");
    drop(w);
    let _ = std::fs::remove_dir_all(&template);
}

/// A finished chunk holding a block or a biome of a pack or a mod that is gone, or a biome the
/// dimension does not generate (`/fillbiome`), is kept: the unknown block is read as air there, like
/// the game. The generation of its neighbour took it as absent, made it again and wrote it over the
/// player's.
#[test]
fn a_chunk_with_unknown_blocks_or_biomes_is_kept() {
    let (data, template, biomes) = template(46).expect("26.3 data missing (rc-data cache and client jar)");
    let source =
        rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gen-foreign-source-{}", std::process::id())));
    let (mut w, rx) = worker_in(&data, &template, &biomes, &source);
    w.process(&[(1, 0), (13, 0), (25, 0)]);
    let height = crate::dimension_height(&data, "minecraft:overworld");
    let mut roots = Vec::new();
    for out in rx.try_iter() {
        if let Out::Full(c, _) = out {
            roots.push(((c.x, c.z), c.encode(&data, w.states(), height, 0).expect("encoding")));
        }
    }
    roots.sort_by_key(|(p, _)| *p);
    let gold = w.states().state_of(&data, &Nbt::String("minecraft:gold_block".into())).expect("gold block");
    let air = w.states().air_state;
    drop(w);
    // Every solid block turned to gold, which a chunk made again lacks, except what is unknown.
    let [(_, blocks), (_, foreign), (_, gone)] = &mut roots[..] else { panic!("three chunks made") };
    rename_palettes(blocks, "block_states", |i, solid| {
        if !solid {
            None
        } else if i == 1 {
            Some("gone:block")
        } else {
            Some("minecraft:gold_block")
        }
    });
    for (root, biome) in [(foreign, "minecraft:crimson_forest"), (gone, "gone:biome")] {
        rename_palettes(root, "block_states", |_, solid| solid.then_some("minecraft:gold_block"));
        rename_palettes(root, "biomes", |_, _| Some(biome));
    }
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gen-foreign-kept-{}", std::process::id())));
    let (mut w, rx) = worker_in(&data, &template, &biomes, &dir);
    let region = region_folder(&dir).join(region_name(1, 0));
    std::fs::create_dir_all(region.parent().expect("folder")).expect("folder");
    let mut f = crate::region::RegionFile::open_or_create(&region).expect("region");
    for (p, root) in &roots {
        f.write(local_index(p.0, p.1), p.0, p.1, &crate::nbtio::encode_root(root)).expect("written");
    }
    f.close().expect("closed");
    let [made, _, written, _] = generate(&mut w, &rx, &[(0, 0), (12, 0), (24, 0)]);
    assert_eq!(made.len(), 3);
    for (p, _) in &roots {
        assert!(!written.contains(p), "finished chunk {p:?} made again and written");
        let kept = w.chunk(*p).expect("in memory");
        assert!(kept.blocks.contains(&gold), "blocks of chunk {p:?} not kept");
        assert!(kept.blocks.iter().all(|&b| b == gold || b == air), "chunk {p:?} holds something else");
    }
    drop(w);
    let _ = std::fs::remove_dir_all(&template);
}

/// Entries of the palettes `key` of every section renamed: `to` is given their rank in the palette
/// and whether they are something else than air; `None` leaves air there.
fn rename_palettes(root: &mut Nbt, key: &str, to: impl Fn(usize, bool) -> Option<&'static str>) {
    let Some(Nbt::List(sections)) = crate::nbtio::get_mut(root, "sections") else { panic!("sections") };
    for section in sections {
        let Some(palette) = crate::nbtio::get_mut(section, key).and_then(|c| crate::nbtio::get_mut(c, "palette"))
        else {
            continue;
        };
        let Nbt::List(entries) = &*palette else { panic!("palette") };
        let is_air = |e: &Nbt| {
            let e = crate::nbtio::unwrap_hetero(e);
            e.as_str().or_else(|| e.get("id").and_then(Nbt::as_str)) == Some("minecraft:air")
        };
        let renamed =
            entries.iter().enumerate().map(|(i, e)| Nbt::String(to(i, !is_air(e)).unwrap_or("minecraft:air").into()));
        *palette = Nbt::List(renamed.collect());
    }
}
