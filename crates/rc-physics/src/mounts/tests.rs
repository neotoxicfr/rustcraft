//! Reference trajectories computed by hand from the constants of `mounts.md` § 3.

use super::*;
use crate::Tables;

mod ecarts_m27;

const AIR: u32 = 0;
const STONE: u32 = 1;
const WATER: u32 = 2;
const ICE: u32 = 3;

fn tables() -> Tables {
    let full = vec![Aabb { min: [0.0; 3], max: [1.0; 3] }];
    let mut fluids = FluidTables::from_parts(
        vec![Fluid::None, Fluid::None, Fluid::Water, Fluid::None],
        vec![0.0, 0.0, 8.0 / 9.0, 0.0],
    );
    fluids.source[2] = true;
    Tables {
        shapes: vec![vec![], full.clone(), vec![], full],
        top: Vec::new(),
        oversized: vec![false; 4],
        shape_reach: Aabb::EVERYWHERE,
        common_shape_reach: Aabb::EVERYWHERE,
        shape_extent: Vec::new(),
        friction: vec![0.6, 0.6, 0.6, 0.98],
        speed_factor: vec![1.0; 4],
        jump_factor: vec![1.0; 4],
        fluids,
        bounce: vec![0.0; 4],
        inside: vec![0; 4],
        block: vec![0, 1, 2, 3],
        climbable: vec![false; 4],
        support_keep: vec![0; 4],
        no_bounce: vec![false; 4],
        lily_pad: u16::MAX,
        suff_rule: vec![crate::SUFF_NEVER; 4],
        suffocating: vec![false; 4],
        air: Vec::new(),
        special: crate::Special::default(),
        piston: Default::default(),
    }
}

use crate::FluidTables;

/// Ground `floor` under y = 0; `water`: a layer of source water at y = 0 above the stone.
struct Flat {
    floor: u32,
    water: bool,
}

impl World for Flat {
    fn state(&self, _x: i32, y: i32, _z: i32) -> Option<u32> {
        Some(match y {
            0 if self.water => WATER,
            -1 if self.water => STONE,
            y if y < 0 => self.floor,
            _ => AIR,
        })
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        if matches!(self.state(x, y, z), Some(STONE | ICE)) {
            out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
        }
        false
    }
}

/// Two ticks without input: the mount lands (gravity follows the first movement).
fn settle(m: &mut Mount, w: &Flat, t: &Tables) {
    for _ in 0..2 {
        m.tick(&pilot(Controls::default()), w, t);
    }
}

fn pilot(c: Controls) -> Pilot {
    Pilot { yaw: 0.0, pitch: 0.0, controls: c, sprinting: false }
}

fn forward() -> Controls {
    Controls::from_input(Input { forward: true, ..Default::default() })
}

fn f(x: f32) -> f64 {
    f64::from(x)
}

/// Boat at equilibrium in calm water: buoyancy 0.65 → surface − y = 0.65 × 0.5625.
fn floating_boat() -> Mount {
    let level = f(8.0 / 9.0);
    let mut m = Mount::new(Kind::Boat, [0.5, level - 0.65 * 0.5625, 0.5], 0.0, 0.0, 1.375, 0.5625);
    m.boat.status = Status::InWater;
    m
}

#[test]
fn boat_accelerates_on_calm_water() {
    let t = tables();
    let w = Flat { floor: STONE, water: true };
    let mut m = floating_boat();
    let (a, k) = (f(0.04), f(0.9));
    let mut v = 0.0;
    let mut z = m.pos[2];
    for _ in 0..5 {
        let out = m.tick(&pilot(forward()), &w, &t);
        assert_eq!(out.paddles, Some((true, true)));
        assert_eq!(m.boat.status, Status::InWater);
        // Damping (0.9) then push (0.04), then movement.
        v = v * k + a;
        z += v;
        assert!((m.pos[2] - z).abs() < 1e-12, "z {} expected {z}", m.pos[2]);
    }
    for _ in 0..300 {
        m.tick(&pilot(forward()), &w, &t);
    }
    // Limit step: 0.04 / (1 − 0.9) = 0.4 block per tick (0.36 after damping).
    let z0 = m.pos[2];
    m.tick(&pilot(forward()), &w, &t);
    assert!((m.pos[2] - z0 - a / (1.0 - k)).abs() < 1e-6);
    assert!((m.pos[1] - (f(8.0 / 9.0) - 0.365_625)).abs() < 1e-3, "floats at {}", m.pos[1]);
}

