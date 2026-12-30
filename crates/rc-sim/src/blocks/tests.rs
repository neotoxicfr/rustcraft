//! Unit tests of the block engine's building blocks (no world).

use rc_data::PropKey;

use super::*;

#[test]
fn java_random_matches_reference() {
    // Reference values of the game's generator for seed 42.
    let mut r = JavaRandom::new(42);
    assert_eq!(r.next_int(), -1170105035);
    assert_eq!(r.next_int_bound(10), 3);
    let mut r = JavaRandom::new(0);
    assert_eq!(r.next_int_bound(100), 60);
    assert!((JavaRandom::new(42).next_double() - 0.7275636800328681).abs() < 1e-15);
}

#[test]
fn java_hash_set_order() {
    // Iteration order of a hashed set of the game for P and its 6 neighbours (§ 3.3):
    // h = (y + 31 z) 31 + x, slot = (h ^ h >>> 16) & 15, increasing slots.
    let p = [0, 0, 0];
    let mut m: JavaMap<()> = JavaMap::new();
    m.insert(p, ());
    for d in Dir::ALL {
        m.insert(rel(p, d), ());
    }
    let order: Vec<P> = m.iter().map(|e| e.0).collect();
    let mut expect: Vec<(u32, usize, P)> = Vec::new();
    let mut all = vec![p];
    all.extend(Dir::ALL.iter().map(|&d| rel(p, d)));
    for (i, q) in all.iter().enumerate() {
        let h = java_hash(*q) as u32;
        expect.push(((h ^ (h >> 16)) & 15, i, *q));
    }
    expect.sort();
    assert_eq!(order, expect.iter().map(|e| e.2).collect::<Vec<_>>());
    assert_eq!(m.len(), 7);
}

#[test]
fn java_map_grows_like_the_game() {
    let mut m: JavaMap<i32> = JavaMap::new();
    for i in 0..13 {
        m.insert([i, 0, 0], i);
    }
    // 13 entries > 12: table of 32 slots; x from 0 to 12 fall in slots 0 to 12.
    let order: Vec<i32> = m.iter().map(|e| e.1).collect();
    assert_eq!(order, (0..13).collect::<Vec<_>>());
    assert_eq!(m.remove([3, 0, 0]), Some(3));
    assert_eq!(m.len(), 12);
}

#[test]
fn directions() {
    for d in Dir::ALL {
        assert_eq!(d.opposite().opposite(), d);
        assert_eq!(Dir::parse(d.name()), Some(d));
    }
    assert_eq!(Dir::North.clockwise(), Dir::East);
    assert_eq!(Dir::West.counter_clockwise(), Dir::South);
}

