//! What a tick asks of the application for an erupting geyser (the column that lifts) and for a
//! conduit (its particles). 26.3 data.

use super::*;
use crate::particles::Kind as P;

const AT: [i32; 3] = [5, 70, 5];

fn data() -> std::sync::Arc<VersionData> {
    std::sync::Arc::new(rc_data::load_cached(rc_data::game::VERSION).expect("game data in cache"))
}

fn default_state(d: &VersionData, name: &str) -> u32 {
    d.blocks.iter().find(|b| b.name == name).expect(name).default_state
}

fn sulfur(d: &VersionData, activity: &str) -> u32 {
    let b = d.blocks.iter().find(|b| b.name == "minecraft:potent_sulfur").expect("sulfur");
    (b.first_state..b.first_state + b.state_count)
        .find(|&s| d.state_properties(s).any(|p| p == ("potent_sulfur_state", activity)))
        .expect(activity)
}

/// Blocks above [`AT`] and the block at [`AT`]; air elsewhere.
fn column(at: u32, above: Vec<u32>) -> impl Fn(i32, i32, i32) -> u32 {
    move |x, y, z| match (x, z) {
        (5, 5) if y == AT[1] => at,
        (5, 5) if y > AT[1] => above.get((y - AT[1] - 1) as usize).copied().unwrap_or(0),
        _ => 0,
    }
}

fn tick(
    bes: &mut BlockEntities,
    state: &dyn Fn(i32, i32, i32) -> u32,
    living: &dyn Fn(u128) -> Option<LivingBody>,
    game_time: i64,
) -> Vec<Emit> {
    let w = TickWorld { state, surface: &|_, _| 0, players: &[], named: &[], living, game_time, min_y: -64 };
    let mut out = Vec::new();
    bes.tick(&w, &mut out);
    out
}

/// Launches asked by three ticks of a sulfur in `activity` with `above` over it.
fn launches(d: &std::sync::Arc<VersionData>, activity: &str, above: Vec<u32>) -> Vec<Vec<GeyserLaunch>> {
    let s = sulfur(d, activity);
    let mut bes = BlockEntities::new(d.clone());
    let e = bes.create(s, carrier("potent_sulfur").unwrap());
    bes.place(AT, e);
    let state = column(s, above);
    (7..10)
        .map(|t| {
            tick(&mut bes, &state, &|_| None, t);
            std::mem::take(&mut bes.launches)
        })
        .collect()
}

/// Every tick of an eruption asks for the column: six blocks per water block, cut under the first
/// block that stops it; none without an eruption or without an outlet.
#[test]
fn erupting_sulfur_asks_for_a_launch_every_tick() {
    let d = data();
    let (water, stone) = (default_state(&d, "minecraft:water"), default_state(&d, "minecraft:stone"));
    let scaffolding = default_state(&d, "minecraft:scaffolding");
    let free = GeyserLaunch::new(AT, 2, 12);
    assert_eq!((free.area.min, free.area.max), ([5.0, 71.0, 5.0], [6.0, 83.0, 6.0]));
    assert_eq!(free.max_speed, f64::from(0.3f32) + 0.2);
    assert_eq!(launches(&d, "erupting", vec![water, water]), vec![vec![free]; 3]);
    assert_eq!(launches(&d, "continuous", vec![water, water]), vec![vec![free]; 3]);
    let cut = GeyserLaunch::new(AT, 2, 3);
    assert_eq!(launches(&d, "erupting", vec![water, water, 0, stone]), vec![vec![cut]; 3]);
    assert_eq!(launches(&d, "erupting", vec![water, water, 0, scaffolding]), vec![vec![free]; 3]);
    assert!(launches(&d, "erupting", vec![water, stone]).iter().all(Vec::is_empty), "no outlet");
    assert!(launches(&d, "dormant", vec![water, water]).iter().all(Vec::is_empty));
}

