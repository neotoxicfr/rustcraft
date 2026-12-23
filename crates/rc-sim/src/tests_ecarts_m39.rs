//! Mission M39: what the client is told of the world it enters, by a login or by a respawn: its
//! name, and the type it shares with others. Fresh flat world and a data pack: the 26.3 data cache
//! and the client jar are required (absent: FAILURE).

use std::sync::Arc;

use rc_client::Event;

use crate::blocks::probe::Probe;
use crate::newworld::{NewWorld, Preset, create_world};

/// World of the data pack, of the Nether's type and generator.
const MINE: &str = "x:mine";

fn open_with_the_mine(tag: &str) -> Probe {
    let data = Arc::new(rc_testdata::version_data().expect("M39 tests: 26.3 data cache missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m39-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = 1;
    w.preset = Preset::Flat;
    w.allow_commands = true;
    create_world(&dir, &data, &w).expect("world creation");
    for (path, text) in [
        ("pack.mcmeta", r#"{"pack":{"description":"M39","min_format":121,"max_format":121}}"#),
        (
            "data/x/dimension/mine.json",
            r#"{"type":"minecraft:the_nether","generator":{"type":"minecraft:noise","settings":"minecraft:nether","biome_source":{"type":"minecraft:multi_noise","preset":"minecraft:nether"}}}"#,
        ),
    ] {
        let file = dir.join("datapacks").join("p").join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder made");
        std::fs::write(file, text).expect("pack file written");
    }
    crate::other_dimension_send_tests::open_world(&dir)
}

/// Travel into the data pack's world: the client is told its name and its type apart, with its
/// height. The old event only had the type: two worlds of one type were the same.
#[test]
fn a_change_of_world_tells_its_name_and_its_type() {
    let mut p = open_with_the_mine("travel");
    let events = crate::other_dimension_send_tests::run(&mut p, "execute in x:mine run tp @a 0.5 80 0.5");
    let told: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Respawn { spawn, height, dimension, .. } => {
                Some((spawn.dimension.as_str(), dimension.as_str(), height.min_y, height.height))
            }
            _ => None,
        })
        .collect();
    assert_eq!(told, [(MINE, "minecraft:the_nether", 0, 256)]);
}

/// The same on opening the save there.
#[test]
fn a_login_tells_the_name_and_the_type_of_the_world() {
    let mut p = open_with_the_mine("login");
    p.s.enter_world(MINE);
    p.s.join();
    let told: Vec<_> = p
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Joined { login, dimension, .. } => Some((login.spawn.dimension, dimension)),
            _ => None,
        })
        .collect();
    assert_eq!(told, [(MINE.to_owned(), "minecraft:the_nether".to_owned())]);
}
