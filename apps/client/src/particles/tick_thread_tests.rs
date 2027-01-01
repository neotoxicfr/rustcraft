//! Which thread ticks the particles (`tick_on_pool`).

use std::cell::Cell;

use super::tests::{column, engine};
use super::*;
use crate::recipe_book::equivalence_tests::BusyPool;

thread_local! {
    /// Particles the current thread ticked for an engine (each test has its own thread).
    static TICKED: Cell<usize> = const { Cell::new(0) };
}

/// Called by the engine for every particle it ticks, on the thread that ticks it.
pub(super) fn count_tick() {
    TICKED.set(TICKED.get() + 1);
}

/// A stone floor under a pool of water in the column (0, 0), nothing above y 6.
fn floor(data: &rc_data::VersionData) -> ChunkGrid {
    let id = |n: &str| data.blocks.iter().find(|b| b.name == n).expect(n).default_state;
    let (stone, water) = (id("minecraft:stone"), id("minecraft:water"));
    let mut blocks = Vec::new();
    for x in 0..16 {
        for z in 0..16 {
            blocks.push(([x, 4, z], stone));
            if x < 5 {
                blocks.push(([x, 5, z], water));
            }
        }
    }
    let mut grid = ChunkGrid::new(2);
    grid.insert(column(0, &blocks, data.state_bits() as u8));
    grid
}

/// However many particles there are, the thread that calls the tick (the frame's) makes them all
/// itself: handed to the shared pool, they would wait behind the chunk generation and the meshing.
#[test]
fn the_calling_thread_ticks_every_particle() {
    let data = rc_data::VersionData::default();
    let phys = rc_physics::Tables::new(&data);
    let grid = ChunkGrid::new(2);
    let w = TickWorld { grid: &grid, min_y: 0, height: 16, phys: &phys, player: None, scope: None };
    for n in [1, PARALLEL_MIN - 1, PARALLEL_MIN, CAPACITY] {
        let mut p = engine(&data);
        p.parallel = None;
        p.quads = (0..n).map(|i| P::base(K::Smoke, [8.0; 3], Rng(i as u64 + 1))).collect();
        TICKED.set(0);
        p.tick(&w, [8.0; 3]);
        assert_eq!(TICKED.get(), n, "particles ticked by the calling thread, out of {n}");
    }
}

/// Switch off: the former threshold; `RUSTCRAFT_PARTICLES_PAR` has the last word either way.
#[test]
fn the_switch_brings_back_the_pool_and_the_forced_choice_wins() {
    assert!(!tick_on_pool(None, false, PARALLEL_MIN - 1));
    assert!(tick_on_pool(None, false, PARALLEL_MIN));
    assert!(!tick_on_pool(None, true, CAPACITY));
    for on_frame_thread in [false, true] {
        assert!(tick_on_pool(Some(true), on_frame_thread, 1));
        assert!(!tick_on_pool(Some(false), on_frame_thread, CAPACITY));
    }
}