/// A new boat has no status yet (the game's starts empty): its first tick in water never splashes
/// down to the surface, it floats from where it is.
#[test]
fn new_boat_in_water_does_not_splash_down_on_its_first_tick() {
    let t = tables();
    let w = Flat { floor: STONE, water: true };
    let level = f(8.0 / 9.0);
    let y0 = level - 0.2;
    let mut m = Mount::new(Kind::Boat, [0.5, y0, 0.5], 0.0, 0.0, 1.375, 0.5625);
    m.tick(&pilot(Controls::default()), &w, &t);
    assert_eq!((m.boat.old_status, m.boat.status), (None, Status::InWater));
    let vy = (0.0 - 0.04 + (level - y0) / 0.5625 * (0.04 / 0.65)) * 0.75;
    assert!((m.pos[1] - (y0 + vy)).abs() < 1e-12, "y {} expected {}", m.pos[1], y0 + vy);
    m.tick(&pilot(Controls::default()), &w, &t);
    assert_eq!(m.boat.old_status, Some(Status::InWater), "the second tick remembers the first");
}

#[test]
fn boat_turns_left_in_place() {
    let t = tables();
    let w = Flat { floor: STONE, water: true };
    let mut m = floating_boat();
    let left = Controls::from_input(Input { left: true, ..Default::default() });
    let mut r = 0.0f32;
    let mut yaw = 0.0f32;
    for _ in 0..4 {
        let out = m.tick(&pilot(left), &w, &t);
        // Right paddle alone (meta 12).
        assert_eq!(out.paddles, Some((false, true)));
        r = r * 0.9 - 1.0;
        yaw += r;
        assert!((m.yaw - yaw).abs() < 1e-5);
    }
    // Small forward push (0.005) during the turn: z grows.
    assert!(m.pos[2] > 0.5);
}

#[test]
fn boat_on_land_and_ice() {
    let t = tables();
    for (floor, k) in [(STONE, 0.6f32), (ICE, 0.98)] {
        let w = Flat { floor, water: false };
        let mut m = Mount::new(Kind::Boat, [0.5, 0.0, 0.5], 0.0, 0.0, 1.375, 0.5625);
        // First tick: landed, "on land" state.
        settle(&mut m, &w, &t);
        assert_eq!(m.boat.status, Status::OnLand);
        assert!(m.on_ground);
        let (a, k) = (f(0.04), f(k));
        let mut v = 0.0;
        let mut z = m.pos[2];
        for _ in 0..20 {
            m.tick(&pilot(forward()), &w, &t);
            v = v * k + a;
            z += v;
        }
        assert!((m.pos[2] - z).abs() < 1e-5, "ground {floor}: z {} expected {z}", m.pos[2]);
        assert_eq!(m.pos[1], 0.0);
    }
}

#[test]
fn boat_falls_in_air() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = Mount::new(Kind::Boat, [0.5, 10.0, 0.5], 0.0, 0.0, 1.375, 0.5625);
    let mut vy = 0.0;
    let mut y = 10.0;
    for _ in 0..5 {
        m.tick(&pilot(Controls::default()), &w, &t);
        assert_eq!(m.boat.status, Status::InAir);
        // Gravity 0.04, no vertical drag.
        vy -= 0.04;
        y += vy;
        assert!((m.pos[1] - y).abs() < 1e-12);
    }
}

