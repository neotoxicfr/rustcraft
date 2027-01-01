//! What 26.4 changed in the particles: frost crystals, bubbles that pop, the radius of the swirl, lava
//! drops that glow, white ash blown both ways.

use super::tests::engine;
use super::*;

/// Runs `ticks` ticks over an unloaded world (no water, nothing solid), the camera at the origin.
fn run(p: &mut Particles, ticks: usize) {
    let data = rc_data::VersionData::default();
    let phys = rc_physics::Tables::new(&data);
    let grid = ChunkGrid::new(2);
    let w = TickWorld { grid: &grid, min_y: 0, height: 16, phys: &phys, player: None, scope: None };
    for _ in 0..ticks {
        p.tick(&w, [0.0; 3]);
    }
}

fn born(p: &mut Particles, kind: Kind, scale: f32, vel: [f64; 3]) -> &mut P {
    assert!(p.spawn_direct(kind, &Options { scale, ..Options::default() }, [0.5, 4.0, 0.5], vel));
    p.pending.last_mut().expect("just born")
}

/// A frost crystal ignores the velocity it is given, lives 28 to 144 ticks, falls 0.003 faster each
/// tick up to 0.14, spins less and less, and leaves 20 ticks after it lands.
#[test]
fn frost_crystals_drift_down() {
    let mut p = engine(&rc_data::VersionData::default());
    for _ in 0..500 {
        let q = born(&mut p, K::Freezing, 1.0, [5.0; 3]);
        assert!(q.vel[0].abs() <= 0.01 && q.vel[1].abs() <= 0.0025 && q.vel[2].abs() <= 0.01, "{:?}", q.vel);
        assert!((28..=144).contains(&q.life), "{}", q.life);
        assert!(!q.translucent && q.roll.abs() <= 0.25);
    }
    let mut q = p.pending.pop().expect("one of them");
    (q.vel, q.life, q.roll, q.param) = ([0.0; 3], 100, 0.0, [0.05, 0.0, 0.0]);
    let assets = super::tests::assets();
    q.tick(&assets, None);
    // pi x 0.05 x 2 x exp(-1/8), then exp(-2/8) more.
    assert!((q.roll - 0.277_244).abs() < 1e-5 && q.old_roll == 0.0, "{}", q.roll);
    assert!((q.vel[1] + 0.003).abs() < 1e-7 && q.pos[1] == 4.0);
    q.tick(&assets, None);
    assert!((q.roll - 0.521_910).abs() < 1e-5, "{}", q.roll);
    for _ in 0..58 {
        q.tick(&assets, None);
    }
    assert!((q.vel[1] + 0.14).abs() < 1e-7, "{:?}", q.vel);
    q.on_ground = true;
    q.collide = false;
    q.tick(&assets, None);
    assert_eq!((q.age, q.life), (61, 81), "landed");
}

/// A bubble that leaves the water pops as often as its options say, with its sound; never by default
/// in a resource.
#[test]
fn bubbles_pop_out_of_the_water() {
    for (chance, pops) in [(0.0, 0..=0), (0.5, 60..=140), (1.0, 200..=200)] {
        let mut p = engine(&rc_data::VersionData::default());
        for _ in 0..200 {
            born(&mut p, K::BubbleColumnUp, chance, [0.0, 0.04, 0.0]);
        }
        p.quads.append(&mut p.pending);
        run(&mut p, 1);
        let popped = p.quads.iter().chain(&p.pending).filter(|q| q.kind == K::BubblePop).count();
        assert!(pops.contains(&popped), "{chance}: {popped}");
        assert_eq!(p.sounds.len(), popped);
        assert!(p.sounds.iter().all(|s| s.name == "minecraft:block.bubble_column.bubble_pop" && s.volume == 1.0));
        assert!(!p.quads.iter().any(|q| q.kind == K::BubbleColumnUp), "gone with or without a pop");
    }
    let read = |text: &str| Options::from_json(&serde_json::from_str(text).expect("JSON")).scale;
    assert_eq!(read(r#"{"type":"minecraft:bubble_column_up"}"#), 0.0);
    assert_eq!(read(r#"{"type":"bubble_column_up","pop_chance":0.25}"#), 0.25);
    assert_eq!(read(r#"{"type":"current_down","radius":0.5}"#), 0.5);
}

/// The swirl of a whirlpool turns within the radius of its options.
#[test]
fn the_swirl_follows_its_radius() {
    for (radius, vx) in [(0.5, 0.035), (0.6, 0.042)] {
        let mut p = engine(&rc_data::VersionData::default());
        let q = born(&mut p, K::CurrentDown, radius, [0.0; 3]);
        q.tick(&super::tests::assets(), None);
        assert!((q.vel[0] - vx).abs() < 1e-7, "{radius}: {:?}", q.vel);
    }
}

/// Lava drops shine at full block light under the sky of their block.
#[test]
fn lava_drops_glow() {
    let light = |kind| P::base(kind, [0.0; 3], Rng(1)).light_of_kind(0.0, || (3, 7));
    for kind in
        [K::DrippingLava, K::FallingLava, K::LandingLava, K::DrippingDripstoneLava, K::FallingDripstoneLava]
    {
        assert_eq!(light(kind), 240 | 112 << 8, "{kind:?}");
    }
    assert_eq!(light(K::DrippingWater), 48 | 112 << 8);
}

/// White ash is blown to every side, at most 0.19 (and its own noise of 0.1 of the base one).
#[test]
fn white_ash_goes_both_ways() {
    let mut p = engine(&rc_data::VersionData::default());
    let (mut east, mut south) = (0, 0);
    for _ in 0..2000 {
        let v = born(&mut p, K::WhiteAsh, 1.0, [0.0; 3]).vel;
        assert!(v[0].abs() < 0.24 && v[2].abs() < 0.24, "{v:?}");
        east += u32::from(v[0] > 0.0);
        south += u32::from(v[2] > 0.0);
    }
    assert!((900..1100).contains(&east) && (900..1100).contains(&south), "{east} {south}");
}
