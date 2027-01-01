//! Rustcraft's side of the comparison of new terrain with the official game (`tools/compare/README.md`):
//! makes the chunks the reference made, from the settings of its world and in the order it decorated
//! them, and saves them as a world of its own, which `tools/compare/diff_world.py` compares with it.
//!
//! `COMPARE_WORLDGEN` names a file with a line per world to make, its fields separated by tabs: the
//! reference world, the file of its order, the dimension, the box of chunks (`X0 Z0 X1 Z1`), the folder
//! to make, then the old world the reference went on with, if any. Whole paths: the test runs in its crate.
//!
//! The chunks are made in one batch by the code of the generation thread, then taken, given their first
//! animals and saved by the server, which never ticks.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::generation::{DecorOrder, Worker, setup_for};
use crate::server::Server;

struct Job {
    world: PathBuf,
    order: PathBuf,
    dimension: String,
    /// The chunks to make full, row after row.
    targets: Vec<(i32, i32)>,
    out: PathBuf,
    old: Option<PathBuf>,
}

impl Job {
    fn read(line: &str) -> Option<Job> {
        let words: Vec<&str> = line.split('\t').collect();
        let (&[world, order, dimension, chunks, out], old) = words.split_first_chunk()?;
        let old = match old {
            [] => None,
            [old] => Some(old.into()),
            _ => return None,
        };
        let numbers: Vec<i32> = chunks.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?;
        let [x0, z0, x1, z1] = numbers.try_into().ok()?;
        let targets = (z0..=z1).flat_map(|z| (x0..=x1).map(move |x| (x, z))).collect();
        Some(Job { world: world.into(), order: order.into(), dimension: dimension.into(), targets, out: out.into(), old })
    }
}

/// The chunks of `dimension` in the order the reference decorated them: a `dimension x z` line each.
fn known_order(text: &str, dimension: &str) -> Vec<(i32, i32)> {
    text.lines()
        .filter_map(|line| {
            let (x, z) = line.strip_prefix(dimension)?.strip_prefix(' ')?.split_once(' ')?;
            Some((x.parse().ok()?, z.parse().ok()?))
        })
        .collect()
}

/// The files of `world` which are not chunks, copied: settings, scores...
fn copy_settings(world: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("folder of the new world");
    std::fs::copy(world.join("level.dat"), to.join("level.dat")).expect("level.dat");
    crate::tests::copy_dir(&world.join("data"), &to.join("data"));
}

fn make(job: &Job, data: Arc<rc_data::VersionData>) -> Result<(), String> {
    if job.out.exists() {
        return Err(format!("{} exists already", job.out.display()));
    }
    if let Some(old) = &job.old {
        crate::tests::copy_dir(old, &job.out);
    }
    copy_settings(&job.world, &job.out);
    let text = std::fs::read_to_string(&job.order).map_err(|e| format!("{}: {e}", job.order.display()))?;
    let order = known_order(&text, &job.dimension);
    let (mut s, _session) = crate::portal_tests::open_world_session(&job.out, data);
    s.autosave = u64::MAX;
    s.in_world(&job.dimension, |s| fill(s, job, order))?;
    s.save(true);
    s.stop_gen();
    s.stop_parked();
    Ok(())
}

/// The chunks made and taken by the server, in the open dimension.
fn fill(s: &mut Server, job: &Job, order: Vec<(i32, i32)>) -> Result<(), String> {
    let around = |&(x, z): &(i32, i32)| (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| (x + dx, z + dz)));
    // In an old world, some already were.
    if let Some(p) = job.targets.iter().flat_map(around).find(|p| job.old.is_none() && !order.contains(p)) {
        return Err(format!("the reference has not decorated {p:?}"));
    }
    let biomes = s.regs.entries("minecraft:worldgen/biome").to_vec();
    let setup = setup_for(&s.data, &s.world, &s.wgs, &job.dimension, s.dim.height, biomes).ok_or("no generator")?;
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut worker = Worker::new(setup, tx)?;
    worker.order = DecorOrder::Known(order);
    worker.keep_marks = true;
    worker.process(&job.targets);
    worker.flush();
    s.generator.as_mut().ok_or("no generation thread")?.rx = rx;
    s.poll_gen();
    match job.targets.iter().find(|p| !matches!(s.chunks.get(*p), Some(Some(_)))) {
        Some(p) => Err(format!("chunk {p:?} not made")),
        None => Ok(()),
    }
}

#[test]
#[ignore = "makes the worlds listed by COMPARE_WORLDGEN"]
fn compare_worldgen() {
    crate::mobs::mob::cross_checks::turn_off_for_a_bench();
    let list = PathBuf::from(std::env::var_os("COMPARE_WORLDGEN").expect("COMPARE_WORLDGEN not set"));
    let list = std::fs::read_to_string(&list).unwrap_or_else(|e| panic!("{}: {e}", list.display()));
    let data = Arc::new(rc_testdata::version_data().expect("version data"));
    let mut failed = 0;
    for line in list.lines() {
        let started = Instant::now();
        let job = Job::read(line).unwrap_or_else(|| panic!("not a world to make: {line}"));
        // On its own thread: nothing passes from one world to the next.
        let made = std::thread::scope(|t| t.spawn(|| make(&job, data.clone())).join());
        let out = job.out.display();
        match made.unwrap_or_else(|_| Err("stopped by a panic".into())) {
            Ok(()) => eprintln!("[ours] {out}: {:.2} s", started.elapsed().as_secs_f64()),
            Err(e) => {
                failed += 1;
                // Half a world would pass for a whole one.
                let _ = std::fs::remove_dir_all(&job.out);
                eprintln!("[ours] {out}: failed: {e}");
            }
        }
    }
    assert_eq!(failed, 0, "worlds failed");
}
