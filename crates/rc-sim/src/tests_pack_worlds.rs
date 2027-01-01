//! Data packs that change the worlds: generator settings, dimensions, dimension types, biomes and
//! timelines of a pack, from the creation of the world to `/reload`. The 26.3 data cache and the
//! client jar are required (absent: FAILURE).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_worldgen::chunkgen::{GenSpec, SourceSpec};

use crate::blocks::probe::{Probe, state_string};
use crate::chunk::Height;
use crate::dims::NETHER;
use crate::newworld::{ChosenPacks, NewWorld, Preset, create_world_with_packs};

const PACK_META: &str = r#"{"pack":{"description":"pack world tests","min_format":129,"max_format":129}}"#;
/// A type of the pack: low, dark, closed by a ceiling, with a clock and a timeline of its own.
const LOW_TYPE: &str = r##"{"min_y":16,"height":64,"logical_height":64,"coordinate_scale":1.0,"has_skylight":false,
    "has_ceiling":true,"ambient_light":0.25,"skybox":"end","default_clock":"t:clock","timelines":"#t:mine",
    "attributes":{"gameplay/respawn_anchor_works":{"modifier":"or","argument":true}}}"##;
/// A flat dimension of that type.
const LOW_DIMENSION: &str = r#"{"type":"t:low","generator":{"type":"minecraft:flat","settings":{
    "biome":"minecraft:desert","layers":[{"block":"minecraft:bedrock","height":1},{"block":"minecraft:gold_block","height":3}]}}}"#;

struct World {
    data: Arc<rc_data::VersionData>,
    dir: PathBuf,
}

impl World {
    /// World created with the pack `file/t` holding `files` chosen on the creation screen.
    fn new(tag: &str, preset: Preset, files: &[(&str, &str)]) -> World {
        let data = Arc::new(rc_testdata::version_data().expect("pack world tests: game data cache missing"));
        assert!(crate::registries::client_jar(&data).is_some(), "client jar missing");
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-worlds-{tag}-{}", std::process::id())));
        let world = World { data, dir };
        world.write("pack.mcmeta", PACK_META.as_bytes());
        for (path, text) in files {
            world.write(path, text.as_bytes());
        }
        let mut w = NewWorld::new(tag);
        w.seed = 1;
        w.preset = preset;
        let packs = ChosenPacks { enabled: vec!["vanilla".into(), "file/t".into()], ..Default::default() };
        create_world_with_packs(&world.dir, &world.data, &w, packs).expect("world creation");
        world
    }

    /// Writes a file of the pack.
    fn write(&self, path: &str, bytes: &[u8]) {
        let file = self.dir.join("datapacks").join("t").join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder made");
        std::fs::write(file, bytes).expect("pack file written");
    }

    fn open(&self) -> Probe {
        Probe::open(&self.dir, self.data.clone())
    }

    /// Why the world does not open.
    fn refusal(&self) -> String {
        let uuid = rc_client::offline_uuid("S3");
        let (_session, peer) = rc_client::memory::session(self.data.clone(), uuid).expect("session");
        let opts = crate::Options {
            world: self.dir.clone(),
            name: "S3".into(),
            uuid,
            info: rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() },
            sim_distance: 12,
            packs: Default::default(),
        };
        match crate::server::Server::open(opts, uuid, self.data.clone(), peer, Arc::default()) {
            Ok(_) => panic!("world opened"),
            Err((_, e)) => e.to_string(),
        }
    }
}

fn run(p: &mut Probe, command: &str) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, command).0
}

fn block(p: &Probe, at: [i32; 3]) -> String {
    state_string(&p.s, p.s.get(at))
}

/// The game's `kind` (`noise_settings`, `material_rule`…) of the overworld, from its jar.
fn overworld_settings(data: &rc_data::VersionData, kind: &str) -> String {
    let jar = crate::registries::client_jar(data).expect("client jar");
    let pack = rc_worldgen::data::DataPack::from_jar(&jar).expect("generation data");
    pack.raw(kind, "minecraft:overworld").expect("noise settings").to_owned()
}

/// Noise settings of a pack whose last material rule, the ground where no other rule says anything, is
/// sandstone: the ground of the world is made of it, from its creation on.
#[test]
fn a_pack_material_rule_changes_the_ground() {
    let data = rc_testdata::version_data().expect("game data cache missing");
    let settings = overworld_settings(&data, "material_rule").replacen("minecraft:stone", "minecraft:sandstone", 1);
    let w = World::new("ground", Preset::Normal, &[("data/minecraft/worldgen/material_rule/overworld.json", &settings)]);
    let mut p = w.open();
    p.s.load_now(&[(0, 0)]);
    let (mut stone, mut sandstone) = (0, 0);
    for i in 0..16 * 16 * 24 {
        match block(&p, [i % 16, 10 + i / 256, i / 16 % 16]).as_str() {
            "minecraft:stone" => stone += 1,
            "minecraft:sandstone" => sandstone += 1,
            _ => {}
        }
    }
    // A few blocks of stone come from the surface rules, which name it themselves.
    assert!(sandstone > 2000 && stone < 100, "{sandstone} blocks of sandstone, {stone} of stone");
}