#[test]
fn boat_bounce_keeps_eight_tenths_of_block_restitution() {
    // Block that gives back all the momentum (slime): the boat, a non-living entity, keeps only 0.8 of it.
    let mut t = tables();
    t.bounce[ICE as usize] = 1.0;
    let w = Flat { floor: ICE, water: false };
    let mut m = Mount::new(Kind::Boat, [0.5, 0.3, 0.5], 0.0, 0.0, 1.375, 0.5625);
    m.vel[1] = -0.46;
    m.tick(&pilot(Controls::default()), &w, &t);
    assert_eq!(m.pos[1], 0.0);
    // Speed before movement −0.5 (gravity 0.04), travelled share 0.3 / 0.5, drag 1.
    let p = 0.3 / 0.5;
    let expected = (p * 0.04 + 0.5) * f(0.8f32);
    assert!((m.vel[1] - expected).abs() < 1e-9, "bounce {} expected {expected}", m.vel[1]);
}

#[test]
fn boat_speed_factor_ignores_waterlogged_blocks() {
    // Flooded block (not a water block): the slowing block's factor still applies.
    let mut t = tables();
    t.speed_factor[ICE as usize] = 0.4;
    t.fluids = FluidTables::from_parts(
        vec![Fluid::Water, Fluid::None, Fluid::Water, Fluid::None],
        vec![0.0, 0.0, 8.0 / 9.0, 0.0],
    );
    let w = Flat { floor: ICE, water: false };
    let m = Mount::new(Kind::Boat, [0.5, 0.0, 0.5], 0.0, 0.0, 1.375, 0.5625);
    assert_eq!(m.speed_factor(&w, &t), 0.4);
}

fn horse() -> Mount {
    let mut m =
        Mount::new(Kind::Equine { float: true, water_slowdown: 0.8 }, [0.5, 0.0, 0.5], 0.0, 0.0, f(1.396_484_4), 1.6);
    m.attrs.movement_speed = 0.225;
    m.attrs.jump_strength = 0.7;
    m.attrs.step_height = 1.0;
    m
}

/// A piloted mount on the ground reports the block under it (its step effect runs on the
/// client too: a redstone ore lights up); in the air it reports none.
#[test]
fn piloted_mount_reports_the_block_stepped_on() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = horse();
    m.pos[1] = 3.0;
    assert_eq!(m.tick(&pilot(Controls::default()), &w, &t).stepped_on, None, "in the air");
    for _ in 0..40 {
        m.tick(&pilot(Controls::default()), &w, &t);
    }
    assert!(m.on_ground);
    assert_eq!(m.tick(&pilot(forward()), &w, &t).stepped_on, Some([0, -1, 0]));
}

/// A piloted mount reports what it landed on and the whole height of its fall, for the sounds of
/// its rider; a boat never does. An equine passes the fall on only when it hurts it (beyond 6
/// blocks, by halves), any other mount always.
#[test]
fn piloted_mount_reports_its_landing() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut boat = Mount::new(Kind::Boat, [0.5, 0.0, 0.5], 0.0, 0.0, 1.375, 0.5625);
    let mut pig = Mount::new(Kind::Pig, [0.5, 0.0, 0.5], 0.0, 0.0, f(0.9), f(0.9));
    let mut horse = horse();
    (horse.attrs.safe_fall_distance, horse.attrs.fall_damage_multiplier) = (6.0, 0.5);
    for (m, lands) in [(&mut boat, false), (&mut pig, true), (&mut horse, true)] {
        m.pos[1] = 9.0;
        for _ in 0..80 {
            m.tick(&pilot(Controls::default()), &w, &t);
        }
        assert!(m.on_ground, "{:?}", m.kind);
        let landed = m.landed_on.take();
        // Its height only: a pig walks by itself.
        assert_eq!(landed.map(|l| l.0[1]), lands.then_some(-1), "{:?}", m.kind);
        assert!(landed.is_none_or(|l| (l.1 - 9.0).abs() < 1.0e-9), "{:?}: {landed:?}", m.kind);
        m.tick(&pilot(Controls::default()), &w, &t);
        assert_eq!(m.landed_on, None, "{:?}: at rest", m.kind);
    }
    assert!(pig.passes_fall(2.0, 1.0));
    assert!(!horse.passes_fall(7.9, 1.0), "less than one of damage");
    assert!(horse.passes_fall(8.0, 1.0));
}