/// Scaffolding on the water lets the gas and the geyser out (its platform is only there for who
/// stands above it), powder snow too; stone keeps them in.
#[test]
fn gas_goes_through_scaffolding() {
    let d = data();
    let gas = crate::particles::GasTables::new(&d);
    let water = default_state(&d, "minecraft:water");
    let outlet = |name: &str| gas.source(column(0, vec![water, default_state(&d, name)]), AT);
    assert_eq!(outlet("minecraft:scaffolding"), Some([5, 72, 5]));
    assert_eq!(outlet("minecraft:powder_snow"), Some([5, 72, 5]));
    assert_eq!(outlet("minecraft:stone"), None);
}

/// Conduit at [`AT`] with the first `frame` blocks of its frame, all its water but `dry`.
fn conduit(d: &std::sync::Arc<VersionData>, frame: usize, dry: bool, target: Option<u128>) -> Vec<Vec<Emit>> {
    let (water, prismarine) = (default_state(d, "minecraft:water"), default_state(d, "minecraft:prismarine"));
    // The ring of the plane y = 0: 16 places.
    let ring: Vec<[i32; 3]> = (-2..=2)
        .flat_map(|x: i32| (-2..=2).map(move |z: i32| [x, 0, z]))
        .filter(|p| p[0].abs() == 2 || p[2].abs() == 2)
        .take(frame)
        .collect();
    let state = |x: i32, y: i32, z: i32| {
        let o = [x - AT[0], y - AT[1], z - AT[2]];
        if ring.contains(&o) {
            prismarine
        } else if o.iter().all(|v| v.abs() <= 1) && !(dry && o == [1, 1, 1]) {
            water
        } else {
            0
        }
    };
    let mut bes = BlockEntities::new(d.clone());
    let block = d.blocks.iter().position(|b| b.name == "minecraft:prismarine").unwrap();
    bes.set_block_tags(&[("minecraft:conduit_effect_block".into(), vec![block as i32])]);
    let mut e = bes.create(default_state(d, "minecraft:conduit"), carrier("conduit").unwrap());
    if let Some(u) = target {
        let words = (0..4).map(|i| (u >> (96 - 32 * i)) as u32 as i32).collect();
        e.data = bes.parse(Kind::Conduit, &Nbt::Compound(vec![("Target".into(), Nbt::IntArray(words))]));
    }
    bes.place(AT, e);
    let known = LivingBody { pos: [8.0, 60.0, 9.0], eye: 1.5, width: 0.5, height: 2.0 };
    (0..400).map(|t| tick(&mut bes, &state, &|u| (u == 7).then_some(known), t)).collect()
}

/// Ten frame blocks are not enough to start the conduit but already send their particles, one tick
/// in 50 each, above it; without all the water around, nothing.
#[test]
fn conduit_frame_sends_particles() {
    let d = data();
    let out: Vec<Emit> = conduit(&d, 10, false, None).concat();
    // 10 blocks for 400 ticks at one in 50: 80 expected.
    assert!((45..=120).contains(&out.len()), "{} particles", out.len());
    for (kind, at, vel) in out {
        assert_eq!(kind, P::Nautilus);
        assert_eq!([at[0], at[2]], [5.5, 5.5]);
        assert!((71.5..=72.1 + 1e-6).contains(&at[1]), "height {}", at[1]);
        // From a block of the ring: its offset, half a block around, one and a half down.
        assert!((-2.0..-1.0).contains(&vel[1]), "{vel:?}");
        assert!(vel[0].abs() <= 2.5 && vel[2].abs() <= 2.5);
        assert!(vel[0].abs() >= 1.5 || vel[2].abs() >= 1.5, "{vel:?}");
    }
    assert!(conduit(&d, 10, true, None).concat().is_empty(), "a water block missing");
}

/// The creature a conduit attacks draws one particle a tick at its eyes; one the client does not
/// know, none.
#[test]
fn conduit_target_draws_a_particle_a_tick() {
    let d = data();
    for tick in conduit(&d, 0, false, Some(7)) {
        let [(P::Nautilus, at, vel)] = tick[..] else { panic!("{tick:?}") };
        assert_eq!(at, [8.0, 61.5, 9.0]);
        assert!(vel[0].abs() <= 1.75 && vel[2].abs() <= 1.75 && (-1.0..1.0).contains(&vel[1]), "{vel:?}");
    }
    assert!(conduit(&d, 0, false, Some(8)).concat().is_empty());
}