/// A dimension and a type of the pack: its ground, its height, its sky and ceiling, its default
/// clock; the player who left the game there comes back there, and the types reach the client.
#[test]
fn a_pack_dimension_has_its_ground_and_its_type() {
    let w = World::new("dimension", Preset::Flat, &[
        ("data/t/dimension/flat.json", LOW_DIMENSION),
        ("data/t/dimension_type/low.json", LOW_TYPE),
        ("data/t/world_clock/clock.json", "{}"),
        ("data/t/timeline/pulse.json", r#"{"clock":"t:clock"}"#),
        ("data/t/tags/timeline/mine.json", r#"{"values":["t:pulse"]}"#),
    ]);
    let mut p = w.open();
    assert_eq!(p.s.default_clock_of("t:flat"), Some("t:clock"));
    assert_eq!(p.s.default_clock_of("minecraft:overworld"), Some("minecraft:overworld"));
    assert_eq!(p.s.default_clock_of(NETHER), None);

    p.s.loaded = true;
    p.s.teleport = None;
    let mut src = p.s.player_source();
    src.level = 4;
    assert!(p.s.perform(src, "execute in t:flat run tp @s 8 20 8").0, "teleport refused");
    p.s.load_now(&[(0, 0)]);
    assert_eq!((p.s.dim.name.as_str(), p.s.dim.height), ("t:flat", Height { min_y: 16, sections: 4 }));
    let column: Vec<String> = (16..=20).map(|y| block(&p, [8, y, 8])).collect();
    assert_eq!(column, ["minecraft:bedrock", "minecraft:gold_block", "minecraft:gold_block", "minecraft:gold_block", "minecraft:air"]);
    let kind = p.s.dim_kind();
    assert_eq!((kind.sky, kind.ceiling, kind.weather, kind.ambient_light), (false, true, false, 0.25));
    // A rule written as a modifier: the anchor works, the click does not make it explode.
    let anchor = [4, 20, 4];
    assert!(run(&mut p, "execute in t:flat run setblock 4 20 4 respawn_anchor[charges=1]"), "anchor refused");
    let charged = p.s.get(anchor);
    p.s.anchor_use_without_item(anchor, charged);
    assert!(block(&p, anchor).starts_with("minecraft:respawn_anchor"), "{}", block(&p, anchor));
    // Under a ceiling: from the top of the layers of a flat generator.
    assert_eq!(p.s.level_respawn_pos(8, 8), Some([8, 20, 8]));
    p.s.save(true);
    drop(p);

    let mut p = w.open();
    assert_eq!(p.s.dim.name, "t:flat", "world opened first");
    p.s.join();
    let joined = p.take_events().into_iter().find_map(|e| match e {
        Event::Joined { login, types, dimension, .. } => Some((login.spawn, types, dimension)),
        _ => None,
    });
    let (spawn, types, dimension) = joined.expect("join sent");
    assert_eq!((spawn.dimension.as_str(), dimension.as_str()), ("t:flat", "t:low"));
    let low = &types.dimension_types[spawn.dimension_type as usize];
    assert_eq!((low.name.as_str(), low.skybox, low.default_clock.as_str()), ("t:low", 2, "t:clock"));
    assert_eq!(low.timelines, ["t:pulse"]);
    assert!(types.timelines.iter().any(|t| t.name == "t:pulse" && t.clock == "t:clock"));
}

/// The timelines and the biomes of the game placed again by a pack are what the client draws with,
/// and a timeline the game would refuse refuses the world.
#[test]
fn pack_biomes_and_timelines_reach_the_client() {
    let w = World::new("looks", Preset::Flat, &[
        (
            "data/minecraft/worldgen/biome/plains.json",
            r##"{"temperature":0.8,"downfall":0.4,"has_precipitation":false,"effects":{"water_color":"#0000ff",
                "grass_color":"#ff0000"},"carvers":[],"features":[],"spawners":{},"spawn_costs":{}}"##,
        ),
        ("data/t/timeline/extra.json", r#"{"clock":"minecraft:overworld"}"#),
        ("data/minecraft/tags/timeline/in_overworld.json", r#"{"values":["t:extra"]}"#),
    ]);
    let mut p = w.open();
    p.s.join();
    let types = p.take_events().into_iter().find_map(|e| match e {
        Event::Joined { types, .. } => Some(types),
        _ => None,
    });
    let types = types.expect("join sent");
    let plains = types.biomes.iter().find(|b| b.name == "minecraft:plains").expect("plains");
    assert_eq!((plains.grass_color, plains.water_color, plains.has_precipitation), (Some(0xff_0000), 0x00_00ff, false));
    let overworld = types.dimension_types.iter().find(|t| t.name == "minecraft:overworld").expect("overworld type");
    assert!(overworld.timelines.contains(&"t:extra".to_owned()), "timeline added to the tag of the game's type");
    assert!(overworld.timelines.len() > 1, "the game's own timelines stay");
    drop(p);

    w.write("data/t/timeline/extra.json", br#"{"clock":"minecraft:overworld","period_ticks":0}"#);
    let why = w.refusal();
    assert!(why.contains("t:extra"), "{why}");
}

/// The markers of the game's timelines count with those of the packs: one marker is given once per
/// clock, whatever pack gives it, at the creation of a world as at its opening.
#[test]
fn a_marker_of_the_game_is_not_given_again() {
    let w = World::new("markers", Preset::Flat, &[("data/t/world_clock/clock.json", "{}")]);
    let mine = "data/t/timeline/x.json";
    let noon = |clock: &str, marker: &str| format!(r#"{{"clock":"{clock}","time_markers":{{"{marker}":5}}}}"#);
    for (clock, marker) in [("minecraft:overworld", "minecraft:noon"), ("overworld", "wake_up_from_sleep")] {
        w.write(mine, noon(clock, marker).as_bytes());
        let why = w.refusal();
        assert!(why.contains("t:x") && why.contains(marker), "{why}");
    }
    // The debug world generates nothing: its creation refuses them too.
    let other = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-worlds-marker-{}", std::process::id())));
    let pack = other.join("datapacks").join("t");
    std::fs::create_dir_all(pack.join("data/t/timeline")).expect("folder made");
    std::fs::write(pack.join("pack.mcmeta"), PACK_META).expect("file written");
    std::fs::write(pack.join(mine), noon("minecraft:overworld", "minecraft:noon")).expect("file written");
    let mut debug = NewWorld::new("refused");
    debug.preset = Preset::Debug;
    let packs = ChosenPacks { enabled: vec!["vanilla".into(), "file/t".into()], ..Default::default() };
    let refused = create_world_with_packs(&other, &w.data, &debug, packs).expect_err("created");
    assert!(refused.to_string().contains("minecraft:noon"), "{refused}");

    w.write(mine, noon("t:clock", "minecraft:noon").as_bytes());
    drop(w.open());
    // The game's own day replaced: its markers are no longer there.
    w.write("data/minecraft/timeline/day.json", noon("minecraft:overworld", "minecraft:noon").as_bytes());
    drop(w.open());
    w.write(mine, noon("minecraft:overworld", "minecraft:midnight").as_bytes());
    drop(w.open());
}

/// A timeline or a dimension type naming a clock no pack declares refuses the world, at its creation
/// (the debug world's, which generates nothing) as at its opening.
#[test]
fn an_undeclared_clock_refuses_the_world() {
    let w = World::new("clocks", Preset::Flat, &[]);
    let timeline = ("data/t/timeline/pulse.json", r#"{"clock":"t:clock"}"#, "t:pulse");
    let kind = ("data/t/dimension_type/low.json", r#"{"min_y":0,"height":64,"default_clock":"t:clock"}"#, "t:low");
    for (path, text, who) in [timeline, kind] {
        w.write(path, text.as_bytes());
        let opening = w.refusal();
        let other = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-worlds-clock-{}", std::process::id())));
        let pack = other.join("datapacks").join("t");
        let file = pack.join(path);
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder made");
        std::fs::write(pack.join("pack.mcmeta"), PACK_META).expect("file written");
        std::fs::write(&file, text).expect("file written");
        let mut debug = NewWorld::new("refused");
        debug.preset = Preset::Debug;
        let packs = ChosenPacks { enabled: vec!["vanilla".into(), "file/t".into()], ..Default::default() };
        let creation = create_world_with_packs(&other, &w.data, &debug, packs).expect_err("created").to_string();
        assert!(!other.join("data").exists(), "refused before anything is written");
        for why in [opening, creation] {
            assert!(why.contains(who) && why.contains("t:clock"), "{why}");
        }
        std::fs::remove_file(w.dir.join("datapacks").join("t").join(path)).expect("file removed");
    }
    // The clock declared by the pack: accepted.
    w.write(timeline.0, timeline.1.as_bytes());
    w.write(kind.0, kind.1.as_bytes());
    w.write("data/t/world_clock/clock.json", b"{}");
    drop(w.open());
}

/// A block sound set the game cannot read refuses the world, on the screen that asks first as at the
/// opening. The limits themselves, and an unknown sound described in place, do not.
#[test]
fn an_invalid_block_sound_set_refuses_the_world() {
    let w = World::new("sound-sets", Preset::Flat, &[]);
    let path = "data/t/block_sound_set/mine.json";
    let screen = || {
        let mut jar = crate::registries::Jar::read(&crate::registries::client_jar(&w.data).expect("jar")).expect("jar read");
        let level = crate::nbtio::read_dat(&w.dir.join("level.dat")).expect("level.dat");
        crate::packs::open(&mut jar, &w.dir, level.get("Data"), Default::default());
        crate::pack_types::check(&jar, &w.data).map_err(|e| e.to_string())
    };
    for text in [
        r#"{"volume":10.001}"#,
        r#"{"volume":0}"#,
        r#"{"volume":"1"}"#,
        r#"{"pitch":2.001}"#,
        r#"{"pitch":0.000001}"#,
        r#"{"step_sound":"t:unknown"}"#,
        r#"{"hit_sound":{"range":3}}"#,
        "[]",
    ] {
        w.write(path, text.as_bytes());
        for why in [w.refusal(), screen().expect_err(text)] {
            assert!(why.contains("t:mine"), "{text}: {why}");
        }
    }
    for text in [
        r#"{"volume":10,"pitch":2}"#,
        r#"{"volume":0.00001,"pitch":0.00001,"hit_sound":{"sound_id":"t:unknown"},"step_sound":"block.wool.step"}"#,
    ] {
        w.write(path, text.as_bytes());
        assert_eq!(screen(), Ok(()), "{text}");
        drop(w.open());
    }
}

/// What the active world makes of the hour 21,500: creakings awake, eggs hatching at once, bees at
/// home, dark outside, bright outside.
fn at_night(p: &mut Probe, world: &str) -> [bool; 5] {
    p.s.enter_world(world);
    let s = &p.s;
    [
        crate::mobs::recent::creaking_active(s),
        s.turtle_egg_hatch_chance() == 1.0,
        crate::mobs::wild::bee::stay_in_hive(s),
        s.is_dark_outside(),
        s.bright_outside(),
    ]
}

/// The night belongs to the worlds whose type applies the day timeline, whatever their name; a type
/// with a fixed time is neither bright nor dark outside.
#[test]
fn the_night_follows_the_timelines_of_the_type() {
    let ground = r#""generator":{"type":"flat","settings":{"biome":"plains","layers":[{"block":"bedrock","height":1}]}}"#;
    let dimension = |kind: &str| format!(r#"{{"type":"{kind}",{ground}}}"#);
    let kind = |more: &str| {
        format!(
            r#"{{"min_y":0,"height":64,"logical_height":64,"coordinate_scale":1.0,"has_skylight":true,
                "has_ceiling":false,"ambient_light":0.0{more}}}"#
        )
    };
    let w = World::new("night", Preset::Flat, &[
        ("data/t/dimension/same.json", &dimension("minecraft:overworld")),
        ("data/t/dimension/still.json", &dimension("t:still")),
        ("data/t/dimension/fixed.json", &dimension("t:fixed")),
        ("data/t/dimension_type/still.json", &kind("")),
        ("data/t/dimension_type/fixed.json", &kind(r##","has_fixed_time":true,"timelines":"#in_overworld""##)),
    ]);
    let mut p = w.open();
    assert!(run(&mut p, "time set 21500"), "time refused");
    let moon = |p: &Probe| p.s.dim_kind().moon;
    assert_eq!((at_night(&mut p, "minecraft:overworld"), moon(&p)), ([true, true, true, true, false], true));
    assert_eq!((at_night(&mut p, "t:same"), moon(&p)), ([true, true, true, true, false], true), "the overworld's type");
    assert_eq!((at_night(&mut p, "t:still"), moon(&p)), ([false, false, false, false, true], false), "no timeline");
    assert_eq!((at_night(&mut p, "t:fixed"), moon(&p)), ([true, true, true, false, false], true), "fixed time");
    assert_eq!((at_night(&mut p, NETHER), moon(&p)), ([false; 5], false));
    drop(p);

    // The overworld itself, once a pack takes the day out of the timelines it applies.
    w.write("data/minecraft/tags/timeline/in_overworld.json", br#"{"replace":true,"values":["minecraft:moon"]}"#);
    let mut p = w.open();
    assert_eq!((at_night(&mut p, "minecraft:overworld"), moon(&p)), ([false, false, false, false, true], true));
}

/// The weather darkens the sky of every world that has one, with or without days, from the level its
/// type gives; the kept value follows the world, and is the one the predicates of the packs read.
#[test]
fn a_storm_darkens_a_world_without_days() {
    let ground = r#""generator":{"type":"flat","settings":{"biome":"plains","layers":[{"block":"bedrock","height":1}]}}"#;
    let dimension = |kind: &str| format!(r#"{{"type":"{kind}",{ground}}}"#);
    let kind = |ceiling: bool, more: &str| {
        format!(
            r#"{{"min_y":0,"height":64,"logical_height":64,"coordinate_scale":1.0,"has_skylight":true,
                "has_ceiling":{ceiling},"ambient_light":0.0{more}}}"#
        )
    };
    let w = World::new("storm", Preset::Flat, &[
        ("data/t/dimension/still.json", &dimension("t:still")),
        ("data/t/dimension/dim.json", &dimension("t:dim")),
        ("data/t/dimension/fixed.json", &dimension("t:fixed")),
        ("data/t/dimension/roof.json", &dimension("t:roof")),
        ("data/t/dimension_type/still.json", &kind(false, "")),
        ("data/t/dimension_type/dim.json", &kind(false, r#","attributes":{"gameplay/sky_light_level":10.0}"#)),
        ("data/t/dimension_type/fixed.json", &kind(false, r#","has_fixed_time":true"#)),
        ("data/t/dimension_type/roof.json", &kind(true, "")),
    ]);
    let mut p = w.open();
    assert!(run(&mut p, "time set 6000"), "time refused");
    // Darkening in clear weather, in the rain, in a full storm, and "dark outside" in the storm.
    let mut seen = |world: &str| {
        p.s.enter_world(world);
        let darken = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)].map(|(rain, thunder)| {
            (p.s.life.weather.rain_level, p.s.life.weather.thunder_level) = (rain, thunder);
            let kept = p.s.mob_sky_darken_with(true);
            assert_eq!(kept, p.s.mob_sky_darken_with(false), "{world}: value kept too long");
            let level = p.s.env_float("gameplay/sky_light_level", None).expect("a number");
            assert_eq!(kept, (15.0 - level) as i32, "{world}: not the level the packs read");
            kept
        });
        (darken, p.s.is_dark_outside(), p.s.bright_outside())
    };
    assert_eq!(seen("minecraft:overworld"), ([0, 3, 5], true, false));
    assert_eq!(seen("t:still"), ([0, 3, 5], true, false), "no timeline");
    assert_eq!(seen("t:dim"), ([5, 6, 8], true, false), "its own sky level");
    assert_eq!(seen("t:fixed"), ([0, 3, 5], false, false), "neither dark nor bright, but darkened");
    assert_eq!(seen("t:roof"), ([0; 3], false, true), "no weather under a ceiling");
    assert_eq!(seen(NETHER), ([11; 3], false, false));
    assert_eq!(seen("minecraft:the_end"), ([0; 3], false, false));
}

/// Where time stands still it is never bright outside: noon does not call off a zombie siege.
#[test]
fn a_fixed_time_does_not_call_off_a_siege() {
    let overworld = |more: &str| {
        format!(
            r#"{{"min_y":-64,"height":384,"logical_height":384,"coordinate_scale":1.0,"has_skylight":true,
                "has_ceiling":false,"ambient_light":0.0,"default_clock":"overworld"{more}}}"#
        )
    };
    let w = World::new("siege", Preset::Flat, &[]);
    for (more, goes_on) in [("", false), (r#","has_fixed_time":true"#, true)] {
        w.write("data/minecraft/dimension_type/overworld.json", overworld(more).as_bytes());
        let mut p = w.open();
        assert!(run(&mut p, "time set 6000"), "time refused");
        p.s.mobs.spawners.siege_tonight = true;
        p.s.village_siege_tick();
        assert_eq!(p.s.mobs.spawners.siege_tonight, goes_on, "{more}");
    }
}

/// A structure template of one block.
fn one_block(name: &str) -> Vec<u8> {
    let ints = |v: [i32; 3]| Nbt::List(v.map(Nbt::Int).to_vec());
    let compound = |f: Vec<(&str, Nbt)>| Nbt::Compound(f.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
    let template = compound(vec![
        ("DataVersion", Nbt::Int(crate::chunk::DATA_VERSION)),
        ("size", ints([1, 1, 1])),
        ("palette", Nbt::List(vec![compound(vec![("Name", Nbt::String(name.into()))])])),
        ("blocks", Nbt::List(vec![compound(vec![("pos", ints([0, 0, 0])), ("state", Nbt::Int(0))])])),
        ("entities", Nbt::List(Vec::new())),
    ]);
    crate::nbtio::gzip(&crate::nbtio::encode_root(&template))
}

/// A template of a pack is placed; written again, it serves after `/reload`, while the noise
/// settings the pack gains meanwhile wait for the next opening.
#[test]
fn a_reload_brings_the_templates_of_the_packs() {
    let w = World::new("reload", Preset::Flat, &[]);
    let gold = one_block("minecraft:gold_block");
    w.write("data/t/structure/dot.nbt", &gold);
    let mut p = w.open();
    // What the terrain places: the bytes of the file, which are no text.
    assert_eq!(p.s.wgs.packs.files["data/t/structure/dot.nbt"][..], gold[..]);
    p.s.load_now(&[(-1, -1), (-1, 0), (0, -1), (0, 0)]);
    assert!(run(&mut p, "place template t:dot 4 100 4"), "template not found");
    assert_eq!(block(&p, [4, 100, 4]), "minecraft:gold_block");
    let opened_with = p.s.wgs.packs.clone();
    w.write("data/t/structure/dot.nbt", &one_block("minecraft:diamond_block"));
    w.write("data/t/worldgen/noise_settings/late.json", b"{}");
    assert!(run(&mut p, "reload"), "reload refused");
    assert!(run(&mut p, "place template t:dot 5 100 4"), "template not found after the reload");
    assert_eq!(block(&p, [5, 100, 4]), "minecraft:diamond_block");
    let now: Vec<&String> = p.s.wgs.packs.files.keys().collect();
    assert_eq!(now, opened_with.files.keys().collect::<Vec<_>>(), "nothing but templates and block tags is read again");
}

/// Generators whose parts are written in the world's file instead of being named.
#[test]
fn a_generator_written_in_place_is_read() {
    let read = |text: &str| {
        let json: serde_json::Value = serde_json::from_str(text).expect("JSON");
        crate::generation::spec_from_nbt(&crate::recipes::json_to_nbt(&json))
    };
    let climate = r#""biome_source":{"type":"minecraft:multi_noise","biomes":[{"biome":"minecraft:desert","parameters":{
        "temperature":0.0,"humidity":0.0,"continentalness":0.0,"erosion":0.0,"weirdness":0.0,"depth":0.0,"offset":0.0}}]}"#;
    let named = read(&format!(r#"{{"type":"minecraft:noise","settings":"minecraft:overworld",{climate}}}"#));
    let Some(GenSpec::Noise { settings, source: SourceSpec::MultiNoiseList(_) }) = named else {
        panic!("climate list lost: {named:?}")
    };
    assert_eq!(settings, "minecraft:overworld");
    let written = read(&format!(r#"{{"type":"minecraft:noise","settings":{{"sea_level":1,"aquifers_enabled":true}},{climate}}}"#));
    let Some(GenSpec::Noise { settings, .. }) = written else { panic!("settings in place lost: {written:?}") };
    // The world's file holds a byte for the boolean: only it becomes one again.
    let settings: serde_json::Value = serde_json::from_str(&settings).expect("settings");
    assert_eq!(settings, serde_json::json!({ "sea_level": 1, "aquifers_enabled": true }));
}

/// Nether: the spawn point of a column is looked for from y 64 down, whatever its sea level.
#[test]
fn a_nether_spawn_is_looked_for_from_64() {
    let w = World::new("nether-spawn", Preset::Flat, &[]);
    let mut p = w.open();
    p.s.enter_world(NETHER);
    p.s.load_now(&[(40, 40)]);
    let (x, z) = (648, 648);
    let nether = |p: &mut Probe, command: &str| assert!(run(p, &format!("execute in {NETHER} run {command}")), "{command}");
    nether(&mut p, &format!("fill {x} 0 {z} {x} 127 {z} minecraft:barrier"));
    nether(&mut p, &format!("fill {x} 0 {z} {x} 127 {z} minecraft:air"));
    nether(&mut p, &format!("setblock {x} 50 {z} minecraft:stone"));
    assert_eq!(p.s.level_respawn_pos(x, z), Some([x, 51, z]));
    // Ground above 64 is not looked at.
    nether(&mut p, &format!("setblock {x} 90 {z} minecraft:stone"));
    assert_eq!(p.s.level_respawn_pos(x, z), Some([x, 51, z]));
}

/// The folder of a world whose creation failed under its packs says why.
#[test]
fn an_unreadable_generator_refuses_the_creation() {
    let data = Arc::new(rc_testdata::version_data().expect("game data cache missing"));
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-worlds-refused-{}", std::process::id())));
    let write = |path: &Path, text: &str| {
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder made");
        std::fs::write(path, text).expect("file written");
    };
    let pack = dir.join("datapacks").join("t");
    write(&pack.join("pack.mcmeta"), PACK_META);
    write(&pack.join("data/minecraft/worldgen/noise_settings/overworld.json"), "{}");
    let packs = ChosenPacks { enabled: vec!["vanilla".into(), "file/t".into()], ..Default::default() };
    assert!(create_world_with_packs(&dir, &data, &NewWorld::new("refused"), packs).is_err());
}

/// What lava and water do in the active world: ticks between two steps of lava, what ice broken by
/// a player above a source leaves, what a stalactite makes of the mud above it.
fn lava_ice_and_mud(p: &mut Probe) -> (i32, String, String) {
    let world = p.s.dim.name.clone();
    for placed in [
        "4 5 4 minecraft:water",
        "8 8 8 minecraft:mud",
        "8 7 8 minecraft:stone",
        "8 6 8 minecraft:pointed_dripstone[vertical_direction=down]",
    ] {
        assert!(run(p, &format!("execute in {world} run setblock {placed}")), "{placed}");
    }
    let (ice, stalactite) = (p.s.default_state("minecraft:ice"), p.s.get([8, 6, 8]));
    p.s.player_destroyed([4, 6, 4], ice, None);
    p.s.dripstone_transfer(stalactite, [8, 6, 8], 0.0);
    let name = |p: &Probe, at| block(p, at).split('[').next().unwrap_or_default().to_owned();
    (p.s.fluid_delay(2), name(p, [4, 6, 4]), name(p, [8, 8, 8]))
}

/// Fast lava of the active world as its players receive it, with its type.
fn fast_lava_sent(p: &Probe) -> bool {
    let kind = p.s.dimension_type_of(&p.s.dim.name);
    let types = &p.s.regs.types.dimension_types;
    let t = types.iter().find(|t| t.name == kind).expect("type sent");
    t.attributes.iter().any(|e| e.attr == "gameplay/fast_lava" && e.arg[0] == 1.0)
}

/// Lava, broken ice and drying mud follow the dimension's type, or the biome of the place, never
/// the name of the dimension; the server and its players agree on the lava. The type and the
/// generator of the pack's dimension are named without their namespace.
#[test]
fn lava_and_water_follow_the_type_and_the_place() {
    let ground = r#""layers":[{"block":"minecraft:bedrock","height":2}]"#;
    let flat = |biome: &str| format!(r#"{{"type":"the_nether","generator":{{"type":"flat","settings":{{"biome":"{biome}",{ground}}}}}}}"#);
    let wet = r##"{"temperature":0.8,"downfall":0.4,"has_precipitation":false,"effects":{"water_color":"#0000ff"},
        "attributes":{"minecraft:gameplay/water_evaporates":{"modifier":"and","argument":false}},
        "carvers":[],"features":[],"spawners":{},"spawn_costs":{}}"##;
    let hot = World::new("hot", Preset::Flat, &[
        ("data/t/dimension/hot.json", &flat("minecraft:desert")),
        ("data/t/dimension/wet.json", &flat("t:wet")),
        ("data/t/worldgen/biome/wet.json", wet),
    ]);
    let mut p = hot.open();
    let rules = |p: &mut Probe, world: &str| {
        p.s.enter_world(world);
        p.s.load_now(&[(0, 0)]);
        assert_eq!(p.s.fast_lava(), fast_lava_sent(p), "{world}: players see another lava");
        let (delay, ice, mud) = lava_ice_and_mud(p);
        (delay, ice.replace("minecraft:", ""), mud.replace("minecraft:", ""))
    };
    let expect = |delay: i32, ice: &str, mud: &str| (delay, ice.to_owned(), mud.to_owned());
    assert_eq!(rules(&mut p, "minecraft:overworld"), expect(30, "water", "clay"));
    assert_eq!(rules(&mut p, "t:hot"), expect(10, "air", "mud"), "the Nether's type");
    assert!(p.s.flat(), "generator named without its namespace");
    assert_eq!(p.s.dim.height, Height { min_y: 0, sections: 16 }, "type named without its namespace");
    assert_eq!(rules(&mut p, "t:wet"), expect(10, "water", "clay"), "a biome where water stays");
    drop(p);

    let jar = crate::registries::client_jar(&hot.data).expect("client jar");
    let jar = crate::registries::Jar::read(&jar).expect("jar read");
    let mut nether: serde_json::Value = serde_json::from_slice(&jar.files["data/minecraft/dimension_type/the_nether.json"]).expect("JSON");
    let attributes = nether["attributes"].as_object_mut().expect("attributes");
    for key in ["fast_lava", "water_evaporates"] {
        assert!(attributes.remove(&format!("minecraft:gameplay/{key}")).is_some(), "{key} not in the game's type");
    }
    let cold = World::new("cold", Preset::Flat, &[("data/minecraft/dimension_type/the_nether.json", &nether.to_string())]);
    assert_eq!(rules(&mut cold.open(), NETHER), expect(30, "water", "clay"), "a Nether without the rules");
}

/// A pack's dimension whose noise settings are a copy, written in place, of the overworld's: their
/// numbers arrive as written, and the ground is the one the named settings make.
#[test]
fn a_pack_dimension_with_settings_in_place_has_the_exact_ground() {
    let data = rc_testdata::version_data().expect("game data cache missing");
    let settings = overworld_settings(&data, "noise_settings");
    let dimension = |settings: &str| {
        format!(
            r#"{{"type":"minecraft:overworld","generator":{{"type":"minecraft:noise","settings":{settings},
                "biome_source":{{"type":"minecraft:fixed","biome":"minecraft:desert"}}}}}}"#
        )
    };
    let w = World::new("in-place", Preset::Flat, &[
        ("data/t/dimension/named.json", &dimension(r#""minecraft:overworld""#)),
        ("data/t/dimension/written.json", &dimension(&settings)),
    ]);
    let mut p = w.open();
    let Some((GenSpec::Noise { settings: read, .. }, _)) = p.s.wgs.spec("t:written") else { panic!("settings lost") };
    let numbers = |text: &str| {
        let mut found = Vec::new();
        fn walk(j: &rc_worldgen::json::Json, found: &mut Vec<u64>) {
            use rc_worldgen::json::Json;
            match j {
                Json::Num(n) => found.push(n.parse::<f64>().expect("number").to_bits()),
                Json::Arr(a) => a.iter().for_each(|j| walk(j, found)),
                Json::Obj(o) => o.iter().for_each(|(_, j)| walk(j, found)),
                _ => {}
            }
        }
        walk(&rc_worldgen::json::parse(text).expect("JSON"), &mut found);
        found
    };
    let (own, read) = (numbers(&settings), numbers(&read));
    let short = |v: &u64| f64::from(f64::from_bits(*v) as f32).to_bits() == *v;
    assert!(own.iter().any(|v| !short(v)), "no number of the settings needs the double precision");
    // Booleans become numbers in the world's settings: every number of the file is found again.
    assert!(own.iter().all(|v| read.contains(v)), "a number of the settings changed");

    let mut ground = |world: &str| -> Vec<u32> {
        p.s.enter_world(world);
        p.s.load_now(&[(0, 0)]);
        (0..16 * 16 * 384).map(|i| p.s.get([i % 16, i / 256 - 64, i / 16 % 16])).collect()
    };
    let (named, written) = (ground("t:named"), ground("t:written"));
    assert!(named.iter().any(|&s| s != 0), "no ground");
    assert!(named == written, "another ground");
}

/// A world whose packs no longer give all it needs does not open, as in the game, and the refusal
/// names the file: a dimension nobody stands in counts too, and the same world opens again once
/// the file is mended.
#[test]
fn a_broken_pack_refuses_the_opening() {
    let w = World::new("broken", Preset::Flat, &[]);
    let file = |path: &str| w.dir.join("datapacks").join("t").join(path);
    for (path, text, named) in [
        ("data/minecraft/worldgen/noise_settings/nether.json", "{}", "minecraft:the_nether"),
        ("data/minecraft/worldgen/noise_settings/nether.json", "{", "worldgen/noise_settings/nether.json"),
        ("data/minecraft/worldgen/biome/plains.json", "{\"temperature\":", "worldgen/biome/plains.json"),
        ("data/minecraft/dimension_type/overworld.json", "not JSON", "dimension_type/overworld.json"),
        ("data/t/dimension/odd.json", r#"{"type":"minecraft:overworld","generator":{"type":"t:unknown"}}"#, "data/t/dimension/odd.json"),
    ] {
        w.write(path, text.as_bytes());
        let why = w.refusal();
        assert!(why.contains(named), "{path}: {why}");
        std::fs::remove_file(file(path)).expect("pack file removed");
    }
    // Files the game only leaves out.
    w.write("data/minecraft/recipe/stick.json", b"{");
    w.write("data/minecraft/tags/block/dirt.json", b"{");
    drop(w.open());

    // The creation refuses the same files.
    let other = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-worlds-biome-{}", std::process::id())));
    let pack = other.join("datapacks").join("t");
    std::fs::create_dir_all(pack.join("data/t/worldgen/biome")).expect("folder made");
    std::fs::write(pack.join("pack.mcmeta"), PACK_META).expect("file written");
    std::fs::write(pack.join("data/t/worldgen/biome/odd.json"), "{").expect("file written");
    let packs = ChosenPacks { enabled: vec!["vanilla".into(), "file/t".into()], ..Default::default() };
    let refused = create_world_with_packs(&other, &w.data, &NewWorld::new("refused"), packs).expect_err("created");
    assert!(refused.to_string().contains("worldgen/biome/odd.json"), "{refused}");
}

/// The markers and the timelines `/time` proposes are those of the clock the command is about.
#[test]
fn time_proposes_what_its_clock_has() {
    let w = World::new("time", Preset::Flat, &[
        ("data/t/world_clock/clock.json", "{}"),
        (
            "data/t/timeline/pulse.json",
            r#"{"clock":"t:clock","time_markers":{"t:beat":{"ticks":5,"show_in_commands":true}}}"#,
        ),
    ]);
    let mut p = w.open();
    let mut proposed = |text: &str| -> Vec<String> {
        p.s.compute_suggestions(text, 4).list.into_iter().map(|s| s.text).collect()
    };
    let own = proposed("time set ");
    assert!(own.iter().any(|s| s == "minecraft:day") && !own.iter().any(|s| s == "t:beat"), "{own:?}");
    assert!(proposed("time of t:clock set ").iter().any(|s| s == "t:beat"));
    assert!(!proposed("time of t:clock set ").iter().any(|s| s == "minecraft:day"));
    assert_eq!(proposed("time of t:clock query ").iter().filter(|s| s.contains(':')).collect::<Vec<_>>(), ["t:pulse"]);
    assert!(!proposed("time query ").iter().any(|s| s == "t:pulse"));
}

/// Why no world is created under the pack holding the file `path` (the debug world: it generates
/// nothing), nothing being written then.
fn creation_refusal(data: &Arc<rc_data::VersionData>, path: &str, text: &str) -> String {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-pack-worlds-refusal-{}", std::process::id())));
    let pack = dir.join("datapacks").join("t");
    let file = pack.join(path);
    std::fs::create_dir_all(file.parent().expect("folder")).expect("folder made");
    std::fs::write(pack.join("pack.mcmeta"), PACK_META).expect("file written");
    std::fs::write(&file, text).expect("file written");
    let mut debug = NewWorld::new("refused");
    debug.preset = Preset::Debug;
    let packs = ChosenPacks { enabled: vec!["vanilla".into(), "file/t".into()], ..Default::default() };
    let why = create_world_with_packs(&dir, data, &debug, packs).expect_err("created").to_string();
    assert!(!dir.join("data").exists(), "refused before anything is written");
    why
}

/// A tag of a registry frozen at the opening that asks for an entry nothing declares refuses the
/// world, whether something names the tag or not. A tag left out because it asks for a missing tag
/// refuses it once an entry names it, the game's own entries included. The screen that offers the
/// safe mode finds the same faults.
#[test]
fn a_tag_without_its_entries_refuses_the_world() {
    let w = World::new("tags", Preset::Flat, &[]);
    let check = |w: &World| crate::packs::check_world(&w.data, &w.dir, Default::default());
    let lost = r#"{"values":["t:lost"]}"#;
    let lost_tag = r##"{"values":["#t:lost"]}"##;
    for (path, text, who, missing) in [
        ("minecraft/tags/timeline/in_overworld.json", lost, "timeline/in_overworld", "t:lost"),
        ("minecraft/tags/timeline/in_overworld.json", lost_tag, "minecraft:overworld", "minecraft:in_overworld"),
        ("t/tags/timeline/mine.json", lost, "timeline/mine", "t:lost"),
        ("t/tags/timeline/mine.json", r##"{"values":["#t:none","lost"]}"##, "timeline/mine", "minecraft:lost"),
        ("t/tags/timeline/mine.json", r#"{"values":[{"id":":lost","required":null}]}"#, "timeline/mine", "minecraft:lost"),
        ("t/tags/worldgen/biome/mine.json", lost, "worldgen/biome/mine", "t:lost"),
        ("t/tags/worldgen/structure/mine.json", lost, "worldgen/structure/mine", "t:lost"),
        ("minecraft/tags/damage_type/is_fire.json", lost, "damage_type/is_fire", "t:lost"),
        ("minecraft/tags/enchantment/curse.json", lost, "enchantment/curse", "t:lost"),
        ("minecraft/tags/enchantment/exclusive_set/bow.json", lost_tag, "data/minecraft/enchantment/", "#minecraft:exclusive_set/bow"),
        ("minecraft/tags/worldgen/biome/has_structure/igloo.json", lost_tag, "worldgen/structure/igloo", "has_structure/igloo"),
        ("minecraft/tags/item/enchantable/mace.json", lost, "data/minecraft/enchantment/", "#minecraft:enchantable/mace"),
        ("minecraft/tags/block/infiniburn_end.json", lost, "dimension_type/the_end", "#minecraft:infiniburn_end"),
    ] {
        let path = &format!("data/{path}");
        w.write(path, text.as_bytes());
        for why in [w.refusal(), creation_refusal(&w.data, path, text), check(&w).expect_err("accepted")] {
            assert!(why.contains(who) && why.contains(missing), "{path} {text}: {why}");
        }
        std::fs::remove_file(w.dir.join("datapacks").join("t").join(path)).expect("file removed");
    }
    // What the game only leaves out: an optional entry, a file with an invalid identifier or option,
    // a tag nothing names that asks for a missing tag, a tag of a registry of the game's code.
    w.write("data/minecraft/tags/timeline/in_overworld.json", br#"{"values":[{"id":"t:lost","required":false}]}"#);
    w.write("data/minecraft/tags/timeline/in_nether.json", br#"{"values":["T:lost"]}"#);
    w.write("data/minecraft/tags/timeline/in_end.json", br#"{"values":[{"id":"t:lost","required":"no"}]}"#);
    w.write("data/t/tags/timeline/mine.json", lost_tag.as_bytes());
    w.write("data/t/tags/item/mine.json", lost.as_bytes());
    w.write("data/t/tags/block/mine.json", lost.as_bytes());
    assert_eq!(check(&w).map(|_| ()), Ok(()));
    let p = w.open();
    assert!(p.s.dim_kind().day, "the timelines of the game kept");
}

/// The registries are frozen when `/reload` reads the tags again: the same fault only leaves the tag
/// out, and the world goes on until its next opening.
#[test]
fn a_reload_only_leaves_a_wrong_tag_out() {
    let w = World::new("reload-tags", Preset::Flat, &[]);
    let mut p = w.open();
    w.write("data/minecraft/tags/timeline/in_overworld.json", br#"{"values":["t:lost"]}"#);
    assert!(run(&mut p, "reload"), "reload refused");
    assert!(p.s.dim_kind().day, "days lost");
    drop(p);
    assert!(w.refusal().contains("t:lost"));
}

/// The game's own packs, all chosen, have every tag they need.
#[test]
fn the_games_packs_have_all_their_tags() {
    let data = rc_testdata::version_data().expect("game data cache missing");
    let mut jar = crate::registries::Jar::read(&crate::registries::client_jar(&data).expect("client jar")).expect("jar read");
    let packs = crate::packs::builtin(&jar);
    assert!(packs.len() > 1, "no feature pack in the jar");
    let ids: Vec<String> = packs.iter().map(|p| p.id.clone()).collect();
    crate::pack_types::check(&jar, &data).expect("the base pack alone");
    crate::packs::stack(&mut jar, &packs, &crate::packs::explicit(&packs, &ids, &[]));
    crate::pack_types::check(&jar, &data).expect("every pack of the game");
}

/// The rain level stays what it was in the worlds without weather: bees do not mind it there.
#[test]
fn bees_ignore_the_rain_of_another_world() {
    let w = World::new("bees", Preset::Flat, &[]);
    let mut p = w.open();
    assert!(run(&mut p, "time set 6000"), "time refused");
    let mut home = |world: &str| {
        p.s.enter_world(world);
        (p.s.life.weather.rain_level, p.s.life.weather.thunder_level) = (1.0, 1.0);
        (crate::mobs::wild::bee::stay_in_hive(&p.s), crate::mobs::wild::bee::raining(&p.s))
    };
    assert_eq!(home("minecraft:overworld"), (true, true));
    assert_eq!(home(NETHER), (false, false));
    assert_eq!(home("minecraft:the_end"), (false, false));
}

/// An overworld whose type has no sky light draws phantoms at any hour, at any height, under a roof.
#[test]
fn phantoms_come_at_noon_to_an_overworld_without_sky_light() {
    let overworld = |sky: bool| {
        format!(
            r#"{{"min_y":-64,"height":384,"logical_height":384,"coordinate_scale":1.0,"has_skylight":{sky},
                "has_ceiling":false,"ambient_light":0.0,"default_clock":"overworld"}}"#
        )
    };
    let w = World::new("phantoms", Preset::Flat, &[]);
    for sky in [true, false] {
        w.write("data/minecraft/dimension_type/overworld.json", overworld(sky).as_bytes());
        let mut p = w.open();
        for command in ["time set 6000", "difficulty hard"] {
            assert!(run(&mut p, command), "{command}");
        }
        p.s.load_now(&[(-1, -1), (-1, 0), (0, -1), (0, 0)]);
        assert!(run(&mut p, "setblock 0 110 0 minecraft:stone"), "no roof");
        (p.s.pos, p.s.game_mode) = ([0.5, 100.0, 0.5], 0);
        p.s.prog.stats.set("minecraft:custom", "minecraft:time_since_rest", i32::MAX);
        for _ in 0..60 {
            p.s.mobs.phantom_next = 1;
            p.s.phantom_spawner_tick();
        }
        let phantoms = p.s.mobs.of_kind(crate::mobs::species::Kind::Phantom).count();
        assert_eq!(phantoms > 0, !sky, "sky light {sky}: {phantoms} phantoms");
    }
}

/// A world type of a pack: the world created has its ground and its dimensions, and opens. The
/// same dimensions settled on the creation screen give the same settings.
#[test]
fn a_pack_world_type_gives_its_dimensions() {
    let world_type = format!(
        r#"{{"dimensions":{{"overworld":{{"type":"minecraft:overworld","generator":{{"type":"flat","settings":{{
        "biome":"minecraft:desert","layers":[{{"block":"minecraft:gold_block","height":3}}]}}}}}},"t:deep":{LOW_DIMENSION}}}}}"#
    );
    let files = [
        ("data/t/worldgen/world_preset/isles.json", world_type.as_str()),
        ("data/t/dimension_type/low.json", LOW_TYPE),
        ("data/t/world_clock/clock.json", "{}"),
        ("data/t/timeline/pulse.json", r#"{"clock":"t:clock"}"#),
        ("data/t/tags/timeline/mine.json", r#"{"values":["t:pulse"]}"#),
    ];
    let w = World::new("world-type", Preset::from_id("t:isles"), &files);
    let dimensions = |w: &World| {
        let file = w.dir.join("data").join("minecraft").join("world_gen_settings.dat");
        let settings = crate::nbtio::read_dat(&file).expect("generation settings");
        settings.get("data").and_then(|d| d.get("dimensions")).expect("dimensions").clone()
    };
    let Nbt::Compound(list) = dimensions(&w) else { panic!("dimensions") };
    let kind = |(_, d): &(String, Nbt)| d.get("generator")?.get("type")?.as_str().map(str::to_owned);
    assert_eq!(list.iter().find_map(kind).as_deref(), Some("minecraft:flat"), "written in full");
    let mut names: Vec<&str> = list.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["minecraft:overworld", "t:deep"]);
    let mut p = w.open();
    p.s.load_now(&[(0, 0)]);
    assert_eq!([-64, -62, -61].map(|y| block(&p, [8, y, 8])), [
        "minecraft:gold_block",
        "minecraft:gold_block",
        "minecraft:air"
    ]);
    let settled = World::new("world-type-settled", Preset::Dimensions(dimensions(&w)), &files);
    assert_eq!(dimensions(&settled), dimensions(&w));
}

/// A world type naming what no pack has stops the load of the packs: the world does not open.
#[test]
fn a_world_type_with_a_missing_element_refuses_the_world() {
    let w = World::new("world-type-refused", Preset::Flat, &[]);
    for (generator, why) in [
        (r#"{"type":"minecraft:noise","settings":"t:lost","biome_source":{"type":"minecraft:the_end"}}"#, "t:lost"),
        (
            r#"{"type":"minecraft:noise","settings":"minecraft:end","biome_source":{"type":"minecraft:fixed","biome":"t:lost"}}"#,
            "t:lost",
        ),
        (r#"{"type":"minecraft:flat","settings":{"layers":[{"block":"t:lost","height":1}]}}"#, "t:lost"),
        (r#"{"type":"minecraft:flat","settings":{"layers":[{"block":"stone","height":4065}]}}"#, "layer height"),
        (r#"{"type":"t:generator"}"#, "t:generator"),
    ] {
        let dimension = format!(r#"{{"type":"minecraft:overworld","generator":{generator}}}"#);
        let text = format!(r#"{{"dimensions":{{"minecraft:overworld":{dimension}}}}}"#);
        w.write("data/t/worldgen/world_preset/isles.json", text.as_bytes());
        let refusal = w.refusal();
        assert!(refusal.contains("t:isles") && refusal.contains(why), "{refusal}");
    }
    w.write("data/t/worldgen/world_preset/isles.json", br#"{"dimensions":{}}"#);
    assert!(w.refusal().contains("no overworld"));
}