/// Probe: replays `RUSTCRAFT_PROBE` on a copy of `RUSTCRAFT_SOLO_WORLD`, writes the readout
/// to `RUSTCRAFT_PROBE_OUT` (or the output).
#[test]
#[ignore]
fn probe_script() {
    let (Some(world), Some(data)) = (crate::tests::test_world(), rc_testdata::version_data()) else { return };
    let Some(script) = std::env::var_os("RUSTCRAFT_PROBE") else { return };
    let script = std::fs::read_to_string(script).expect("script");
    // `RUSTCRAFT_PROBE_KEEP`: work on this folder (already copied) and keep it (in-game view).
    let keep = std::env::var_os("RUSTCRAFT_PROBE_KEEP").map(std::path::PathBuf::from);
    let dir = keep.clone().unwrap_or_else(|| crate::tests::fresh_copy(&world, "probe"));
    let mut p = probe::Probe::open(&dir, std::sync::Arc::new(data));
    p.run(&script);
    match std::env::var_os("RUSTCRAFT_PROBE_OUT") {
        Some(out) => std::fs::write(out, &p.out).expect("write"),
        None => print!("{}", p.out),
    }
    drop(p);
    if keep.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Probe on a copy of the test world; `None` without a world. Each scenario lays its own floor
/// ([`BASE`], which reads the chunks of the area).
fn probe(tag: &str) -> Option<(probe::Probe, std::path::PathBuf)> {
    let (world, data) = (crate::tests::test_world()?, rc_testdata::version_data()?);
    let dir = crate::tests::fresh_copy(&world, tag);
    let p = probe::Probe::open(&dir, std::sync::Arc::new(data));
    Some((p, dir))
}

fn name_at(p: &probe::Probe, at: P) -> String {
    probe::state_string(&p.s, p.s.get(at))
}

/// Floor of the scenes, and the player above it: a chunk ticks only near a player (its view distance
/// is 2 here), or forced, and the copy of the test world has no forced chunk.
const BASE: &str = "fill 100 -60 100 131 -60 131 minecraft:stone\nfill 100 -59 100 131 -40 131 minecraft:air\nplayer 116 -30 116 0 0\n";

#[test]
fn wire_line_loses_one_per_block() {
    let Some((mut p, dir)) = probe("wire") else { return };
    let mut s = String::from(BASE);
    s.push_str("setblock 100 -59 105 minecraft:redstone_block\n");
    s.push_str("fill 101 -59 105 117 -59 105 minecraft:redstone_wire\ntick 2\n");
    p.run(&s);
    for i in 1..=17 {
        let want = (16 - i).max(0);
        let got = p.s.view().get_int(p.s.get([100 + i, -59, 105]), PropKey::Power);
        assert_eq!(got, want, "dust {i}");
    }
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn piston_pushes_twelve_not_thirteen() {
    let Some((mut p, dir)) = probe("piston12") else { return };
    let mut s = String::from(BASE);
    s.push_str("setblock 102 -59 110 minecraft:piston[facing=east]\n");
    s.push_str("fill 103 -59 110 114 -59 110 minecraft:stone\n");
    s.push_str("setblock 102 -59 112 minecraft:piston[facing=east]\n");
    s.push_str("fill 103 -59 112 115 -59 112 minecraft:stone\n");
    s.push_str("wait 2\nsetblock 101 -59 110 minecraft:redstone_block\nsetblock 101 -59 112 minecraft:redstone_block\ntick 4\n");
    p.run(&s);
    assert!(name_at(&p, [103, -59, 110]).starts_with("minecraft:piston_head"), "{}", name_at(&p, [103, -59, 110]));
    assert_eq!(name_at(&p, [115, -59, 110]), "minecraft:stone");
    assert_eq!(name_at(&p, [102, -59, 112]), "minecraft:piston[extended=false,facing=east]");
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn water_flows_seven_blocks() {
    let Some((mut p, dir)) = probe("water") else { return };
    let mut s = String::from(BASE);
    s.push_str("setblock 115 -59 115 minecraft:water\ntick 60\n");
    p.run(&s);
    let lvl = |x: i32| p.s.fluid_at([115 + x, -59, 115]).amount;
    assert_eq!((lvl(0), lvl(1), lvl(7), lvl(8)), (8, 7, 1, 0));
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sand_falls_and_lands() {
    let Some((mut p, dir)) = probe("sand") else { return };
    let mut s = String::from(BASE);
    s.push_str("setblock 105 -50 105 minecraft:sand\ntick 40\n");
    p.run(&s);
    assert_eq!(name_at(&p, [105, -59, 105]), "minecraft:sand");
    assert_eq!(name_at(&p, [105, -50, 105]), "minecraft:air");
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn placement_two_block_and_connections() {
    let Some((mut p, dir)) = probe("place") else { return };
    p.run(BASE);
    let s = &mut p.s;
    // Player north of the area, looking south.
    s.pos = [105.5, -59.0, 100.5];
    s.yaw = 0.0;
    s.pitch = 30.0;
    s.game_mode = 1;
    let top = |x: i32, z: i32| [f64::from(x) + 0.5, -59.0, f64::from(z) + 0.5];
    assert!(s.place_item("minecraft:oak_door", [105, -60, 104], Dir::Up, top(105, 104)));
    assert!(probe::state_string(s, s.get([105, -59, 104])).contains("half=lower"));
    assert!(probe::state_string(s, s.get([105, -58, 104])).contains("half=upper"));
    assert!(s.place_item("minecraft:red_bed", [108, -60, 104], Dir::Up, top(108, 104)));
    assert!(probe::state_string(s, s.get([108, -59, 105])).contains("part=head"));
    // Two fences side by side: connected.
    assert!(s.place_item("minecraft:oak_fence", [110, -60, 104], Dir::Up, top(110, 104)));
    assert!(s.place_item("minecraft:oak_fence", [111, -60, 104], Dir::Up, top(111, 104)));
    assert!(probe::state_string(s, s.get([110, -59, 104])).contains("east=true"));
    // Double slab: second slab on the first.
    assert!(s.place_item("minecraft:stone_slab", [113, -60, 104], Dir::Up, top(113, 104)));
    assert!(s.place_item("minecraft:stone_slab", [113, -59, 104], Dir::Up, [113.5, -58.5, 104.5]));
    assert!(probe::state_string(s, s.get([113, -59, 104])).contains("type=double"));
    // Wall torch against the east face of a block.
    assert!(s.place_item("minecraft:stone", [115, -60, 104], Dir::Up, top(115, 104)));
    assert!(s.place_item("minecraft:torch", [115, -59, 104], Dir::East, [116.0, -58.5, 104.5]));
    assert!(probe::state_string(s, s.get([116, -59, 104])).starts_with("minecraft:wall_torch[facing=east"));
    // Break the support block: the torch falls (shape cascade).
    s.player_destroy([115, -59, 104]);
    assert_eq!(probe::state_string(s, s.get([116, -59, 104])), "minecraft:air");
    // Break the upper half of the door: the lower one disappears.
    s.player_destroy([105, -58, 104]);
    assert_eq!(probe::state_string(s, s.get([105, -59, 104])), "minecraft:air");
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

/// The gaze order reads the game's tabulated sine: facing exactly along an axis, the C library's sine and
/// cosine break the tie between the two others the other way, and a piston or an observer is placed
/// facing another side. The orders are those the game 26.4.1 gives, whose table holds an exact 0 there;
/// the two last cases tell its table from the one of before.
#[test]
fn gaze_order_reads_the_game_sine_table() {
    const RAD: f32 = (std::f64::consts::PI / 180.0) as f32;
    let cases = [
        (180.0, -40.0, [Dir::North, Dir::Up, Dir::West, Dir::East, Dir::Down, Dir::South], true),
        (-90.0, 0.0, [Dir::East, Dir::Down, Dir::North, Dir::South, Dir::Up, Dir::West], true),
        (90.0, 0.0, [Dir::West, Dir::Down, Dir::North, Dir::South, Dir::Up, Dir::East], true),
        (-90.0, -40.0, [Dir::East, Dir::Up, Dir::North, Dir::South, Dir::Down, Dir::West], false),
        (45.0, -90.0, [Dir::Up, Dir::South, Dir::West, Dir::East, Dir::North, Dir::Down], false),
    ];
    for (yaw, pitch, expected, library_differs) in cases {
        let (p, y): (f32, f32) = (pitch * RAD, -yaw * RAD);
        let libm = placement::order_by_trig(p.sin(), p.cos(), y.sin(), y.cos());
        assert_eq!(libm != expected, library_differs, "yaw {yaw} pitch {pitch}: the two sines, told apart or not");
        assert_eq!(placement::directions_by_gaze(yaw, pitch), expected, "yaw {yaw} pitch {pitch}");
    }
}

/// The neighbour updates of a dust walk the game's hashed set of its position and the six around
/// it: the stable sort by bucket gives the order of the table itself, for any position.
#[test]
fn wire_update_order_matches_the_hashed_set() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut cases: Vec<P> = vec![[0, 0, 0], [-1, -1, -1], [i32::MAX, i32::MIN, 0], [29_999_999, 319, -29_999_999]];
    for _ in 0..20_000 {
        let r = next();
        // Small and large coordinates, of both signs.
        let wide = |bits: u64| (bits as i32) >> (r & 15);
        cases.push([wide(r >> 8), wide(r >> 24) & 0x1ff, wide(r >> 40)]);
    }
    for p in cases {
        assert_eq!(redstone::wire_update_order(p), redstone::wire_update_order_by_map(p), "{p:?}");
    }
}