#[test]
fn horse_walks_at_reference_speed() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = horse();
    settle(&mut m, &w, &t);
    assert!(m.on_ground);
    let c = forward();
    assert_eq!(c.zza, 0.98);
    // On the ground: acceleration = speed × input; friction 0.6 × 0.91.
    let a = f(0.98) * f(0.225f64 as f32);
    let k = f(0.6 * 0.91);
    let mut v = 0.0;
    let mut z = m.pos[2];
    for _ in 0..10 {
        m.tick(&pilot(c), &w, &t);
        v += a;
        z += v;
        v *= k;
        assert!((m.pos[2] - z).abs() < 1e-9, "z {} expected {z}", m.pos[2]);
    }
    // Limit: 0.2205 / (1 − 0.546) ≈ 0.4857 block per tick (9.7 m/s).
    for _ in 0..300 {
        m.tick(&pilot(c), &w, &t);
    }
    let z0 = m.pos[2];
    m.tick(&pilot(c), &w, &t);
    assert!((m.pos[2] - z0 - a / (1.0 - k)).abs() < 1e-6);
    // Slowed backward walk (× 0.25) and sideways step (× 0.5).
    let back = Controls::from_input(Input { backward: true, ..Default::default() });
    assert_eq!(m.ridden_input(&pilot(back)), [0.0, 0.0, f(-0.98 * 0.25)]);
}

#[test]
fn horse_charged_jump() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = horse();
    settle(&mut m, &w, &t);
    assert_eq!(pending_scale(100), 1.0);
    assert!((pending_scale(45) - 0.6).abs() < 1e-6);
    m.on_jump(100);
    assert!(m.allow_slide);
    let y0 = m.pos[1];
    m.tick(&pilot(Controls::default()), &w, &t);
    assert_eq!(m.pending_jump, 0.0);
    // v_y = strength × delay = 0.7; then (0.7 − 0.08) × 0.98.
    let vy0 = f(0.7f64 as f32 * 1.0);
    assert!((m.pos[1] - y0 - vy0).abs() < 1e-9);
    m.tick(&pilot(Controls::default()), &w, &t);
    let vy1 = (vy0 - 0.08) * f(0.98);
    assert!((m.pos[1] - y0 - vy0 - vy1).abs() < 1e-9);
    // Jump while moving forward: push 0.4 × delay towards the yaw.
    let mut m = horse();
    settle(&mut m, &w, &t);
    m.on_jump(100);
    m.tick(&pilot(forward()), &w, &t);
    assert!(m.vel[2] > 0.4 * 0.5);
}

/// The mount's own effects drive its physics: jump boost II adds 0.1 × 2 to a full jump;
/// levitation lifts it towards 0.05 × (amplifier + 1) per tick; slow falling caps its descent at
/// the fixed point of (v − 0.01) × 0.98. Fails on the code before (the effects never reached the
/// mount: plain jump, plain fall).
#[test]
fn mount_effects_drive_its_jump_and_fall() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = horse();
    m.effects.set("minecraft:jump_boost", Some(1));
    settle(&mut m, &w, &t);
    m.on_jump(100);
    let y0 = m.pos[1];
    m.tick(&pilot(Controls::default()), &w, &t);
    let boosted = f(0.7f64 as f32 * 1.0 + 0.1 * 2.0);
    assert!((m.pos[1] - y0 - boosted).abs() < 1e-6, "boosted jump {}", m.pos[1] - y0);

    let mut lifted = horse();
    lifted.pos[1] = 5.0;
    lifted.effects.set("minecraft:levitation", Some(0));
    for _ in 0..80 {
        lifted.tick(&pilot(Controls::default()), &w, &t);
    }
    assert!(lifted.pos[1] > 6.0 && lifted.vel[1] > 0.0, "levitation: y {} vy {}", lifted.pos[1], lifted.vel[1]);

    let mut gliding = horse();
    gliding.pos[1] = 300.0;
    gliding.effects.set("minecraft:slow_falling", Some(0));
    for _ in 0..400 {
        gliding.tick(&pilot(Controls::default()), &w, &t);
    }
    assert!((gliding.vel[1] + 0.49).abs() < 1e-3, "slow falling: vy {}", gliding.vel[1]);
}

