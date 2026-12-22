//! Which threads read the saved chunks (`LoadPlan::off_pool`): the server's tick never waits for the
//! shared pool, which chunk generation keeps busy, for a row of chunks, a portal search or an area
//! without any file; and the three folders read together hold what each one held.

use crate::dims::OVERWORLD;
use crate::loader::Read;
use crate::region::{RegionFile, local_index, region_name};
use crate::states::States;
use crate::world::{Dimension, Load, LoadPlan};
use rc_data::VersionData;
use rc_proto::nbt::Nbt;
use std::collections::{BTreeMap, BTreeSet};

type Positions = Vec<(i32, i32)>;
type Content = BTreeMap<(i32, i32), [String; 3]>;

const FOLDERS: [&str; 3] = ["region", "entities", "poi"];

/// The plan of the game: these proofs fail with `RUSTCRAFT_OPT_READS_OFF_POOL=0`, the old path.
fn off_pool() -> LoadPlan {
    LoadPlan::from_switches()
}

fn on_pool() -> LoadPlan {
    LoadPlan { off_pool: false, ..off_pool() }
}

/// A dimension whose three folders hold one compound per position of `saved`.
fn dimension(tag: &str, data: &VersionData, saved: &[(i32, i32)]) -> Dimension {
    let world = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-read-{tag}-{}", std::process::id())));
    let dim = Dimension::new(&world, OVERWORLD, crate::dimension_height(data, OVERWORLD));
    let mut regions: BTreeMap<String, Vec<(i32, i32)>> = BTreeMap::new();
    for &(x, z) in saved {
        regions.entry(region_name(x, z)).or_default().push((x, z));
    }
    for folder in FOLDERS {
        let dir = dim.dir.join(folder);
        std::fs::create_dir_all(&dir).expect("folder");
        for (name, chunks) in &regions {
            let mut file = RegionFile::open_or_create(&dir.join(name)).expect("region");
            for &(x, z) in chunks {
                let root = Nbt::Compound(vec![
                    ("DataVersion".into(), Nbt::Int(crate::chunk::DATA_VERSION)),
                    ("Position".into(), Nbt::IntArray(vec![x, z])),
                    ("Folder".into(), Nbt::String(folder.into())),
                ]);
                file.write(local_index(x, z), x, z, &crate::nbtio::encode_root(&root)).expect("chunk");
            }
            file.close().expect("region closed");
        }
    }
    dim
}

/// A row of 33 chunks across two regions, one chunk in three saved: what a step brings at view 16.
fn row() -> (Positions, Positions) {
    let row: Positions = (-16..=16).map(|z| (5, z)).collect();
    let saved = row.iter().copied().filter(|p| p.1.rem_euclid(3) == 0).collect();
    (row, saved)
}

fn this_thread() -> String {
    std::thread::current().name().unwrap_or("unnamed").to_owned()
}

/// Threads of the noted set that are neither the calling one nor a helper of the server.
fn strangers(threads: &BTreeSet<String>) -> Vec<&String> {
    let me = this_thread();
    threads.iter().filter(|t| **t != me && !t.starts_with("server-helper-")).collect()
}

/// A row across two regions is opened and read by the calling thread and the server's helpers. The
/// old path handed it to the shared pool up to six times in a row, behind the generation.
#[test]
fn a_row_of_chunks_never_goes_through_the_shared_pool() {
    let Some(data) = rc_testdata::version_data() else { return };
    let states = States::new(&data, Vec::new());
    let (row, saved) = row();
    let dim = dimension("row", &data, &saved);
    let _ = Read::with(&dim, &row, &data, &states, usize::MAX, on_pool());
    let old = dim.region_files.take_threads();
    assert!(!strangers(&old).is_empty(), "the pool must be seen on the old path: {old:?}");
    let read = Read::with(&dim, &row, &data, &states, usize::MAX, off_pool());
    let new = dim.region_files.take_threads();
    assert_eq!(strangers(&new), Vec::<&String>::new(), "read on the shared pool");
    assert!(!new.is_empty() && read.entities.iter().filter(|(_, n)| n.is_some()).count() == saved.len());
    dim.close_region_files();
}

