//! Allocations of the per-tick paths around the movement: none once warm for a player or an item
//! in a cobweb (cells already crossed), a player on a block that always suffocates (push out of the
//! blocks), a player walking into a wall with auto-jump on, piston pushes of a player and of an
//! item, an item stuck in stone on the server, a bobber's clip into the ground and a moving block's
//! sweep. Each of these allocated at every tick before. Per-thread counter: the other tests of the
//! binary do not skew it.

// Counting allocator: delegates to the system (same precedent as `resolve_noalloc.rs`).
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use rc_data::{BlockInfo, StateInfo, VersionData, inside};
use rc_physics::body::{Body, Heft, clip_blocks};
use rc_physics::piston::Moving;
use rc_physics::{Aabb, Input, Player, Tables, World};

struct Counting;

thread_local! {
    static COUNT: Cell<u64> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        COUNT.with(|c| c.set(c.get() + 1));
        // SAFETY: same contract as the caller's, passed on unchanged.
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: `p` comes from this allocator with the same layout.
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        COUNT.with(|c| c.set(c.get() + 1));
        // SAFETY: `p` comes from this allocator with layout `l`.
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn allocs() -> u64 {
    COUNT.with(Cell::get)
}

const AIR: u32 = 0;
const STONE: u32 = 1;
const WEB: u32 = 2;
/// Dirt path: 15/16 high, always suffocating.
const PATH: u32 = 3;

const PATH_BOX: Aabb = Aabb { min: [0.0; 3], max: [1.0, 0.9375, 1.0] };

fn block(name: &str, id: u32, effect: u8) -> BlockInfo {
    BlockInfo {
        name: name.to_owned(),
        first_state: id,
        state_count: 1,
        default_state: id,
        friction: 0.6,
        speed_factor: 1.0,
        jump_factor: 1.0,
        bounce: 0.0,
        inside: effect,
        offset_kind: 0,
        offset_h: 0.0,
        offset_v: 0.0,
        dynamic_shape: false,
        loot_table: None,
        properties: Vec::new(),
    }
}

/// One state per block: air, stone, cobweb, dirt path.
fn tables() -> Tables {
    let boxes = [Aabb::UNIT, PATH_BOX];
    let d = VersionData {
        aabbs: boxes.iter().map(|b| rc_data::Aabb { min: b.min, max: b.max }).collect(),
        shapes: vec![(0, 0), (0, 1), (1, 2)],
        states: [0u16, 1, 0, 2]
            .iter()
            .enumerate()
            .map(|(i, &collision)| StateInfo { block: i as u16, collision, ..Default::default() })
            .collect(),
        blocks: vec![
            block("minecraft:air", AIR, inside::NONE),
            block("minecraft:stone", STONE, inside::NONE),
            block("minecraft:cobweb", WEB, inside::WEB),
            block("minecraft:dirt_path", PATH, inside::NONE),
        ],
        ..Default::default()
    };
    Tables::new(&d)
}

/// Stone under y = 0; cobwebs over x 10..13, z 0..3; dirt paths at y = 0 over x 20..23, z 0..3;
/// a stone wall three blocks high over x 30..33 at z = 5.
struct Yard;

impl World for Yard {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        Some(if y < 0 {
            STONE
        } else if (10..13).contains(&x) && y < 3 && (0..3).contains(&z) {
            WEB
        } else if (20..23).contains(&x) && y == 0 && (0..3).contains(&z) {
            PATH
        } else if (30..33).contains(&x) && y < 3 && z == 5 {
            STONE
        } else {
            AIR
        })
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        match self.state(x, y, z) {
            Some(STONE) => out.push(Aabb::UNIT),
            Some(PATH) => out.push(PATH_BOX),
            _ => {}
        }
        false
    }
}

/// Allocations of `n` runs of `f`, after two warm-up runs.
fn allocs_of(n: usize, mut f: impl FnMut()) -> u64 {
    f();
    f();
    let before = allocs();
    for _ in 0..n {
        f();
    }
    allocs() - before
}

