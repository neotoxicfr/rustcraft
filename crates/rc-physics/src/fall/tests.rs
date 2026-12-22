//! What the player and a piloted mount report of a fall that water, a web, a ladder, an End portal
//! or an effect forgets. Synthetic world: a stone floor under y = 0, one kind of block on it.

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
const STATES: usize = 8;

fn tables() -> Tables {
    let full = vec![Aabb { min: [0.0; 3], max: [1.0; 3] }];
    let mut shapes = vec![vec![]; STATES];
    shapes[STONE as usize] = full;
    let mut kind = vec![Fluid::None; STATES];
    let mut height = vec![0.0; STATES];
    for (s, k, h) in [(WATER, Fluid::Water, 8.0 / 9.0), (LAVA, Fluid::Lava, 8.0 / 9.0), (LOW_LAVA, Fluid::Lava, 4.0 / 9.0)] {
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

/// A fall of about 20 blocks through one block of water, a web, a ladder or an End portal hurts
/// nobody; on the bare floor it does.
#[test]
fn a_player_lands_unhurt_through_one_block_that_forgets_the_fall() {
    let t = tables();
    let p = Player::new([0.0; 3], 0.0, 0.0);
    for h in heights() {
        for block in [WATER, WEB, LADDER, PORTAL] {
            let fall = player_lands(&layer(block), &t, h);
            assert_eq!(p.fall_damage(fall, 1.0), 0.0, "block {block} from {h}: fall of {fall}");
        }
        let fall = player_lands(&layer(AIR), &t, h);
        assert!((fall - h).abs() < 1.0e-9, "dry from {h}: {fall}");
    }
}

/// Same for a piloted mount (the End portal is the player's alone), and for one under slow falling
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

/// Out of water, the fluids are read again once moved: the current of the lava pushes twice a
/// tick, and the water reached is known at the end of the same tick.
#[test]
fn fluids_are_read_again_where_the_movement_ends() {
    let t = tables();
    let mut p = Player::new([0.5, 0.0, 0.5], 0.0, 0.0);
    p.tick(Input::default(), &layer(LAVA), &t);
    // At rest: least push 0.0045, then the current's own 0.0023333; halved by the lava.
    let expected = (0.004_500_000_000_000_000_5 + 0.002_333_333_333_333_333_5) * 0.5;
    assert!((p.vel[0] - expected).abs() < 1.0e-12, "{} expected {expected}", p.vel[0]);

    let mut p = Player::new([0.5, 1.0, 0.5], 0.0, 0.0);
    p.vel[1] = -0.5;
    p.tick(Input::default(), &layer(WATER), &t);
    assert!(p.water_height > 0.0, "the water reached is not seen yet");
    assert_eq!(p.fall_distance, 0.0);
}

/// A horse pushed against a wall behind a ladder does not climb, and falls along it like in the
/// open; a pig climbs, and its fall is forgotten.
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
    // Low enough to stay under one block a tick (no ray); no wall, a pig walks by itself.
    let w = Layer { wall: false, ..w };
    assert!((mount_lands(&w, &t, horse(4.0)) - 4.0).abs() < 1.0e-9, "the ladder forgets the horse's fall");
    assert!(mount_lands(&w, &t, pig(4.0)) < 1.0, "the ladder keeps the pig's fall");
}