/// Every kind of the demonstration and fireworks with trails over a floor and a pool of water, on
/// the calling thread and on the pool: same particles to the bit in the same order, same sounds.
#[test]
fn both_ways_of_ticking_give_the_same_particles() {
    let data = rc_data::load_cached(rc_data::game::VERSION).expect("game data in cache (prepare, or RUSTCRAFT_CACHE)");
    let phys = rc_physics::Tables::new(&data);
    let grid = floor(&data);
    let w = TickWorld { grid: &grid, min_y: 0, height: 16, phys: &phys, player: None, scope: None };
    let run = |pool: bool| {
        let mut p = engine(&data);
        p.parallel = Some(pool);
        p.spell = Rng(8);
        let mut place = Rng(0xf1_00d);
        let (mut states, mut sounds, mut most, mut sparks) = (Vec::new(), Vec::new(), 0, 0);
        TICKED.set(0);
        for t in 0..64 {
            let kinds =
                DEMO.iter().map(|d| (d.0, d.2)).chain([(K::FallingHoney, [0.0; 3]), (K::FallingLava, [0.0; 3])]);
            for (kind, vel) in kinds {
                let o = Options { state: 1, item: 1, rgb: [0.2, 0.4, 1.0], ..Options::default() };
                for _ in 0..3 {
                    let at = [place.d() * 16.0, 6.0 + place.d() * 6.0, place.d() * 16.0];
                    p.spawn(kind, &o, at, vel);
                }
            }
            if t % 16 == 0 {
                let e = FireworkExplosion {
                    shape: 0,
                    colors: vec![0xff_4040],
                    fades: vec![0x40_40ff],
                    trail: true,
                    twinkle: true,
                };
                p.create_fireworks([8.0, 9.0, 8.0], [0.0; 3], vec![e], true);
            }
            p.tick(&w, [8.0, 8.0, 8.0]);
            sounds.extend(p.take_sounds().map(|s| (s.name, s.pos.map(f64::to_bits))));
            most = most.max(p.quads.len());
            sparks = sparks.max(p.quads.iter().filter(|q| q.kind == K::Firework).count());
            if t % 8 == 7 {
                states.push(format!("{:?} {:?} {:?}", p.rng, p.limited, p.quads));
            }
        }
        (states, sounds, most, sparks, TICKED.get())
    };
    let (alone, pooled) = (run(false), run(true));
    // Under 512 particles (the first tick) the shared way does not split and stays on the calling thread.
    assert!(pooled.4 < alone.4, "ticked by the calling thread: {} and {}", alone.4, pooled.4);
    assert!(alone.2 > PARALLEL_MIN, "enough particles to share: {}", alone.2);
    assert!(alone.3 > 0, "firework sparks");
    assert!(alone.1.iter().any(|s| s.0 == "minecraft:block.beehive.drip"), "a falling drop landed");
    assert!(alone.1 == pooled.1, "sounds");
    for (i, (a, b)) in alone.0.iter().zip(&pooled.0).enumerate() {
        assert!(a == b, "particles after {} ticks", 8 * (i + 1));
    }
}

/// Micro-bench of the engine's tick under the load of the `particles-N` scenes, rayon's global pool
/// idle then kept busy as by the chunk generation: calling thread alone and pool; median, p99 and
/// max of 400 ticks, µs.
/// `cargo test --release -p rc-app bench_tick_with_busy_pool -- --ignored --nocapture`
#[test]
#[ignore = "micro-bench"]
fn bench_tick_with_busy_pool() {
    let data = rc_data::load_cached(rc_data::game::VERSION).expect("game data in cache (prepare, or RUSTCRAFT_CACHE)");
    let phys = rc_physics::Tables::new(&data);
    let grid = floor(&data);
    let eye = [8.0, 8.0, 8.0];
    let w = TickWorld { grid: &grid, min_y: 0, height: 16, phys: &phys, player: None, scope: None };
    println!("particle tick: {} pool workers", rayon::current_num_threads());
    for busy in [false, true] {
        let load = busy.then(BusyPool::start);
        for n in [1000, PARALLEL_MIN, 4000, 10_000, CAPACITY] {
            for pool in [false, true] {
                let mut p = engine(&data);
                p.parallel = Some(pool);
                p.bench = n;
                let mut micros: Vec<f64> = (0..440)
                    .map(|_| {
                        p.test_emit(eye, 0.0);
                        let t = Instant::now();
                        p.tick(&w, eye);
                        t.elapsed().as_secs_f64() * 1e6
                    })
                    .skip(40)
                    .collect();
                micros.sort_by(f64::total_cmp);
                let (state, way) = (if busy { "busy" } else { "idle" }, if pool { "pool" } else { "caller" });
                let (median, p99, max) = (micros[200], micros[396], micros[399]);
                println!(
                    "particle tick, pool {state}, {way:<6}, {:>5} alive: median {median:>8.1}, p99 {p99:>8.1}, max {max:>8.1} µs",
                    p.quads.len()
                );
            }
        }
        drop(load);
    }
}
