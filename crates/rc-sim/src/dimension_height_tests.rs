//! A world and its generator have one height, that of the dimension's declared type: a data pack
//! dimension named apart from its type, a pack that gives a game's dimension another type or a type
//! of its own, and the world opened first (whose generator starts before the rest is loaded). The
//! generated chunks go into the world as they are: another height there shifts the terrain.
//! Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_client::Event;
use rc_proto::nbt::Nbt;

use crate::blocks::probe::{Probe, state_string};
use crate::chunk::Height;
use crate::dims::NETHER;
use crate::newworld::{NewWorld, Preset, create_world};

const PACK_META: &str = r#"{"pack":{"description":"dimension height tests","min_format":121,"max_format":121}}"#;

/// Fresh flat world of its own folder, not opened yet.
fn flat_world(tag: &str) -> (Arc<rc_data::VersionData>, PathBuf) {
    let data = Arc::new(rc_testdata::version_data().expect("dimension height tests: 26.3 data cache missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-dim-height-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = 1;
    w.preset = Preset::Flat;
    create_world(&dir, &data, &w).expect("world creation");
    (data, dir)
}

pub(crate) fn edit_dat(file: &Path, edit: impl FnOnce(&mut Nbt)) {
    let mut root = crate::nbtio::read_dat(file).expect("file read");
    edit(&mut root);
    std::fs::write(file, crate::nbtio::gzip(&crate::nbtio::encode_root(&root))).expect("file written");
}

/// The open world, its generator and a chunk it generates all have the height `want`, and the
/// Nether's floor stands at y 0 of the world, its roof at y 127 if the world goes up to there.
fn check_nether_world(p: &mut Probe, want: Height) {
    let name = p.s.dim.name.clone();
    assert_eq!(p.s.dim.height, want, "height of the world {name}");
    let dg = p.s.command_generator(false).expect("generator");
    assert_eq!((dg.min_y, dg.height), (want.min_y, want.sections as i32 * 16), "height of the generator of {name}");
    // Far from the spawn: generated now, by the generation thread.
    p.s.load_now(&[(40, 40)]);
    let chunk = p.s.chunks.get(&(40, 40)).and_then(Option::as_ref).expect("chunk generated");
    assert_eq!(chunk.sections.len(), want.sections, "sections of a chunk generated in {name}");
    let block = |y: i32| state_string(&p.s, p.s.get([648, y, 648]));
    let top = want.min_y + want.sections as i32 * 16;
    for y in [0, 127].into_iter().filter(|&y| y < top) {
        assert_eq!(block(y), "minecraft:bedrock", "block at y {y} of {name}");
    }
}

/// The world spawn set in `test:alias` (the Nether's type and generator): the next opening without
/// a player saved in one of the game's dimensions opens that world first, at the Nether type's
/// height, sent to the client on joining. Fails on the code before: the world took the height found
/// under its name (the surface's), its generator another one.
#[test]
fn a_world_opened_in_a_data_pack_dimension_has_its_types_height() {
    let (data, dir) = flat_world("opening");
    let files = dir.join("data").join("minecraft");
    edit_dat(&files.join("world_gen_settings.dat"), |root| {
        let dims = crate::nbtio::get_mut(root, "data")
            .and_then(|d| crate::nbtio::get_mut(d, "dimensions"))
            .expect("dimensions");
        let nether = dims.get(NETHER).cloned().expect("Nether settings");
        crate::nbtio::set(dims, "test:alias", nether);
    });
    edit_dat(&dir.join("level.dat"), |root| {
        let spawn = crate::nbtio::get_mut(root, "Data").and_then(|d| crate::nbtio::get_mut(d, "spawn")).expect("spawn");
        crate::nbtio::set(spawn, "dimension", Nbt::String("test:alias".into()));
    });
    let want = crate::dimension_height(&data, NETHER);
    assert_eq!(want, Height { min_y: 0, sections: 16 }, "the Nether type's height");
    let early = "EARLY_GENERATOR_START";
    for start_early in [true, false] {
        crate::generation::command_generators::force(&[early], Some(start_early));
        let mut p = Probe::open(&dir, data.clone());
        crate::generation::command_generators::force(&[early], None);
        assert_eq!(p.s.dim.name, "test:alias", "world opened first");
        p.s.join();
        let sent = p.take_events().into_iter().find_map(|e| match e {
            Event::Joined { height, .. } => Some(height),
            _ => None,
        });
        let sent = sent.expect("join sent");
        assert_eq!((sent.min_y, sent.height, sent.nether_light), (0, 256, true), "sent to the client");
        check_nether_world(&mut p, want);
    }
}

/// A data pack gives the Nether another type (the surface's, then a type of its own, shorter than
/// the terrain): the world and its generator both take that type's height. Fails on the code
/// before: the generator read the type saved with the world, and a type of the pack was unknown.
/// The shading sent to the client is that type's too, whichever way its name is written, and the
/// default one when it names none: it was looked up by full name in the version's own types.
#[test]
fn a_data_pack_type_sets_the_height_of_the_world_and_its_generator() {
    let own_type = r#"{"cardinal_light":"nether","has_skylight":false,"has_ceiling":true,"coordinate_scale":4.0,"min_y":-32,"height":96,"logical_height":96,"ambient_light":0.2}"#;
    let unshaded = own_type.replace(r#""cardinal_light":"nether","#, "");
    let (own, game) = ("data/x/dimension_type/nether.json", "data/minecraft/dimension_type/the_nether.json");
    let short = Height { min_y: -32, sections: 6 };
    let cases = [
        ("minecraft:overworld", own, own_type, Height { min_y: -64, sections: 24 }, false),
        ("x:nether", own, own_type, short, true),
        ("the_nether", own, own_type, Height { min_y: 0, sections: 16 }, true),
        ("minecraft:the_nether", game, unshaded.as_str(), short, false),
    ];
    for (i, (ty, type_file, type_text, want, nether_light)) in cases.into_iter().enumerate() {
        let (data, dir) = flat_world(&format!("pack-{i}"));
        let definition = format!(
            r#"{{"type":"{ty}","generator":{{"type":"minecraft:noise","settings":"minecraft:nether","biome_source":{{"type":"minecraft:multi_noise","preset":"minecraft:nether"}}}}}}"#
        );
        let pack = dir.join("datapacks").join("p");
        for (path, text) in [
            ("pack.mcmeta", PACK_META),
            ("data/minecraft/dimension/the_nether.json", &definition),
            (type_file, type_text),
        ] {
            let file = pack.join(path);
            std::fs::create_dir_all(file.parent().expect("folder")).expect("folder made");
            std::fs::write(file, text).expect("pack file written");
        }
        let mut p = Probe::open(&dir, data);
        p.s.enter_world(NETHER);
        check_nether_world(&mut p, want);
        assert_eq!(p.s.current_height().nether_light, nether_light, "Nether shading with the type {ty}");
    }
}
