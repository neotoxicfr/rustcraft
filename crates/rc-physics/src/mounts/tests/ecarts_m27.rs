//! Blocks with an effect crossed by a vehicle its player steers: each case compares one tick in the
//! block with the same tick in the open.

use super::*;
use crate::BUBBLES_DOWN;

const WEB: u32 = 4;
const BERRIES: u32 = 5;
const SNOW: u32 = 6;
const HONEY: u32 = 7;
const SLIME: u32 = 8;
const COLUMN: u32 = 9;
const SUCTION: u32 = 10;

/// [`tables`] with a state of each block that acts on what crosses it.
fn effects() -> Tables {
    let mut t = tables();
    let kinds = [inside::WEB, inside::BERRY_BUSH, inside::POWDER_SNOW, inside::HONEY, inside::SLIME];
    t.inside.extend(kinds.into_iter().chain([inside::BUBBLE_COLUMN, BUBBLES_DOWN]));
    let n = t.inside.len();
    t.shapes.resize(n, vec![]);
    t.oversized.resize(n, false);
    t.friction.resize(n, 0.6);
    t.speed_factor.resize(n, 1.0);
    t.jump_factor.resize(n, 1.0);
    t.bounce.resize(n, 0.0);
    t.block = (0..n as u16).collect();
    t.climbable.resize(n, false);
    t.support_keep.resize(n, 0);
    t.no_bounce.resize(n, false);
    t.suff_rule.resize(n, crate::SUFF_NEVER);
    t.suffocating.resize(n, false);
    let (air, water) = ((Fluid::None, 0.0), (Fluid::Water, 8.0 / 9.0));
    let of = [air, air, water, air, air, air, air, air, air, water, water];
    t.fluids = FluidTables::from_parts(of.map(|(f, _)| f).to_vec(), of.map(|(_, h)| h).to_vec());
    for s in [WATER, COLUMN, SUCTION] {
        t.fluids.source[s as usize] = true;
    }
    t
}

/// Blocks given one by one, over a floor at y = 0 when `floor` is not air; elsewhere `rest`.
struct Cells {
    floor: u32,
    rest: fn(i32) -> u32,
    at: Vec<([i32; 3], u32)>,
}

impl World for Cells {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        let own = self.at.iter().find(|(p, _)| *p == [x, y, z]).map(|&(_, s)| s);
        Some(own.unwrap_or_else(|| if y < 0 { self.floor } else { (self.rest)(y) }))
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        match self.state(x, y, z) {
            Some(STONE | SLIME) => out.push(Aabb { min: [0.0; 3], max: [1.0; 3] }),
            Some(HONEY) => out.push(Aabb { min: [0.0625, 0.0, 0.0625], max: [0.9375; 3] }),
            _ => {}
        }
        false
    }
}

fn air(_: i32) -> u32 {
    AIR
}

/// Every cell the vehicle can touch from [0.5, 0, 0.5], filled with `s`.
fn around(s: u32) -> Vec<([i32; 3], u32)> {
    let cells = (-1..=2).flat_map(|x| (0..=2).flat_map(move |y| (-1..=2).map(move |z| [x, y, z])));
    cells.map(|p| (p, s)).collect()
}

fn boat() -> Mount {
    Mount::new(Kind::Boat, [0.5, 0.0, 0.5], 0.0, 0.0, 1.375, 0.5625)
}

/// Movement along z of the second tick going forward in `at`, over the same movement in the open
/// (the first tick meets the block, the second one is slowed down).
fn slowed(mount: impl Fn() -> Mount, at: Vec<([i32; 3], u32)>) -> f64 {
    let t = effects();
    let second = |at: Vec<([i32; 3], u32)>| {
        let w = Cells { floor: STONE, rest: air, at };
        let mut m = mount();
        m.tick(&pilot(forward()), &w, &t);
        let z = m.pos[2];
        m.tick(&pilot(forward()), &w, &t);
        m.pos[2] - z
    };
    second(at) / second(Vec::new())
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0e-9
}

