//! What the player and a piloted mount report of a fall that water, a web, a ladder or an effect
//! forgets, and what the currents do to them. Synthetic world: a stone floor under y = 0, one kind of block on it.

use super::*;
use crate::mounts::{Controls, Kind, Mount, Pilot};
use crate::{Aabb, FluidTables, Input, Player};

const AIR: u32 = 0;
const STONE: u32 = 1;
const WATER: u32 = 2;
const WEB: u32 = 3;
const LADDER: u32 = 4;
const LAVA: u32 = 5;
const LOW_LAVA: u32 = 6;
const PORTAL: u32 = 7;
const LOW_WATER: u32 = 8;
const STATES: usize = 9;

fn tables() -> Tables {
    let full = vec![Aabb { min: [0.0; 3], max: [1.0; 3] }];
    let mut shapes = vec![vec![]; STATES];
    shapes[STONE as usize] = full;
    let mut kind = vec![Fluid::None; STATES];
    let mut height = vec![0.0; STATES];
    for (s, k, h) in [
        (WATER, Fluid::Water, 8.0 / 9.0),
        (LAVA, Fluid::Lava, 8.0 / 9.0),
        (LOW_LAVA, Fluid::Lava, 4.0 / 9.0),
        (LOW_WATER, Fluid::Water, 4.0 / 9.0),
    ] {
        (kind[s as usize], height[s as usize]) = (k, h);
    }
    let mut web = vec![0; STATES];
    web[WEB as usize] = inside::WEB;
    let mut climbable = vec![false; STATES];
    climbable[LADDER as usize] = true;
    let mut special = crate::Special { kind: vec![0; STATES], ..Default::default() };
    special.kind[PORTAL as usize] = crate::SP_END_PORTAL;
    Tables {
        shapes,
        top: Vec::new(),
        oversized: vec![false; STATES],
        shape_reach: Aabb::EVERYWHERE,
        common_shape_reach: Aabb::EVERYWHERE,
        shape_extent: Vec::new(),
        friction: vec![0.6; STATES],
        speed_factor: vec![1.0; STATES],
        jump_factor: vec![1.0; STATES],
        fluids: FluidTables::from_parts(kind, height),
        bounce: vec![0.0; STATES],
        inside: web,
        block: (0..STATES as u16).collect(),
        climbable,
        support_keep: vec![0; STATES],
        no_bounce: vec![false; STATES],
        lily_pad: u16::MAX,
        suff_rule: vec![crate::SUFF_NEVER; STATES],
        suffocating: vec![false; STATES],
        air: Vec::new(),
        special,
        piston: Default::default(),
    }
}

/// Stone under y = 0, then `depth` layers of `block`, a wall of stone from z = 2 on if asked.
struct Layer {
    block: u32,
    depth: i32,
    wall: bool,
}

impl World for Layer {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        Some(match y {
            _ if y < 0 || (self.wall && z >= 2) => STONE,
            // The lava runs towards +x.
            _ if y < self.depth && self.block == LAVA && x > 0 => LOW_LAVA,
            _ if y < self.depth => self.block,
            _ => AIR,
        })
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        if self.state(x, y, z) == Some(STONE) {
            out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
        }
        false
    }
}

fn layer(block: u32) -> Layer {
    Layer { block, depth: 1, wall: false }
}

/// Greatest fall a player dropped from `height` reports before it rests on the stone.
fn player_lands(w: &Layer, t: &Tables, height: f64) -> f64 {
    let mut p = Player::new([0.5, height, 0.5], 0.0, 0.0);
    let mut fall = 0.0f64;
    for _ in 0..800 {
        fall = fall.max(p.tick(Input::default(), w, t).landed_on.map_or(0.0, |l| l.1));
    }
    assert!(p.pos[1] < 1.0e-3, "setup: at the bottom, at {:?}", p.pos);
    fall
}

fn pilot() -> Pilot {
    Pilot { yaw: 0.0, pitch: 0.0, controls: Controls::default(), sprinting: false }
}

