//! The files kept beside the chunks and the players' data, written by an older version: saved data,
//! statistics, advancements, structure templates, structure starts read apart from their chunk. And
//! the one reading of the world generation settings.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rc_data::VersionData;
use rc_datafix::FileKind;
use rc_proto::nbt::Nbt;

use crate::blocks::probe::Probe;
use crate::chunk::DATA_VERSION;
use crate::dims::{GenSettings, OVERWORLD};
use crate::nbtio;
use crate::newworld::{NewWorld, Preset, create_world};
use crate::old_world_tests::{read_raw, snbt, write_raw};
use crate::saved_data::{current_json, world_gen_settings};
use crate::tests_ecarts_am1::{
    OLD, TOO_OLD, assert_told, dat, failing, files_of, guest_turned_away, host_turned_away, scratch, with_version,
};

const THE_END: &str = "minecraft:the_end";

/// A new flat world.
fn flat_world(tag: &str) -> (PathBuf, Arc<VersionData>) {
    let data = Arc::new(rc_testdata::version_data().expect("version data missing"));
    let dir = scratch(&format!("am2-{tag}"));
    let mut w = NewWorld::new(tag);
    (w.seed, w.preset) = (1, Preset::Flat);
    create_world(&dir, &data, &w).expect("world creation");
    (dir, data)
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(path, bytes).expect("file");
}

fn minecraft_data(dir: &Path) -> PathBuf {
    dir.join("data").join("minecraft")
}

/// Every saved data file with something in it: its path under the world, its `data`, and what the
/// server made of it once the world is open.
type SavedFile = (&'static str, PathBuf, &'static str, fn(&mut Probe) -> String);

fn saved_files(world: &Path) -> Vec<SavedFile> {
    let (data, overworld) = (minecraft_data(world), minecraft_data(&crate::world::dimension_dir(world, OVERWORLD)));
    let end = minecraft_data(&crate::world::dimension_dir(world, THE_END));
    vec![
        ("sequences", data.join("random_sequences.dat"), r#"{salt: 0, sequences: {"a:b": {source: [L; 1L, 2L]}}}"#, |p| {
            p.s.life.seqs.get("a:b").next_long().to_string()
        }),
        ("storage", world.join("data").join("test").join("command_storage.dat"), "{contents: {x: {a: 1}}}", |p| {
            format!("{:?}", p.s.cmd.storage)
        }),
        ("bars", data.join("custom_boss_events.dat"), r#"{"a:b": {Name: "x", Max: 5}}"#, |p| {
            p.s.cmd.bars.len().to_string()
        }),
        ("stopwatches", data.join("stopwatches.dat"), r#"{stopwatches: {"a:b": 5L}}"#, |p| {
            p.s.cmd.s9.stopwatches.len().to_string()
        }),
        (
            "tickets",
            overworld.join("chunk_tickets.dat"),
            r#"{tickets: [{chunk_pos: [I; 30, 40], type: "minecraft:forced", level: 31}]}"#,
            |p| format!("{:?}", p.s.cmd.forced),
        ),
        ("border", overworld.join("world_border.dat"), "{size: 5000.0d}", |p| p.s.cmd.border.size.to_string()),
        (
            "schedule",
            data.join("scheduled_events.dat"),
            r#"{events: [{trigger_time: 90000L, id: "a:b", callback: {type: "minecraft:function", id: "a:b"}}]}"#,
            |p| p.s.cmd.scheduled.len().to_string(),
        ),
        (
            "scoreboard",
            data.join("scoreboard.dat"),
            r#"{Objectives: [{Name: "a", CriteriaName: "dummy", DisplayName: "a", RenderType: "integer"}]}"#,
            |p| p.s.cmd.scores.objectives.len().to_string(),
        ),
        ("rules", data.join("game_rules.dat"), r#"{"minecraft:random_tick_speed": 7}"#, |p| {
            format!("{:?}", p.s.rules.get("minecraft:random_tick_speed"))
        }),
        ("weather", data.join("weather.dat"), "{raining: 1b, rain_time: 5000}", |p| p.s.life.weather.raining.to_string()),
        ("clocks", data.join("world_clocks.dat"), r#"{"minecraft:overworld": {total_ticks: 777L}}"#, |p| {
            format!("{:?}", p.s.clocks)
        }),
        ("map", data.join("maps").join("3.dat"), "{xCenter: 64, zCenter: 64}", |p| p.s.map_get(3).is_some().to_string()),
        ("map numbers", data.join("maps").join("last_id.dat"), "{map: 41}", |p| {
            p.s.map_create(0.0, 0.0, 0, false, false).to_string()
        }),
        ("trader", data.join("wandering_trader.dat"), "{spawn_delay: 20000, spawn_chance: 40}", |p| {
            p.s.mobs.npc.tick_delay = 1;
            p.s.trader_spawner_tick();
            format!("{} {}", p.s.mobs.npc.spawn_delay, p.s.mobs.npc.spawn_chance)
        }),
        ("raids", overworld.join("raids.dat"), "{next_id: 9, tick: 5, raids: []}", |p| {
            p.s.raids_tick();
            p.s.mobs.ill.raids.next_id.to_string()
        }),
        (
            "dragon fight",
            end.join("ender_dragon_fight.dat"),
            "{dragon_killed: 1b, previously_killed: 1b, needs_state_scanning: 0b, gateways: [I; 1, 2]}",
            |p| {
                p.s.in_world(THE_END, |s| {
                    s.fight_tick();
                    s.mobs.end.fight.as_ref().map_or(0, |f| f.gateways.len()).to_string()
                })
            },
        ),
    ]
}