/// A steered horse used to gallop through cobwebs at full speed, and the server took it.
#[test]
fn ridden_horse_is_held_by_a_cobweb() {
    let k = slowed(horse, around(WEB));
    assert!(near(k, 0.25), "cobweb: {k}");
    let weaving = || {
        let mut m = horse();
        m.effects.weaving = true;
        m
    };
    let k = slowed(weaving, around(WEB));
    assert!(near(k, 0.5), "cobweb with Weaving: {k}");
    let k = slowed(boat, around(WEB));
    assert!(near(k, 0.25), "boat in a cobweb: {k}");
    // Its own speed is gone: once out, it starts again from rest.
    let t = effects();
    let w = Cells { floor: STONE, rest: air, at: around(WEB) };
    let mut m = horse();
    m.vel = [0.0, 0.0, 0.5];
    m.tick(&pilot(Controls::default()), &w, &t);
    m.tick(&pilot(Controls::default()), &w, &t);
    assert_eq!(m.vel[2], 0.0, "speed kept in the cobweb");
}

#[test]
fn berries_slow_a_horse_not_a_boat() {
    let k = slowed(horse, around(BERRIES));
    assert!(near(k, f(0.8)), "horse: {k}");
    let k = slowed(boat, around(BERRIES));
    assert!(near(k, 1.0), "boat: {k}");
}

#[test]
fn powder_snow_holds_a_boat_but_a_horse_only_by_its_feet() {
    let beside = || vec![([1, 0, 0], SNOW)];
    let k = slowed(boat, beside());
    assert!(near(k, f(0.9)), "boat touching it: {k}");
    let k = slowed(horse, beside());
    assert!(near(k, 1.0), "horse touching it: {k}");
    let k = slowed(horse, vec![([0, 0, 0], SNOW)]);
    assert!(near(k, f(0.9)), "horse standing in it: {k}");
}

/// What the column block at (0, 1, 0) adds to the vertical speed of a boat in water up to `top`.
fn column_push(column: u32, top: i32) -> f64 {
    let t = effects();
    let vy = |s: u32| {
        // The boat sits in the layer y = 1.
        let rest: fn(i32) -> u32 = if top == 1 { |y| if y <= 1 { WATER } else { AIR } } else { |_| WATER };
        let w = Cells { floor: STONE, rest, at: vec![([0, 1, 0], s)] };
        let mut m = Mount::new(Kind::Boat, [0.5, 1.2, 0.5], 0.0, 0.0, 1.375, 0.5625);
        m.tick(&pilot(Controls::default()), &w, &t);
        m.vel[1]
    };
    vy(column) - vy(WATER)
}

/// The crossed-block pass runs twice for a boat; a column open to the air leaves its speed alone
/// (the server throws it out later).
#[test]
fn boat_under_a_bubble_column_is_pushed_twice() {
    let (up, down) = (column_push(COLUMN, 9), column_push(SUCTION, 9));
    assert!(near(up, 0.12), "up: {up}");
    assert!(near(down, -0.06), "down: {down}");
    assert_eq!(column_push(COLUMN, 1), 0.0, "open column");
}

#[test]
fn ridden_horse_slides_along_honey() {
    let t = effects();
    let fall = |at: Vec<([i32; 3], u32)>| {
        let w = Cells { floor: AIR, rest: air, at };
        let mut m = horse();
        // Its side reaches into the hollow sixteenth of the honey block's cell.
        m.pos = [1.0 + 0.03 - m.width / 2.0, 10.0, 0.5];
        (m.vel, m.fall_distance) = ([0.0, -0.5, 0.0], 5.0);
        m.tick(&pilot(Controls::default()), &w, &t);
        m
    };
    let free = fall(Vec::new());
    assert!(free.vel[1] < -0.5 && free.fall_distance > 5.0);
    let held = fall((7..13).map(|y| ([1, y, 0], HONEY)).collect());
    assert!(near(held.vel[1], (-0.05 - 0.08) * f(0.98)), "speed {}", held.vel[1]);
    // Forgotten by the honey, then the descent of the tick itself.
    assert_eq!(held.fall_distance, 0.5);
}

#[test]
fn slime_brakes_a_boat_twice() {
    let t = effects();
    let after = |mount: fn() -> Mount, floor: u32| {
        let w = Cells { floor, rest: air, at: Vec::new() };
        let mut m = mount();
        m.tick(&pilot(Controls::default()), &w, &t);
        m.tick(&pilot(forward()), &w, &t);
        m.vel[2]
    };
    let k = after(boat, SLIME) / after(boat, STONE);
    assert!(near(k, 0.4 * 0.4), "boat: {k}");
    let k = after(horse, SLIME) / after(horse, STONE);
    // Gravity already pulls the horse down when the pass runs.
    assert!(near(k, 0.4 + 0.08 * f(0.98) * 0.2), "horse: {k}");
}