/// Same for a mount without a rider's input.
fn mount_lands(w: &Layer, t: &Tables, mut m: Mount) -> f64 {
    let mut fall = 0.0f64;
    for _ in 0..3000 {
        m.tick(&pilot(), w, t);
        fall = fall.max(m.landed_on.take().map_or(0.0, |l| l.1));
        if m.on_ground {
            break;
        }
    }
    assert!(m.on_ground, "setup: at the bottom, at {:?}", m.pos);
    fall
}

fn horse(height: f64) -> Mount {
    let kind = Kind::Equine { float: false, water_slowdown: 0.8 };
    Mount::new(kind, [0.5, height, 0.5], 0.0, 0.0, 1.396, 1.6)
}

/// Heights whose last tick ends the fall through the layer at different places of the tick.
fn heights() -> impl Iterator<Item = f64> {
    (0..40).map(|i| 18.0 + 0.1 * f64::from(i))
}

/// A fall of about 20 blocks through one block of water, a web or a ladder hurts nobody; on the bare
/// floor it does, through an End portal too for the player's own client (the server knows better).
#[test]
fn a_player_lands_unhurt_through_one_block_that_forgets_the_fall() {
    let t = tables();
    let p = Player::new([0.0; 3], 0.0, 0.0);
    for h in heights() {
        for block in [WATER, WEB, LADDER] {
            let fall = player_lands(&layer(block), &t, h);
            assert_eq!(p.fall_damage(fall, 1.0), 0.0, "block {block} from {h}: fall of {fall}");
        }
        for block in [AIR, PORTAL] {
            let fall = player_lands(&layer(block), &t, h);
            assert!((fall - h).abs() < 1.0e-9, "block {block} from {h}: {fall}");
        }
    }
}

/// Same for a piloted mount, and for one under slow falling
/// or levitation, whatever the height.
#[test]
fn a_mount_lands_unhurt_where_its_fall_is_forgotten() {
    let t = tables();
    for h in heights() {
        for block in [WATER, WEB, LADDER] {
            let fall = mount_lands(&layer(block), &t, horse(h));
            assert!(fall < 3.0, "block {block} from {h}: fall of {fall}");
        }
        for block in [AIR, PORTAL] {
            let fall = mount_lands(&layer(block), &t, horse(h));
            assert!((fall - h).abs() < 1.0e-9, "block {block} from {h}: {fall}");
        }
    }
    let mut slow = horse(20.0);
    slow.effects.slow_falling = true;
    assert!(mount_lands(&layer(AIR), &t, slow) < 1.0, "slow falling");
    let mut lifted = horse(20.0);
    lifted.effects.levitation = Some(0);
    lifted.fall_distance = 30.0;
    lifted.tick(&pilot(), &layer(AIR), &t);
    assert_eq!(lifted.fall_distance, 0.0, "levitation");
}

/// Lava halves the fall at every tick, for the player and for its mount.
#[test]
fn lava_halves_the_fall() {
    let t = tables();
    let w = Layer { block: LAVA, depth: 8, wall: false };
    let mut p = Player::new([-5.5, 4.0, 0.5], 0.0, 0.0);
    p.fall_distance = 16.0;
    let mut m = horse(4.0);
    m.pos[0] = -5.5;
    m.fall_distance = 16.0;
    for left in [8.0, 4.0, 2.0] {
        p.tick(Input::default(), &w, &t);
        m.tick(&pilot(), &w, &t);
        // Plus the little it sinks meanwhile.
        for fall in [p.fall_distance, m.fall_distance] {
            assert!((left..left + 0.2).contains(&fall), "{fall}, expected {left}");
        }
    }
}

/// A block that cancels falls forgets what was fallen before the tick, not the descent of the tick
/// itself; the water crossed forgets both, even when the feet end under it.
#[test]
fn a_descent_through_a_block_counts_for_its_own_tick() {
    let t = tables();
    let mut p = Player::new([0.5, 1.5, 0.5], 0.0, 0.0);
    (p.vel[1], p.fall_distance) = (-3.0, 10.0);
    let landed = p.tick(Input::default(), &layer(LADDER), &t).landed_on.expect("landed");
    assert_eq!(landed, ([0, -1, 0], 1.5));
    let mut p = Player::new([0.5, 1.5, 0.5], 0.0, 0.0);
    (p.vel[1], p.fall_distance) = (-3.0, 10.0);
    assert_eq!(p.tick(Input::default(), &layer(WATER), &t).landed_on, None);
    assert_eq!((p.pos[1], p.fall_distance), (0.0, 0.0));
}