#[test]
fn player_ticks_allocate_nothing_once_warm() {
    let (t, w) = (tables(), Yard);
    // In a cobweb: the cells crossed by the block effects.
    let mut p = Player::new([11.5, 0.0, 1.5], 0.0, 0.0);
    assert_eq!(allocs_of(20, || { p.tick(Input::default(), &w, &t); }), 0, "in a cobweb");
    assert!(p.on_ground && p.pos[1] == 0.0);
    // Standing on a dirt path: the four corner columns read its box at every tick.
    let mut p = Player::new([21.5, 0.9375, 1.5], 0.0, 0.0);
    assert_eq!(allocs_of(20, || { p.tick(Input::default(), &w, &t); }), 0, "on a dirt path");
    assert!(p.on_ground && p.pos[1] == 0.9375);
    // Walking into a wall too high to jump onto, auto-jump on: boxes in front, cell above them.
    let mut p = Player::new([31.5, 0.0, 3.5], 0.0, 0.0);
    p.auto_jump = true;
    let forward = Input { forward: true, ..Default::default() };
    for _ in 0..20 {
        p.tick(forward, &w, &t);
    }
    assert!((p.pos[2] - 4.7).abs() < 1.0e-6, "against the wall: {:?}", p.pos);
    assert_eq!(allocs_of(20, || { p.tick(forward, &w, &t); }), 0, "against a wall");
    assert!(p.on_ground && p.pos[1] == 0.0, "no jump: {:?}", p.pos);
    // Piston pushes: the push's own segment for its block effects.
    let mut p = Player::new([50.5, 0.0, 0.5], 0.0, 0.0);
    let mut time = 0;
    assert_eq!(
        allocs_of(20, || {
            time += 1;
            p.piston_move([0.0, 0.0, 0.05], time, &w, &t);
        }),
        0,
        "piston pushes"
    );
    assert!(p.pos[2] > 1.5, "pushed: {:?}", p.pos);
}

#[test]
fn body_ticks_allocate_nothing_once_warm() {
    let (t, w) = (tables(), Yard);
    let item = |pos| Body::new(pos, [0.0; 3], 0.25, 0.25, 0.2125);
    // In a cobweb, client side.
    let mut b = item([11.5, 0.0, 1.5]);
    let mut tick = 0;
    assert_eq!(
        allocs_of(20, || {
            tick += 1;
            b.tick_item(&w, &t, tick, 7);
        }),
        0,
        "in a cobweb"
    );
    // Piston pushes.
    let mut b = item([50.5, 0.0, 0.5]);
    let mut time = 0;
    assert_eq!(
        allocs_of(20, || {
            time += 1;
            b.piston_move([0.0, 0.0, 0.05], time, &w, &t, Heft::ITEM);
        }),
        0,
        "piston pushes"
    );
    assert!(b.pos[2] > 1.5, "pushed: {:?}", b.pos);
    // Stuck deep in stone on the server: it frees itself upwards, reading the neighbours' shapes.
    let mut b = item([60.5, -20.0, 0.5]);
    let mut tick = 0;
    assert_eq!(
        allocs_of(5, || {
            tick += 1;
            b.tick_item_server(&w, &t, tick, 7, &mut || 0.5f32);
        }),
        0,
        "stuck in stone"
    );
    assert!(b.no_physics && b.pos[1] > -20.0, "freeing itself: {:?}", b.pos);
}

#[test]
fn clip_and_sweep_allocate_nothing_once_warm() {
    let (t, w) = (tables(), Yard);
    let mut hit = None;
    assert_eq!(allocs_of(50, || hit = clip_blocks(&w, [50.5, 0.5, 0.5], [50.5, -0.5, 0.5])), 0, "clip");
    assert_eq!(hit, Some([50.5, 0.0, 0.5]));
    let m = Moving { moved: STONE, dir: 3, extending: true, source: false, progress: 0.0 };
    let mut swept = None;
    assert_eq!(allocs_of(50, || swept = t.piston_sweep([70, 0, 0], &m, 0.5).map(|s| s.area)), 0, "sweep");
    assert!(swept.is_some());
    // The counter sees allocations.
    let before = allocs();
    std::hint::black_box(Vec::<u64>::with_capacity(8));
    assert!(allocs() > before);
}