/// The search of an existing portal around the player's exit (17 × 17 chunks, four regions) neither.
#[test]
fn a_portal_search_never_goes_through_the_shared_pool() {
    let Some(data) = rc_testdata::version_data() else { return };
    let states = States::new(&data, Vec::new());
    // Four regions, one of them with a file. A machine of fewer than 8 cores leaves so long a list to
    // the pool (more regions than threads of ours): there, the 11 x 11 chunks around the exit.
    let dim = dimension("portal", &data, &[(-3, -3)]);
    let reach = if crate::helper_pool::logical_cores() >= 8 { 8 } else { 5 };
    let square: Vec<(i32, i32)> = (-reach..=reach).flat_map(|x| (-reach..=reach).map(move |z| (x, z))).collect();
    let out = dim.load_split_with(&square, &data, &states, usize::MAX, off_pool());
    assert_eq!(out.iter().filter(|(_, l)| !matches!(l, Load::Absent)).count(), 1);
    let threads = dim.region_files.take_threads();
    assert_eq!(strangers(&threads), Vec::<&String>::new(), "read on the shared pool");
    dim.close_region_files();
}

/// Terrain never generated, however long the list (a whole view of 32): the missing files are
/// looked for by the calling thread, and no one else is given anything to do.
#[test]
fn an_area_without_files_occupies_the_calling_thread_alone() {
    let Some(data) = rc_testdata::version_data() else { return };
    let states = States::new(&data, Vec::new());
    let dim = dimension("absent", &data, &[(-500, -500)]);
    let view: Vec<(i32, i32)> = (-32..=32).flat_map(|x| (-32..=32).map(move |z| (x, z))).collect();
    let read = Read::with(&dim, &view, &data, &states, usize::MAX, off_pool());
    assert_eq!(dim.region_files.take_threads(), BTreeSet::from([this_thread()]));
    assert!(read.chunks.len() == view.len() && read.chunks.iter().all(|(_, l)| matches!(l, Load::Absent)));
    assert!(read.entities.len() == view.len() && read.entities.iter().all(|(_, n)| n.is_none()));
    assert!(read.poi.len() == view.len() && read.poi.iter().all(|(_, n)| n.is_none()));
    dim.close_region_files();
}

/// Text of what each of the three folders gave, by chunk.
fn content(dim: &Dimension, list: &[(i32, i32)], data: &VersionData, per_task: usize, plan: LoadPlan) -> Content {
    let states = States::new(data, data.biomes.iter().map(|b| b.name.clone()).collect());
    let read = Read::with(dim, list, data, &states, per_task, plan);
    assert_eq!((read.chunks.len(), read.entities.len(), read.poi.len()), (list.len(), list.len(), list.len()));
    let mut by_chunk = Content::new();
    read.chunks.iter().for_each(|(p, l)| by_chunk.entry(*p).or_default()[0] = format!("{l:?}"));
    read.entities.iter().for_each(|(p, n)| by_chunk.entry(*p).or_default()[1] = format!("{n:?}"));
    read.poi.iter().for_each(|(p, n)| by_chunk.entry(*p).or_default()[2] = format!("{n:?}"));
    assert_eq!(by_chunk.len(), list.len(), "each chunk once");
    by_chunk
}

/// The three folders read in one pass give what three passes gave: each position once, with the
/// content of its own folder; short and long lists, whole regions or tasks of 4.
#[test]
fn the_three_folders_read_together_hold_the_same() {
    let Some(data) = rc_testdata::version_data() else { return };
    let (row, mut saved) = row();
    let wide: Positions = (-40..40).flat_map(|x| (-3..3).map(move |z| (x, z))).collect();
    saved.extend(wide.iter().copied().filter(|(x, z)| x % 7 == 0 && *z != 0));
    saved.sort_unstable();
    saved.dedup();
    let dim = dimension("together", &data, &saved);
    for list in [&row, &wide] {
        let reference = content(&dim, list, &data, usize::MAX, LoadPlan::OLD);
        let held = |folder: &str, i: usize| reference.values().filter(|c| c[i].contains(folder)).count();
        assert!(held("entities", 1) > 5 && held("poi", 2) == held("entities", 1), "folders told apart");
        for per_task in [4, usize::MAX] {
            let got = content(&dim, list, &data, per_task, off_pool());
            assert!(got == reference, "{} chunks, {per_task} a task", list.len());
        }
    }
    dim.close_region_files();
}