#[test]
fn pig_follows_the_look() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = Mount::new(Kind::Pig, [0.5, 0.0, 0.5], 0.0, 0.0, 0.9, 0.9);
    m.attrs.movement_speed = 0.25;
    settle(&mut m, &w, &t);
    // Speed 0.25 × 0.225; input (0, 0, 1) even without a key; player's view at 90°.
    let p = Pilot { yaw: 90.0, ..pilot(Controls::default()) };
    let a = f((0.25 * 0.225) as f32);
    let x0 = m.pos[0];
    m.tick(&p, &w, &t);
    assert_eq!(m.yaw, 90.0);
    assert!((m.pos[0] - x0 + a).abs() < 1e-7, "dx {}", m.pos[0] - x0);
    // Acceleration: factor 1 + 1.15 sin(t/T π).
    m.start_boost(140);
    m.tick(&p, &w, &t);
    assert_eq!(m.boost, Some((1, 140)));
    assert!((m.boost_factor() - (1.0 + 1.15 * sin_t(1.0 / 140.0 * std::f32::consts::PI))).abs() < 1e-6);
}

#[test]
fn happy_ghast_level_flight() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = Mount::new(Kind::HappyGhast, [0.5, 10.0, 0.5], 0.0, 0.0, 4.0, 4.0);
    m.attrs.flying_speed = 0.05;
    let c = forward();
    let s = f(0.05f32 * 5.0 / 3.0);
    let input = f(3.9f32) * 0.05;
    let mut v = 0.0;
    let mut z = m.pos[2];
    for _ in 0..200 {
        m.tick(&pilot(c), &w, &t);
        v += input * s;
        z += v;
        v *= f(0.91);
    }
    assert!((m.pos[2] - z).abs() < 1e-9);
    assert_eq!(m.pos[1], 10.0);
    // ≈ 0.18 block per tick on the plateau.
    assert!((v / f(0.91) - input * s / (1.0 - f(0.91))).abs() < 1e-6);
    // Slow turn: 8 % of the yaw difference per tick.
    let p = Pilot { yaw: 100.0, ..pilot(Controls::default()) };
    m.tick(&p, &w, &t);
    assert!((m.yaw - 8.0).abs() < 1e-5);
}

#[test]
fn camel_dash() {
    let t = tables();
    let w = Flat { floor: STONE, water: false };
    let mut m = Mount::new(Kind::Camel, [0.5, 0.0, 0.5], 0.0, 0.0, 1.7, 2.375);
    m.attrs.movement_speed = 0.09;
    m.attrs.jump_strength = 0.42;
    settle(&mut m, &w, &t);
    m.on_jump(100);
    m.tick(&pilot(Controls::default()), &w, &t);
    assert_eq!(m.dash_cooldown, 54);
    assert!(m.dashing);
    // Dash: 22.2222 × 0.09 forward, 1.4285 × 0.42 upward, then the movement.
    let vz = f(22.2222) * 0.09;
    assert!((m.pos[2] - 0.5 - vz).abs() < 1e-6, "dz {}", m.pos[2] - 0.5);
    // The dash adds to the residual vertical speed on the ground (−0.08 × 0.98).
    assert!((m.pos[1] - (f(1.4285) * f(0.42) - 0.08 * f(0.98))).abs() < 1e-9, "y {}", m.pos[1]);
    // During the cooldown, a new strength is ignored.
    m.on_jump(100);
    assert_eq!(m.pending_jump, 0.0);
}

/// Stone ground under y = 0 with, optionally, one solid entity's box and a world border.
struct GroundWithObstacles {
    ground: Flat,
    solid_entity: Option<Aabb>,
    border: Option<crate::WorldBorder>,
}

impl World for GroundWithObstacles {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.ground.state(x, y, z)
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        self.ground.collision(x, y, z, out)
    }

    fn border(&self) -> Option<&crate::WorldBorder> {
        self.border.as_ref()
    }

    fn entity_colliders(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        out.extend(self.solid_entity.filter(|b| b.intersects(area)));
    }
}