/// What a world makes of its saved data files, all written by `version` (`None`: no file), their
/// conversion made to fail or not.
fn read_saved_files(dir: &Path, data: &Arc<VersionData>, version: Option<(i32, bool)>) -> Vec<(&'static str, String)> {
    let files = saved_files(dir);
    for (name, path, content, _) in &files {
        let _ = std::fs::remove_file(path);
        let Some((version, fails)) = version else { continue };
        let root = with_version(Nbt::Compound(vec![("data".into(), snbt(content))]), version);
        write(path, &dat(&if fails { failing(root) } else { root }));
        assert!(path.is_file(), "{name}");
    }
    let mut p = Probe::open(dir, data.clone());
    let read = files.iter().map(|(name, _, _, read)| (*name, read(&mut p))).collect();
    drop(p);
    read
}

/// All the saved data files are converted as they are read: those of an older version give what the
/// same ones of today do, and one whose conversion fails is as good as absent. A world the game
/// brought to 26.2 keeps files of 26.1 (4786), which nothing changed since, one it brought to 26.4 those
/// of 26.3 (5023): read too. The old code
/// read them all as current data, whatever their version.
#[test]
fn every_saved_data_file_is_converted() {
    let (dir, data) = flat_world("saved-data");
    let absent = read_saved_files(&dir, &data, None);
    let current = read_saved_files(&dir, &data, Some((DATA_VERSION, false)));
    for (none, some) in absent.iter().zip(&current) {
        assert_ne!(none, some, "the file changes nothing");
    }
    for version in [OLD, 4786, 5023] {
        assert_eq!(read_saved_files(&dir, &data, Some((version, false))), current, "version {version}");
    }
    assert_eq!(read_saved_files(&dir, &data, Some((OLD, true))), absent, "conversion failed");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the conversion changes reaches the game: an objective that counts the uses of an item
/// renamed since goes on counting them. The old code left it on the old name, which nothing uses.
#[test]
fn an_objective_follows_its_renamed_item() {
    let world = scratch("am2-objective");
    let board = snbt(
        r#"{data: {Objectives: [{Name: "used", CriteriaName: "minecraft.used:minecraft.ocean_explorer_map",
            DisplayName: "used", RenderType: "integer"}]}}"#,
    );
    write(&minecraft_data(&world).join("scoreboard.dat"), &dat(&with_version(board, OLD)));
    let read = crate::commands::scores::Board::read(&world);
    let criteria: Vec<&str> = read.objectives.iter().map(|o| o.criteria.as_str()).collect();
    assert_eq!(criteria, ["minecraft.used:minecraft.ocean_monument_map"]);
}

