//! Block sound sets of the registry replaced by a data pack of the world. Fresh flat world: the
//! version data and the client jar are required (absent: FAILURE).

use std::sync::Arc;

use rc_data::SoundType;

use crate::blocks::probe::Probe;
use crate::newworld::{NewWorld, Preset, create_world};

/// A pack gives the stone set another step, a volume and no break sound: the blocks of stone take
/// it, the others keep theirs, and the host's client is sent the replaced set alone.
#[test]
fn a_data_pack_replaces_a_block_sound_set() {
    let data = Arc::new(rc_testdata::version_data().expect("block sound sets: game data cache missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-block-sounds-{}", std::process::id())));
    let mut new = NewWorld::new("sounds");
    new.preset = Preset::Flat;
    create_world(&dir, &data, &new).expect("world creation");
    let pack = dir.join("datapacks").join("p");
    for (path, text) in [
        ("pack.mcmeta", r#"{"pack":{"description":"sounds","min_format":129,"max_format":129}}"#),
        (
            "data/minecraft/block_sound_set/stone.json",
            r#"{"volume":0.5,"step_sound":"block.wool.step","hit_sound":{"sound_id":"minecraft:block.wool.hit"}}"#,
        ),
    ] {
        let file = pack.join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder made");
        std::fs::write(file, text).expect("pack file written");
    }
    let p = Probe::open(&dir, data.clone());
    let sounds = |of: &rc_data::VersionData, block: &str| {
        let state = of.default_state_of(&format!("minecraft:{block}")).expect("known block");
        of.sound_types[usize::from(of.states[state as usize].sound)].clone()
    };
    let want = SoundType {
        volume: 0.5,
        pitch: 1.0,
        step: "minecraft:block.wool.step".into(),
        hit: "minecraft:block.wool.hit".into(),
        ..Default::default()
    };
    assert_eq!(sounds(&p.s.data, "stone"), want);
    assert_eq!(sounds(&data, "stone").step, "minecraft:block.stone.step", "the game's own data are left alone");
    for block in ["oak_planks", "white_wool", "brittle_ice", "icicle", "packed_ice_bricks", "snow_bricks"] {
        assert_eq!(sounds(&p.s.data, block), sounds(&data, block), "{block}");
        assert!(!sounds(&data, block).step.is_empty(), "{block}");
    }
    let known = &p.s.regs.contents.pack_ids;
    let i = p.s.regs.synced.iter().position(|(n, _)| n == "minecraft:block_sound_set").expect("registry");
    let sent = p.s.regs.synced[i].1.iter().enumerate();
    let sent: Vec<&String> = sent.filter(|(e, _)| p.s.regs.contents.contents_for(i, *e, known).is_some()).map(|(_, n)| n).collect();
    assert_eq!(sent, ["minecraft:stone"]);
    assert!(rc_client::registry_kept_by_app("minecraft:block_sound_set"));
}