/// How far (z of its front) a strider ridden straight ahead for 40 ticks gets in `w`.
fn ridden_strider_front_after_40_ticks(w: &GroundWithObstacles) -> f64 {
    let t = tables();
    let mut m = Mount::new(Kind::Strider, [0.5, 0.0, 0.5], 0.0, 0.0, 0.9, 1.7);
    m.attrs.movement_speed = 0.175;
    for _ in 0..40 {
        m.tick(&pilot(Controls::default()), w, &t);
    }
    m.bounding_box().max[2]
}

/// The ridden strider's lava world forwards the solid entities and the world border of the world
/// it wraps: it stops against a solid entity's face and at the border's edge (it went through both).
#[test]
fn ridden_strider_stops_at_solid_entities_and_the_border() {
    let ground = || Flat { floor: STONE, water: false };
    let open = GroundWithObstacles { ground: ground(), solid_entity: None, border: None };
    assert!(ridden_strider_front_after_40_ticks(&open) > 5.0, "the strider walks ahead");
    let entity = Aabb { min: [0.0, 0.0, 3.0], max: [1.0, 2.0, 4.0] }; // too high to step onto
    let with_entity = GroundWithObstacles { ground: ground(), solid_entity: Some(entity), border: None };
    let front = ridden_strider_front_after_40_ticks(&with_entity);
    assert!((front - 3.0).abs() < 1.0e-9, "against the entity's face: {front}");
    let mut border = crate::WorldBorder::default();
    border.set_size(8.0);
    let with_border = GroundWithObstacles { ground: ground(), solid_entity: None, border: Some(border) };
    let front = ridden_strider_front_after_40_ticks(&with_border);
    assert!((front - 4.0).abs() < 1.0e-9, "at the border's edge: {front}");
}

/// Climbable state without collision, added after the four base states.
const LADDER: u32 = 4;

fn tables_with_ladder() -> Tables {
    let mut t = tables();
    t.shapes.push(vec![]);
    t.oversized.push(false);
    t.friction.push(0.6);
    t.speed_factor.push(1.0);
    t.jump_factor.push(1.0);
    t.bounce.push(0.0);
    t.inside.push(0);
    t.block.push(LADDER as u16);
    t.climbable.push(true);
    t.support_keep.push(0);
    t.no_bounce.push(false);
    t.suff_rule.push(crate::SUFF_NEVER);
    t.suffocating.push(false);
    let mut fluids = FluidTables::from_parts(
        vec![Fluid::None, Fluid::None, Fluid::Water, Fluid::None, Fluid::None],
        vec![0.0, 0.0, 8.0 / 9.0, 0.0, 0.0],
    );
    fluids.source[2] = true;
    t.fluids = fluids;
    t
}

/// Stone ground under y = 0, a stone wall from z = 3 on, a ladder cell at (0, 0, 2).
struct LadderByWall;

impl World for LadderByWall {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        Some(match [x, y, z] {
            [0, 0, 2] => LADDER,
            [_, y, _] if y < 0 => STONE,
            [_, y, z] if z >= 3 && y < 4 => STONE,
            _ => AIR,
        })
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        if self.state(x, y, z) == Some(STONE) {
            out.push(Aabb::UNIT);
        }
        false
    }
}

/// A mount that reaches a climbable block in the same movement that stops it against a wall
/// climbs (vertical speed 0.2 before gravity and drag): the game reads the climbable block where
/// the movement ended, not where it started. A pig: horses never climb.
#[test]
fn mount_climbs_a_ladder_it_reaches_against_a_wall() {
    let t = tables_with_ladder();
    let w = LadderByWall;
    let mut m = Mount::new(Kind::Pig, [0.5, 0.0, 1.5], 0.0, 0.0, 0.9, 0.9);
    for _ in 0..2 {
        m.tick(&pilot(Controls::default()), &w, &t);
    }
    assert!(m.on_ground);
    assert_eq!(m.block_pos(), [0, 0, 1], "starts out of the ladder cell");
    m.vel[2] = 1.2;
    m.tick(&pilot(Controls::default()), &w, &t);
    assert!(m.horizontal_collision);
    assert_eq!(m.block_pos(), [0, 0, 2], "ends in the ladder cell");
    let want = (0.2 - m.attrs.gravity) * f(0.98);
    assert!((m.vel[1] - want).abs() < 1.0e-12, "climbs: {} expected {want}", m.vel[1]);
}