/// Only the path of the feet counts for a block that cancels falls: a ladder brushed by the side of
/// the body changes nothing.
#[test]
fn a_ladder_beside_the_feet_keeps_the_fall() {
    let (t, seen) = (tables(), &mut Vec::new());
    let cross = |x: f64, seen: &mut Vec<_>| {
        let path = [([x, 1.5, 0.5], [x, 0.0, 0.5], None)];
        let at = |p: [f64; 3]| Aabb { min: [p[0] - 0.3, p[1], p[2] - 0.3], max: [p[0] + 0.3, p[1] + 1.8, p[2] + 0.3] };
        crossed_by_fall(path.into_iter(), at, |_| false, seen, &OneCell(LADDER), &t)
    };
    assert!(cross(0.5, seen).forgotten);
    assert!(!cross(1.1, seen).forgotten, "the ladder is brushed");
    let inside = |from: f64, to: f64| path_enters(cell_box([0; 3], 1.0), [0.5, from, 0.5], [0.5, to, 0.5]);
    assert!(inside(1.0, 0.5) && inside(1.5, -0.5) && inside(0.5, 0.0));
    assert!(!inside(1.5, 1.0) && !inside(0.0, -0.5) && !inside(0.5, 0.5));
}

/// One block at the origin, nothing else.
struct OneCell(u32);

impl World for OneCell {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        Some(if [x, y, z] == [0; 3] { self.0 } else { AIR })
    }

    fn collision(&self, _: i32, _: i32, _: i32, _: &mut Vec<Aabb>) -> bool {
        false
    }
}

/// The current pushes once a tick, with its least push for a body at rest; one that already moves
/// gets the current alone.
#[test]
fn a_current_pushes_once_a_tick() {
    let t = tables();
    let mut p = Player::new([0.5, 0.0, 0.5], 0.0, 0.0);
    p.tick(Input::default(), &layer(LAVA), &t);
    // Halved by the lava.
    assert!((p.vel[0] - 0.0045 * 0.5).abs() < 1.0e-12, "{}", p.vel[0]);
    let pushed = |vx: f64| {
        let mut v = [vx, 0.0, 0.0];
        let feet = [0.5, 0.0, 0.5];
        let b = Aabb { min: [0.4, 0.0, 0.4], max: [0.6, 0.2, 0.6] };
        crate::scan_fluids_entity(&layer(LAVA), &t, &b, feet, 0.1, true, false, &mut v);
        v[0] - vx
    };
    for (vx, push) in [(0.0, 0.0045), (0.0006, 0.0045), (0.0007, 0.007 / 3.0), (-0.004, 0.0045), (-0.0054, 0.007 / 3.0)] {
        assert!((pushed(vx) - push).abs() < 1.0e-12, "at {vx}: {}", pushed(vx));
    }
}

/// Water running east: sources up to x = 0, lower running water after.
struct Stream;

impl World for Stream {
    fn state(&self, x: i32, y: i32, _: i32) -> Option<u32> {
        Some(match y {
            _ if y < 0 => STONE,
            0 if x <= 0 => WATER,
            0 => LOW_WATER,
            _ => AIR,
        })
    }

    fn collision(&self, _: i32, y: i32, _: i32, out: &mut Vec<Aabb>) -> bool {
        if y < 0 {
            out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
        }
        false
    }
}

/// A body across a source and running water is pushed once: both are the same water.
#[test]
fn sources_and_running_water_push_once() {
    let mut t = tables();
    t.fluids.source[WATER as usize] = true;
    let pushed = |x: f64| {
        let mut v = [0.0; 3];
        let b = Aabb { min: [x - 0.1, 0.0, 0.4], max: [x + 0.1, 0.8, 0.6] };
        crate::scan_fluids_entity(&Stream, &t, &b, [x, 0.0, 0.5], 0.1, true, false, &mut v);
        v[0]
    };
    assert!((pushed(0.5) - 0.014).abs() < 1.0e-12, "source: {}", pushed(0.5));
    assert!((pushed(1.5) - 0.014).abs() < 1.0e-12, "running: {}", pushed(1.5));
    assert!((pushed(1.0) - 0.014).abs() < 1.0e-12, "both: {}", pushed(1.0));
}