/// The same on the chunks of the test world: terrain, entities and points of interest as saved.
#[test]
fn a_real_world_reads_the_same_off_the_pool() {
    let (Some(world), Some(data)) = (crate::tests::test_world(), rc_testdata::version_data()) else { return };
    let dim = Dimension::new(&world, OVERWORLD, crate::dimension_height(&data, OVERWORLD));
    let square = |r: i32| -> Positions { (-r..=r).flat_map(|x| (-r..=r).map(move |z| (x, z))).collect() };
    for list in [square(5), square(12)] {
        let reference = content(&dim, &list, &data, usize::MAX, LoadPlan::OLD);
        assert!(reference.values().filter(|c| c[0].starts_with("Loaded")).count() > 20, "too few chunks");
        assert!(content(&dim, &list, &data, usize::MAX, off_pool()) == reference, "{} chunks", list.len());
    }
    dim.close_region_files();
}

/// Micro-bench (measurement, not a proof): the read of a row of 33 chunks across two regions of
/// the bench world (`RUSTCRAFT_OPT_WORLD`, otherwise the test world) on the pool and off it, the
/// pool idle, then kept busy by rounds of 5 ms tasks (a stand-in for the generation).
#[test]
#[ignore = "micro-bench: run alone on a quiet machine"]
fn bench_row_read_with_a_busy_pool() {
    use rayon::prelude::*;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::time::{Duration, Instant};
    let world = rc_data::env_os!("RUSTCRAFT_OPT_WORLD").map(std::path::PathBuf::from).or_else(crate::tests::test_world);
    let (Some(world), Some(data)) = (world, rc_testdata::version_data()) else { return };
    let states = States::new(&data, data.biomes.iter().map(|b| b.name.clone()).collect());
    let dim = Dimension::new(&world, OVERWORLD, crate::dimension_height(&data, OVERWORLD));
    let mut regions = dim.regions();
    regions.sort_unstable();
    let (rx, rz) = regions[regions.len() / 2];
    let rows: Vec<Vec<(i32, i32)>> =
        (0..32).map(|x| (-16..=16).map(|z| ((rx << 5) + x, (rz << 5) + z)).collect()).collect();
    let plan = LoadPlan::from_switches();
    for busy in [false, true] {
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            if busy {
                scope.spawn(|| {
                    while !stop.load(Relaxed) {
                        (0..rayon::current_num_threads()).into_par_iter().for_each(|_| {
                            let start = Instant::now();
                            while start.elapsed() < Duration::from_millis(5) {
                                std::hint::spin_loop();
                            }
                        });
                    }
                });
            }
            for (label, off_pool) in [("shared pool", false), ("off the pool", true)] {
                let plan = LoadPlan { off_pool, ..plan };
                let mut ms: Vec<f64> = (0..10)
                    .flat_map(|_| &rows)
                    .map(|row| {
                        let start = Instant::now();
                        assert_eq!(Read::with(&dim, row, &data, &states, usize::MAX, plan).chunks.len(), row.len());
                        start.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                ms.sort_by(f64::total_cmp);
                let (median, p99, max) = (ms[ms.len() / 2], ms[ms.len() * 99 / 100], ms[ms.len() - 1]);
                eprintln!("row of 33 chunks, pool busy {busy}, {label}: median {median:.2}, p99 {p99:.2}, max {max:.2} ms");
            }
            stop.store(true, Relaxed);
        });
    }
    dim.close_region_files();
}