/// Nothing loaded around, the dimension's bottom at y = 0.
struct Unloaded;

impl World for Unloaded {
    fn state(&self, _x: i32, _y: i32, _z: i32) -> Option<u32> {
        None
    }

    fn collision(&self, _x: i32, _y: i32, _z: i32, _out: &mut Vec<Aabb>) -> bool {
        false
    }

    fn min_y(&self) -> i32 {
        0
    }
}

/// Over an unloaded block and below the dimension's bottom, a mount stops falling (vertical speed
/// 0): the bottom is the dimension's, not a fixed −64. The ridden strider's lava world forwards it.
#[test]
fn mount_over_unloaded_blocks_stops_at_the_dimension_bottom() {
    let t = tables();
    for mut m in [horse(), Mount::new(Kind::Strider, [0.5, 0.0, 0.5], 0.0, 0.0, 0.9, 1.7)] {
        m.pos[1] = -10.0;
        for _ in 0..3 {
            m.tick(&pilot(Controls::default()), &Unloaded, &t);
        }
        assert_eq!((m.pos[1], m.vel[1]), (-10.0, 0.0), "{:?}", m.kind);
    }
}

/// Stone ground under y = 0, half blocks from x = 2 on, a stone wall from z = 2 on.
struct StepByWall;

impl World for StepByWall {
    fn state(&self, _x: i32, y: i32, z: i32) -> Option<u32> {
        Some(if y < 0 || (z >= 2 && y < 4) { STONE } else { AIR })
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        if self.state(x, y, z) == Some(STONE) {
            out.push(Aabb::UNIT);
        } else if x >= 2 && y == 0 {
            out.push(Aabb { min: [0.0; 3], max: [1.0, 0.5, 1.0] });
        }
        false
    }
}

/// Bounciness 1 and no vertical speed: a mount that climbs a step while a wall stops it on the
/// other axis has a "vertical impact" of 0.5 for a zero speed. The game refuses the non-finite
/// velocity of that bounce as a whole: the mount keeps the one it had, wall axis included.
#[test]
fn step_up_beside_a_wall_with_bounciness_keeps_the_velocity() {
    let t = tables();
    let mut m = horse();
    m.attrs.bounciness = 1.0;
    m.pos = [1.0, 0.0, 1.0];
    m.on_ground = true;
    m.vel = [0.4, 0.0, 0.4];
    m.do_move(m.vel, &StepByWall, &t, m.step());
    assert!(m.horizontal_collision && m.vertical_collision && !m.on_ground);
    assert!((m.pos[0] - 1.4).abs() < 1.0e-9 && (m.pos[1] - 0.5).abs() < 1.0e-9, "on the step: {:?}", m.pos);
    assert!(m.pos[2] < 1.31, "stopped by the wall: {:?}", m.pos);
    assert_eq!(m.vel, [0.4, 0.0, 0.4]);
}

/// In a column of climbable blocks, a horse and a camel fall like in the air; a pig is held to
/// 0.15 block per tick. Before: all three were held, and climbed against a wall.
#[test]
fn horses_and_camels_never_climb() {
    let mut t = tables();
    t.climbable[AIR as usize] = true;
    let w = Flat { floor: STONE, water: false };
    let horse = Kind::Equine { float: true, water_slowdown: 0.8 };
    for (kind, held) in [(horse, false), (Kind::Camel, false), (Kind::Pig, true)] {
        let mut m = Mount::new(kind, [0.5, 60.0, 0.5], 0.0, 0.0, 0.9, 0.9);
        for _ in 0..20 {
            m.tick(&pilot(Controls::default()), &w, &t);
        }
        let fallen = 60.0 - m.pos[1];
        assert_eq!(fallen <= 20.0 * 0.15 + 1e-6, held, "{kind:?} fell {fallen}");
    }
}
