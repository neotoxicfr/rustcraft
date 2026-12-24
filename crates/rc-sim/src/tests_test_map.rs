//! The test map's own data pack (`tools/testmap/rustcraft-test`, docs/test-map.md), built by its
//! load function in a fresh world like the test server's: the map is built once, so whatever is
//! missing or lost there stays missing until the world is deleted.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_proto::nbt::Nbt;

use crate::bench_kit::{cmd, copy_tree, run_ticks};
use crate::blocks::probe::Probe;
use crate::mobs::species::Kind;
use crate::newworld::{NewWorld, Preset, create_world};

/// World of the test server (flat, grass at y = -60, no structure) with the pack installed, its
/// load function still to run (first tick). Player at the map's spawn point.
fn open(tag: &str, difficulty: &str) -> (Probe, PathBuf) {
    let data = Arc::new(rc_testdata::version_data().expect("26.3 version data missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-test-map-{tag}-{}", std::process::id())));
    let layer = |block: &str, height: i32| {
        Nbt::Compound(vec![
            ("block".into(), Nbt::String(format!("minecraft:{block}"))),
            ("height".into(), Nbt::Int(height)),
        ])
    };
    let mut w = NewWorld::new(tag);
    w.seed = 1;
    w.preset = Preset::Flat;
    w.difficulty = difficulty.into();
    w.generate_structures = false;
    w.flat_settings = Some(Nbt::Compound(vec![
        ("biome".into(), Nbt::String("minecraft:plains".into())),
        ("features".into(), Nbt::Byte(0)),
        ("lakes".into(), Nbt::Byte(0)),
        ("layers".into(), Nbt::List(vec![layer("bedrock", 1), layer("stone", 3), layer("grass_block", 1)])),
        ("structure_overrides".into(), Nbt::List(Vec::new())),
    ]));
    create_world(&dir, &data, &w).expect("world creation");
    let pack = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/testmap/rustcraft-test");
    copy_tree(&pack, &dir.join("datapacks").join("rustcraft-test"));
    let mut p = crate::tests_g3f13::reopen(&dir, data);
    p.s.pos = [0.5, -59.0, -7.5];
    (p, dir)
}

fn count(p: &Probe, kind: Kind) -> usize {
    p.s.mobs.list.iter().filter(|m| m.kind == kind && m.alive()).count()
}

/// Every zone stands at the end of the first tick, the far ones included: the pack forces their
/// chunks, then builds in the same function. Before: `/forceload` left the new chunks to be
/// generated later, the commands of these zones were refused ("not loaded") and the map was
/// marked as built all the same.
#[test]
fn test_map_zones_are_all_built() {
    let (mut p, dir) = open("zones", "normal");
    run_ticks(&mut p, 1);
    // One block of the last commands of each zone.
    let blocks = [
        ([54, -59, 11], "minecraft:red_bed"),
        ([44, -60, 16], "minecraft:stone"),
        ([16, -55, 25], "minecraft:oak_trapdoor"),
        ([21, -61, 39], "minecraft:powder_snow"),
        ([43, -58, 50], "minecraft:water"),
        ([42, -58, 70], "minecraft:iron_door"),
        ([15, -59, 131], "minecraft:short_grass"),
        ([105, -59, 14], "minecraft:lever"),
        ([16, -59, 148], "minecraft:rail"),
    ];
    let name = |at| p.s.data.block_of(p.s.get(at)).map(|b| b.name.clone()).unwrap_or_default();
    let missing: Vec<_> = blocks.iter().filter(|(at, want)| name(*at) != *want).collect();
    assert!(missing.is_empty(), "missing from the map: {missing:?}");
    assert_eq!(p.s.cmd.scores.get("#map", "rustcraft"), Some(1), "map not marked as built");
    crate::tests_g3f13::finish(p, dir);
}

/// First start on a peaceful server (the setting of the test server) while it rains: the map is
/// marked as built, so its monsters must be there and its frozen weather must be the clear one.
/// Before: the summons of the zombie, the skeleton and the creeper were refused for good, and
/// the rain never stopped.
#[test]
fn test_map_built_in_peaceful_and_rain_is_complete() {
    let (mut p, dir) = open("peaceful", "peaceful");
    cmd(&mut p, "weather rain");
    run_ticks(&mut p, 1);
    assert_eq!(p.s.cmd.scores.get("#map", "rustcraft"), Some(1), "map not marked as built");
    let missing: Vec<Kind> = [
        Kind::Cow,
        Kind::Sheep,
        Kind::Pig,
        Kind::Chicken,
        Kind::Zombie,
        Kind::Skeleton,
        Kind::Creeper,
        Kind::Villager,
        Kind::Horse,
    ]
    .into_iter()
    .filter(|&k| count(&p, k) != 1)
    .collect();
    assert!(missing.is_empty(), "entities missing from the map: {missing:?}");
    // The rain level drops by 0.01 per tick.
    run_ticks(&mut p, 120);
    let w = &p.s.life.weather;
    assert!(!w.raining && w.rain_level == 0.0, "rain frozen on the map: level {}", w.rain_level);
    crate::tests_g3f13::finish(p, dir);
}

/// Frozen at noon, the zombie and the skeleton outlive the sun: it burns the undead that have no
/// AI too, and a map already built does not summon them again. Before: both dead within 30 s.
#[test]
fn test_map_undead_outlive_the_noon_sun() {
    let (mut p, dir) = open("sun", "normal");
    run_ticks(&mut p, 600);
    for kind in [Kind::Zombie, Kind::Skeleton] {
        assert_eq!(count(&p, kind), 1, "{kind:?} dead");
        let m = p.s.mobs.list.iter().find(|m| m.kind == kind).expect("counted above");
        assert!(m.tick_count >= 600 && m.fire <= 0, "{kind:?}: {} ticks lived, fire {}", m.tick_count, m.fire);
    }
    crate::tests_g3f13::finish(p, dir);
}