/// A world with a file the conversion does not cover, with something in it that a rule changes, does
/// not open: without it the world would go on with the values of a new one. The file stays as it was,
/// and opens the world once the game has brought it to this version. The old code read it as it was (an
/// objective that counts a block renamed since) and wrote that over the file.
#[test]
fn a_file_too_old_to_convert_is_kept() {
    let (dir, data) = flat_world("kept");
    let scoreboard = minecraft_data(&dir).join("scoreboard.dat");
    let border = minecraft_data(&crate::world::dimension_dir(&dir, crate::dims::NETHER)).join("world_border.dat");
    let board = |version: i32| {
        let objective = r#"{Name: "paths", CriteriaName: "minecraft.mined:minecraft.grass_path", DisplayName: "paths", RenderType: "integer"}"#;
        dat(&with_version(snbt(&format!("{{data: {{Objectives: [{objective}]}}}}")), version))
    };
    let old_border = dat(&with_version(snbt("{data: {size: 5000.0d}}"), TOO_OLD));
    for (path, old) in [(&scoreboard, board(TOO_OLD)), (&border, old_border)] {
        write(path, &old);
        assert_told(&host_turned_away(&dir, &data), "data version 7", "refused");
        assert_eq!(std::fs::read(path).expect("file"), old, "written over");
        std::fs::remove_file(path).expect("removed");
    }
    let run = |p: &mut Probe, command: &str| {
        let src = p.s.server_source();
        assert!(p.s.perform(src, command).0, "{command}");
    };
    // Brought to this version (by the game): read and saved like any other.
    write(&scoreboard, &board(DATA_VERSION));
    let mut p = Probe::open(&dir, data);
    assert_eq!(p.s.cmd.scores.objectives.len(), 1);
    run(&mut p, "scoreboard objectives add other dummy");
    p.s.save(true);
    drop(p);
    let saved = nbtio::read_dat(&scoreboard).expect("scoreboard");
    assert_eq!(nbtio::list(saved.get("data").and_then(|d| d.get("Objectives"))).len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

fn stats_file(world: &Path, name: &str) -> PathBuf {
    let uuid = nbtio::uuid_text(rc_client::offline_uuid(name));
    world.join("players").join("stats").join(format!("{uuid}.json"))
}

/// Statistics of an older version count under today's names. The old code kept the old ones, which
/// it then sent to the client and saved.
#[test]
fn statistics_are_converted() {
    let world = scratch("am2-stats");
    let file = |version: i32| {
        format!(r#"{{"stats":{{"minecraft:used":{{"minecraft:ocean_explorer_map":3}}}},"DataVersion":{version}}}"#)
    };
    for (version, name) in [(OLD, "ocean_monument_map"), (4786, "ocean_monument_map"), (DATA_VERSION, "ocean_explorer_map")] {
        write(&stats_file(&world, "A"), file(version).as_bytes());
        let stats = crate::stats::Stats::read(&world, rc_client::offline_uuid("A"), "A").expect("statistics");
        assert_eq!(stats.get("minecraft:used", &format!("minecraft:{name}")), 3, "version {version}");
    }
}

/// Advancements of an older version keep their order (which was started first) and their content; a
/// file of this version is not touched, one that is no JSON is left to its reader.
#[test]
fn advancements_keep_their_order() {
    let path = Path::new("advancements.json");
    let read = |text: &str| {
        let text = current_json(FileKind::Advancements, path, text.as_bytes().to_vec()).expect("read");
        String::from_utf8(text).expect("text")
    };
    let entries = r#""minecraft:story/root":{"criteria":{"crafting_table":"2026-01-02 03:04:05 +0400"},"done":true},
        "minecraft:adventure/root":{"criteria":{"b":"2026-01-02 03:04:06 +0400"},"done":false}"#;
    let order = |text: &str| ["story/root", "adventure/root"].map(|id| text.find(id).expect("advancement"));
    let converted = read(&format!(r#"{{{entries},"DataVersion":{OLD}}}"#));
    assert!(order(&converted).is_sorted(), "{converted}");
    let value: serde_json::Value = serde_json::from_str(&converted).expect("JSON");
    assert_eq!(value["DataVersion"], DATA_VERSION);
    assert_eq!(value["minecraft:story/root"]["criteria"]["crafting_table"], "2026-01-02 03:04:05 +0400");
    for text in [format!(r#"{{ {entries}, "DataVersion": {DATA_VERSION} }}"#), "{\"cut\":".into(), "[]".into()] {
        assert_eq!(read(&text), text);
    }
}

/// Statistics or advancements that are not converted: neither the host nor a guest enters the world,
/// told what the game tells, and the files stay as they were. The old code let them in with the old
/// data taken for current ones, written over at the first save.
#[test]
fn players_whose_progress_is_not_converted_do_not_enter() {
    let marker = nbtio::CONVERTS_FOR;
    let failing = format!(r#"{{"{marker}":"x","stats":{{}},"DataVersion":{OLD}}}"#);
    let too_old = r#"{"stats":{"minecraft:mined":{"minecraft:grass_path":1}},"DataVersion":7}"#.to_owned();
    let refused = "multiplayer.disconnect.invalid_player_data";
    let cases = [("stats", &failing, refused), ("stats", &too_old, "data version 7"), ("advancements", &failing, refused)];
    let file = |dir: &Path, folder: &str, name: &str| {
        let uuid = nbtio::uuid_text(rc_client::offline_uuid(name));
        dir.join("players").join(folder).join(format!("{uuid}.json"))
    };
    let (dir, data) = flat_world("progress-host");
    for (folder, text, told) in cases {
        let path = file(&dir, folder, "Host");
        write(&path, text.as_bytes());
        assert_told(&host_turned_away(&dir, &data), told, folder);
        assert_eq!(&std::fs::read_to_string(&path).expect("file"), text, "{folder}: written over");
        std::fs::remove_file(&path).expect("removed");
    }
    let _ = std::fs::remove_dir_all(&dir);
    let (mut p, dir) = crate::tests_g3f13::open("am2-progress-guest");
    crate::lan::announce::LOCAL_ONLY.store(true, Ordering::Relaxed);
    p.s.lan_publish(0).expect("opening");
    for (rank, (folder, text, told)) in cases.into_iter().enumerate() {
        let name = format!("Guest{rank}");
        let path = file(&dir, folder, &name);
        write(&path, text.as_bytes());
        guest_turned_away(&mut p, &name, told);
        p.s.save(true);
        assert_eq!(&std::fs::read_to_string(&path).expect("file"), text, "{folder}: written over");
    }
    p.s.lan_close();
    crate::tests_g3f13::finish(p, dir);
}

/// A structure template of an older version, from the world's folder or a data pack, is converted:
/// a sign of before 26.3 keeps the right to run operator commands. One whose conversion fails gives
/// nothing. The old code placed the block entities as they were written.
#[test]
fn templates_are_converted() {
    let (dir, data) = flat_world("templates");
    let sign = snbt(
        r#"{size: [1, 1, 1], entities: [], palette: [{Name: "minecraft:oak_sign"}],
            blocks: [{pos: [0, 0, 0], state: 0, nbt: {id: "minecraft:sign"}}]}"#,
    );
    let old = with_version(sign, OLD);
    let world = |name: &str| dir.join("generated").join("t").join("structure").join(format!("{name}.nbt"));
    write(&world("old"), &dat(&old));
    write(&world("failing"), &dat(&failing(old.clone())));
    let mut p = Probe::open(&dir, data);
    let signs = |t: crate::tech_blocks::Tpl| {
        let blocks = t.t.palettes[0].iter();
        blocks.map(|b| b.nbt.as_ref().and_then(|n| nbtio::int(n, "allow_op_features"))).collect::<Vec<_>>()
    };
    assert_eq!(p.s.template_get("t:old").map(signs), Some(vec![Some(1)]));
    assert!(p.s.template_get("t:failing").is_none(), "read all the same");
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What `/locate` and the exploration maps read of a stored chunk is converted, that part alone; a
/// reference added to it is written with the whole chunk at this version. A chunk that is not
/// converted is not written over. The old code wrote the reference back into the old chunk as it was.
#[test]
fn structure_starts_are_read_converted() {
    let (p, dir) = crate::tests_g3f13::open("am2-starts");
    let (data, path) = (p.s.data.clone(), p.s.dim.region_path("region", (100, 100)));
    drop(p);
    let id = "minecraft:village_plains";
    let chunk = |x: i32, version: i32| {
        let root = snbt(&format!(
            r#"{{xPos: {x}, zPos: 100, Status: "minecraft:full", sections: [],
                structures: {{References: {{}}, starts: {{"{id}": {{id: "{id}", references: 0}}}}}}}}"#
        ));
        with_version(root, version)
    };
    write_raw(&path, (100, 100), &chunk(100, OLD));
    write_raw(&path, (101, 100), &failing(chunk(101, OLD)));
    // Too old to be converted: under `Level`, its structures under other names.
    let before = r#"{Level: {xPos: 102, zPos: 100, Status: "full", Structures: {Starts: {Village: {id: "Village"}}}}}"#;
    write_raw(&path, (102, 100), &with_version(snbt(before), TOO_OLD));
    let mut p = Probe::open(&dir, data);
    let recorded = |p: &Probe, x: i32| {
        let starts = p.s.dim.stored_starts((x, 100))?;
        Some(starts.get("structures").and_then(|s| s.get("starts")?.get(id)).is_some())
    };
    assert_eq!([100, 101, 102, 103].map(|x| recorded(&p, x)), [Some(true), None, Some(false), None]);
    let before = [101, 102].map(|x| read_raw(&path, (x, 100)));
    let generator = p.s.locate_gen().expect("generator");
    for x in 100..103 {
        assert!(p.s.try_add_structure_reference(&generator, x, 100, id));
    }
    p.s.save(true);
    drop(p);
    let root = nbtio::parse_root(&read_raw(&path, (100, 100)).expect("chunk")).expect("compound");
    let references = root.get("structures").and_then(|s| nbtio::int(s.get("starts")?.get(id)?, "references"));
    assert_eq!((nbtio::int(&root, "DataVersion"), references), (Some(i64::from(DATA_VERSION)), Some(1)));
    assert_eq!([101, 102].map(|x| read_raw(&path, (x, 100))), before, "written over");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A map counter older than the conversion covers still counts: a new map takes the number after it,
/// the maps of that time, not read themselves, stay as they are, and the new one is there at the next
/// opening. The old code started again at 0 and wrote the new map over the old one.
#[test]
fn a_new_map_takes_no_old_map_number() {
    let (dir, data) = flat_world("map-counter");
    let maps = minecraft_data(&dir).join("maps");
    let old_maps: Vec<Vec<u8>> = (0..4)
        .map(|n| dat(&with_version(snbt(&format!("{{data: {{xCenter: {n}, zCenter: 0, dimension: 0}}}}")), TOO_OLD)))
        .collect();
    for (n, bytes) in old_maps.iter().enumerate() {
        write(&maps.join(format!("{n}.dat")), bytes);
    }
    let counter = maps.join("last_id.dat");
    write(&counter, &dat(&with_version(snbt("{map: 3s}"), TOO_OLD)));
    let mut p = Probe::open(&dir, data.clone());
    assert!(p.s.map_get(0).is_none(), "a map too old to convert read as one of today");
    assert_eq!(p.s.map_create(500.0, 500.0, 0, true, false), 4);
    p.s.save(true);
    drop(p);
    for (n, bytes) in old_maps.iter().enumerate() {
        assert_eq!(&std::fs::read(maps.join(format!("{n}.dat"))).expect("old map"), bytes, "map {n}");
    }
    let saved = nbtio::read_dat(&counter).expect("counter");
    assert_eq!(saved.get("data").and_then(|d| nbtio::int(d, "map")), Some(4));
    let mut p = Probe::open(&dir, data);
    assert_eq!(p.s.map_get(4).map(|m| m.cx), Some(512), "the new map was not saved");
    assert_eq!(p.s.map_create(0.0, 0.0, 0, true, false), 5);
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The counter as each version left it: at the root before 1.13, under `data` since. Taken for one of
/// the other form, it started again at 0 and the new map took the place of an old one.
#[test]
fn the_map_counter_is_read_in_both_its_forms() {
    let (dir, data) = flat_world("map-counter-forms");
    let maps = minecraft_data(&dir).join("maps");
    let old_map = dat(&with_version(snbt("{data: {xCenter: 0, zCenter: 0, dimension: \"minecraft:overworld\"}}"), 5023));
    let nested = "{data: {map: 41}}";
    for (counter, version) in [("{map: 41s}", TOO_OLD), (nested, TOO_OLD), (nested, 5023), (nested, DATA_VERSION)] {
        write(&maps.join("0.dat"), &old_map);
        write(&maps.join("last_id.dat"), &dat(&with_version(snbt(counter), version)));
        let mut p = Probe::open(&dir, data.clone());
        assert_eq!(p.s.map_create(500.0, 500.0, 0, true, false), 42, "{counter} of {version}");
        p.s.save(true);
        drop(p);
        assert_eq!(std::fs::read(maps.join("0.dat")).expect("old map"), old_map, "{counter} of {version}: map lost");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The files to keep are those of the world being opened: one made where a deleted world had such a
/// file saves its own. The old code never wrote it, as long as the program ran.
#[test]
fn a_world_made_anew_forgets_the_files_to_keep() {
    let (dir, data) = flat_world("made-anew");
    let map = minecraft_data(&dir).join("maps").join("0.dat");
    write(&map, &dat(&with_version(snbt("{data: {xCenter: 0, zCenter: 0, dimension: 0}}"), TOO_OLD)));
    let mut p = Probe::open(&dir, data.clone());
    assert!(p.s.map_get(0).is_none());
    assert!(crate::saved_data::is_kept(&map));
    drop(p);
    std::fs::remove_dir_all(&dir).expect("world deleted");
    let mut w = NewWorld::new("made-anew");
    (w.seed, w.preset) = (1, Preset::Flat);
    create_world(&dir, &data, &w).expect("world creation");
    let mut p = Probe::open(&dir, data);
    assert_eq!(p.s.map_create(0.0, 0.0, 0, true, false), 0);
    p.s.save(true);
    drop(p);
    assert!(map.is_file(), "the new map was not saved");
    let _ = std::fs::remove_dir_all(&dir);
}

fn settings_file(world: &Path) -> PathBuf {
    minecraft_data(world).join("world_gen_settings.dat")
}

/// The generation settings `root` with another generator for the overworld.
fn with_generator(root: &Nbt, generator: &str) -> Nbt {
    let mut root = root.clone();
    let overworld = nbtio::get_mut(&mut root, "data")
        .and_then(|d| nbtio::get_mut(d, "dimensions"))
        .and_then(|d| nbtio::get_mut(d, OVERWORLD));
    nbtio::set(overworld.expect("overworld"), "generator", snbt(generator));
    root
}

/// A world pack giving dimensions of the game: their names and files.
fn write_dimensions(world: &Path, files: &[(&str, &str)]) {
    let pack = world.join("datapacks").join("t");
    write(&pack.join("pack.mcmeta"), br#"{"pack":{"description":"t","min_format":107,"max_format":200}}"#);
    for (name, text) in files {
        write(&pack.join(format!("data/minecraft/dimension/{name}.json")), text.as_bytes());
    }
}

const GOLD_OVERWORLD: &str = r#"{"type":"minecraft:overworld","generator":{"type":"minecraft:flat","settings":{
    "biome":"minecraft:desert","layers":[{"block":"minecraft:gold_block","height":1}]}}}"#;

/// Generation settings the game cannot read refuse the world, before anything is written: the host
/// is told, the check before the opening says it too, the optimisation does not start. The old code
/// opened the world with the seed 0 and no terrain to generate.
#[test]
fn unreadable_generation_settings_refuse_the_world() {
    let (dir, data) = flat_world("settings-refused");
    let good = nbtio::read_dat(&settings_file(&dir)).expect("settings");
    let without = |field: &str| {
        let mut root = good.clone();
        nbtio::remove(nbtio::get_mut(&mut root, "data").expect("data"), field);
        dat(&root)
    };
    let mut unknown = good.clone();
    let overworld = nbtio::get_mut(&mut unknown, "data")
        .and_then(|d| nbtio::get_mut(d, "dimensions"))
        .and_then(|d| nbtio::get_mut(d, OVERWORLD));
    nbtio::set(overworld.expect("overworld"), "type", Nbt::String("lost:type".into()));
    // Of the shape the game deems stable, but made with a pack taken away since.
    let named = |generator: &str| Some(dat(&with_generator(&good, generator)));
    let safe_mode = crate::packs::OpenRules { safe_mode: true, ..Default::default() };
    // The world never opened: its folder holds what the creation wrote.
    let before = files_of(&minecraft_data(&dir));
    for (tag, content) in [
        ("missing", None),
        ("damaged", Some(b"damaged".to_vec())),
        ("no seed", Some(without("seed"))),
        ("no dimensions", Some(without("dimensions"))),
        ("unknown type", Some(dat(&unknown))),
        (
            "unknown noise settings",
            named(
                r#"{type: "minecraft:noise", settings: "lost:noise",
                    biome_source: {type: "minecraft:multi_noise", preset: "minecraft:overworld"}}"#,
            ),
        ),
        (
            "unknown single biome",
            named(
                r#"{type: "minecraft:noise", settings: "minecraft:overworld",
                    biome_source: {type: "minecraft:fixed", biome: "lost:biome"}}"#,
            ),
        ),
        (
            "unknown layer",
            named(r#"{type: "minecraft:flat", settings: {biome: "minecraft:plains", layers: [{block: "lost:block", height: 1}]}}"#),
        ),
    ] {
        match &content {
            Some(bytes) => write(&settings_file(&dir), bytes),
            None => std::fs::remove_file(settings_file(&dir)).expect("removed"),
        }
        assert_told(&host_turned_away(&dir, &data), "world generation settings", tag);
        for rules in [Default::default(), safe_mode] {
            let checked = crate::packs::check_world(&data, &dir, rules);
            assert!(checked.is_err_and(|why| why.starts_with("world generation settings")), "{tag}: accepted");
        }
        assert!(crate::storage::refresh_level(&dir, Some(&data), Default::default()).is_err(), "{tag}: optimised");
        let mut expected = before.clone();
        expected.remove("world_gen_settings.dat");
        expected.extend(content.map(|bytes| ("world_gen_settings.dat".to_owned(), bytes)));
        assert_eq!(files_of(&minecraft_data(&dir)), expected, "{tag}: files changed");
    }
    let single_biome = r#"{type: "minecraft:noise", settings: "minecraft:overworld",
        biome_source: {type: "minecraft:fixed", biome: "minecraft:desert"}}"#;
    for root in [with_generator(&good, single_biome), good] {
        write(&settings_file(&dir), &dat(&root));
        for rules in [Default::default(), safe_mode] {
            assert_eq!(crate::packs::check_world(&data, &dir, rules), Ok(None));
        }
    }
    drop(Probe::open(&dir, data));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The same with a data pack that gives the overworld: the world opens on a random seed and the
/// pack's dimensions, its own from then on.
#[test]
fn a_pack_overworld_stands_in_for_unreadable_settings() {
    let (dir, data) = flat_world("settings-pack");
    write_dimensions(&dir, &[("overworld", GOLD_OVERWORLD)]);
    write(&settings_file(&dir), b"damaged");
    // The backup is offered before the settings are made anew: neither Nether nor End is left.
    let question = || crate::packs::check_world(&data, &dir, Default::default()).expect("accepted");
    assert_eq!(question(), Some(crate::packs::Unstable::Experimental));
    let nether = r#"{"type":"minecraft:the_nether","generator":{"type":"minecraft:noise","settings":"minecraft:nether",
        "biome_source":{"type":"minecraft:multi_noise","preset":"minecraft:nether"}}}"#;
    let end = r#"{"type":"minecraft:the_end","generator":{"type":"minecraft:noise","settings":"minecraft:end",
        "biome_source":{"type":"minecraft:the_end"}}}"#;
    write_dimensions(&dir, &[("the_nether", nether), ("the_end", end)]);
    assert_eq!(question(), None, "the pack gives the three dimensions");
    for name in ["the_nether", "the_end"] {
        std::fs::remove_file(dir.join(format!("datapacks/t/data/minecraft/dimension/{name}.json"))).expect("removed");
    }
    let seed_of = |p: Probe| p.s.world_seed();
    let seed = seed_of(Probe::open(&dir, data.clone()));
    let settings = world_gen_settings(&dir).expect("written anew");
    assert_eq!(nbtio::int(&settings, "seed"), Some(seed));
    assert!(GenSettings::read(&dir).is_flat(OVERWORLD));
    assert_eq!(seed_of(Probe::open(&dir, data)), seed, "another seed at each opening");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Settings that list dimensions without an overworld the game can read refuse the world whatever its
/// packs bring: the seed they hold is not lost. Another dimension that cannot be read, or an overworld
/// of which something is left, only makes them unreadable: the world opens on a random seed, once the
/// backup is offered. The old code put a random seed in the place of them all.
#[test]
fn a_pack_overworld_does_not_replace_a_missing_one() {
    let (dir, data) = flat_world("settings-no-overworld");
    write_dimensions(&dir, &[("overworld", GOLD_OVERWORLD)]);
    let good = nbtio::read_dat(&settings_file(&dir)).expect("settings");
    let edited = |edit: fn(&mut Nbt)| {
        let mut root = good.clone();
        edit(nbtio::get_mut(&mut root, "data").and_then(|d| nbtio::get_mut(d, "dimensions")).expect("dimensions"));
        root
    };
    let lost_noise = r#"{type: "minecraft:noise", settings: "lost:noise",
        biome_source: {type: "minecraft:multi_noise", preset: "minecraft:overworld"}}"#;
    // A list of biomes that is not whole leaves nothing, even with a biome the game knows.
    let climate = "{temperature: 0f, humidity: 0f, continentalness: 0f, erosion: 0f, weirdness: 0f, depth: 0f, offset: 0f}";
    let lost_biome = format!(
        r#"{{type: "minecraft:noise", settings: "minecraft:overworld", biome_source: {{type: "minecraft:multi_noise",
            biomes: [{{biome: "minecraft:plains", parameters: {climate}}}, {{biome: "lost:biome", parameters: {climate}}}]}}}}"#
    );
    // Two faults: what the overworld names is looked up whatever else is wrong.
    let data_of = |root: &mut Nbt, edit: fn(&mut Nbt)| edit(nbtio::get_mut(root, "data").expect("data"));
    let mut without_seed = with_generator(&good, lost_noise);
    data_of(&mut without_seed, |settings| nbtio::remove(settings, "seed"));
    let mut without_type = with_generator(&good, lost_noise);
    data_of(&mut without_type, |settings| {
        let dimensions = nbtio::get_mut(settings, "dimensions").expect("dimensions");
        nbtio::remove(nbtio::get_mut(dimensions, THE_END).expect("end"), "type");
    });
    for (tag, root) in [
        ("no overworld", edited(|dimensions| nbtio::remove(dimensions, OVERWORLD))),
        ("unknown generator", with_generator(&good, r#"{type: "lost:generator"}"#)),
        ("unknown noise settings", with_generator(&good, lost_noise)),
        ("unknown biome of a list", with_generator(&good, &lost_biome)),
        ("unknown noise settings and no seed", without_seed),
        ("unknown noise settings and End without type", without_type),
    ] {
        let bytes = dat(&root);
        write(&settings_file(&dir), &bytes);
        let checked = crate::packs::check_world(&data, &dir, Default::default());
        assert!(checked.is_err_and(|why| why.starts_with("world generation settings")), "{tag}: accepted");
        assert_told(&host_turned_away(&dir, &data), "world generation settings", tag);
        assert!(std::fs::read(settings_file(&dir)).expect("settings") == bytes, "{tag}: written over");
    }
    let lost_block = r#"{type: "minecraft:flat", settings: {layers: [{block: "lost:block", height: 1}]}}"#;
    let lost_square = r#"{type: "minecraft:noise", settings: "minecraft:overworld",
        biome_source: {type: "minecraft:checkerboard", biomes: ["minecraft:plains", "lost:biome"]}}"#;
    let offered = Ok(Some(crate::packs::Unstable::Experimental));
    for (tag, root) in [
        ("another dimension", edited(|dimensions| nbtio::set(dimensions, "lost:world", snbt(r#"{type: "lost:type"}"#)))),
        ("unknown layer", with_generator(&good, lost_block)),
        ("unknown biome of a checkerboard", with_generator(&good, lost_square)),
    ] {
        write(&settings_file(&dir), &dat(&root));
        assert_eq!(crate::packs::check_world(&data, &dir, Default::default()), offered, "{tag}");
        let settings = GenSettings::read_under(&dir, &game_jar(&data), &data);
        assert_eq!(settings.dimension(OVERWORLD), None, "{tag}: read all the same");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn game_jar(data: &VersionData) -> crate::registries::Jar {
    crate::registries::Jar::read(&crate::registries::client_jar(data).expect("client jar")).expect("jar read")
}

/// Settings that say nothing of the structures let them generate, for the generation as for the
/// commands. The old code generated none.
#[test]
fn structures_generate_unless_told_otherwise() {
    let (dir, data) = flat_world("settings-structures");
    let good = nbtio::read_dat(&settings_file(&dir)).expect("settings");
    for (setting, expected) in [(None, true), (Some(0), false), (Some(1), true)] {
        let mut root = good.clone();
        let settings = nbtio::get_mut(&mut root, "data").expect("data");
        nbtio::remove(settings, "generate_structures");
        if let Some(v) = setting {
            nbtio::set(settings, "generate_structures", Nbt::Byte(v));
        }
        write(&settings_file(&dir), &dat(&root));
        assert_eq!(crate::generation::structures_enabled(&dir), expected, "{setting:?}: generation");
        assert_eq!(Probe::open(&dir, data.clone()).s.world_has_structures(), expected, "{setting:?}: commands");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