/// Against the wall of a pool, only a player that jumps climbs out of it.
#[test]
fn a_player_leaves_the_water_by_jumping_only() {
    let t = tables();
    let w = Layer { block: WATER, depth: 1, wall: true };
    let out = |input: Input| {
        let mut p = Player::new([0.5, 0.5, 1.6], 0.0, 0.0);
        p.vel[2] = 0.3;
        p.tick(input, &w, &t);
        assert!(p.horizontal_collision, "setup: against the wall");
        p.vel[1]
    };
    assert_eq!(out(Input { jump: true, ..Input::default() }), f64::from(0.3f32));
    assert!(out(Input { forward: true, ..Input::default() }) < 0.0);
}

/// One block deep over a floor, `0` west of x = 1 and `1` east of it.
struct Pair(u32, u32);

impl World for Pair {
    fn state(&self, x: i32, y: i32, _: i32) -> Option<u32> {
        Some(match y {
            0 if x < 1 => self.0,
            0 => self.1,
            _ => AIR,
        })
    }

    fn collision(&self, _: i32, y: i32, _: i32, out: &mut Vec<Aabb>) -> bool {
        if y < 0 {
            out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
        }
        false
    }
}

/// Standing in water and lava, the player swims up as soon as either is deep enough, and jumps from
/// the ground when both are films.
#[test]
fn a_player_swims_up_in_any_fluid_deep_enough() {
    let mut t = tables();
    for s in [LOW_WATER, LOW_LAVA] {
        t.fluids.height[s as usize] = 2.0 / 9.0;
    }
    let rise = |west: u32, east: u32| {
        let mut p = Player::new([1.0, 0.0, 0.5], 0.0, 0.0);
        let w = Pair(west, east);
        for _ in 0..3 {
            p.tick(Input::default(), &w, &t);
        }
        let from = p.pos[1];
        p.tick(Input { jump: true, ..Input::default() }, &w, &t);
        p.pos[1] - from
    };
    for (west, east) in [(WATER, LOW_LAVA), (LOW_WATER, LAVA), (WATER, LAVA)] {
        assert!((0.0..0.1).contains(&rise(west, east)), "{west} and {east}: {}", rise(west, east));
    }
    assert!(rise(LOW_WATER, LOW_LAVA) > 0.3, "{}", rise(LOW_WATER, LOW_LAVA));
}

/// A horse pushed against a wall behind a ladder does not climb, a pig does; the ladder forgets the
/// fall of both.
#[test]
fn a_horse_never_climbs() {
    let t = tables();
    let w = Layer { block: LADDER, depth: 30, wall: true };
    let forward = Pilot { controls: Controls::from_input(Input { forward: true, ..Default::default() }), ..pilot() };
    let pig = |height| Mount::new(Kind::Pig, [0.5, height, 0.5], 0.0, 0.0, 0.9, 0.9);
    let (mut h, mut p) = (horse(0.0), pig(0.0));
    let (mut horse_top, mut pig_top) = (0.0f64, 0.0f64);
    for _ in 0..100 {
        h.tick(&forward, &w, &t);
        p.tick(&forward, &w, &t);
        (horse_top, pig_top) = (horse_top.max(h.pos[1]), pig_top.max(p.pos[1]));
    }
    assert!(h.horizontal_collision && p.horizontal_collision, "setup: both against the wall");
    assert_eq!(horse_top, 0.0, "the horse climbs");
    assert!(pig_top > 2.0, "the pig does not climb: {pig_top}");
    // No wall: a pig walks by itself.
    let w = Layer { wall: false, ..w };
    assert!(mount_lands(&w, &t, horse(4.0)) < 1.0, "the ladder keeps the horse's fall");
    assert!(mount_lands(&w, &t, pig(4.0)) < 1.0, "the ladder keeps the pig's fall");
}
