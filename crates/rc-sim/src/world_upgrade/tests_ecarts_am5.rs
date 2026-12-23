//! Whole worlds of older versions, made up for these tests (`tests/oracle/README.md`): their files
//! moved and converted like the official game's own conversion does, then the world opened, and saved
//! with what its player had left in it.

use super::*;
use crate::nbtio;
use crate::region::{RegionFile, local_index};
use crate::storage;

/// An older world and what the game makes of it, by path: a region file is a compound of chunks by
/// place (`"0 31"`), any other compound a gzip file, a text a file as it is.
struct Case {
    name: String,
    files: Nbt,
    upgraded: Nbt,
}

fn cases() -> Vec<Case> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("oracle");
    let read = |name: &str| {
        let text = std::fs::read_to_string(folder.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        crate::commands::snbt::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let names = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
    let mut cases: Vec<Case> = names
        .filter_map(|file| {
            let name = file.strip_suffix(".in.snbt")?.to_owned();
            Some(Case { files: read(&file), upgraded: read(&format!("{name}.out.snbt")), name })
        })
        .collect();
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    cases
}

fn fields(compound: &Nbt) -> &[(String, Nbt)] {
    if let Nbt::Compound(fields) = compound { fields } else { &[] }
}

fn place(text: &str) -> (i32, i32) {
    let (x, z) = text.split_once(' ').expect("x z");
    (x.parse().unwrap(), z.parse().unwrap())
}

/// The world of `case` in a folder of its own.
fn written(case: &Case, tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rc-am5-{tag}-{}-{}", case.name, std::process::id()));
    let world = rc_testdata::scratch(dir).join("saves").join("Old World");
    for (name, content) in fields(&case.files) {
        let path = world.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        match content {
            Nbt::String(text) => std::fs::write(path, text).unwrap(),
            chunks if name.ends_with(".mca") => {
                let mut region = RegionFile::open_or_create(&path).unwrap();
                for (at, chunk) in fields(chunks) {
                    let (x, z) = place(at);
                    region.write(local_index(x, z), x, z, &nbtio::encode_root(chunk)).unwrap();
                }
                region.close().unwrap();
            }
            root => std::fs::write(path, nbtio::gzip(&nbtio::encode_root(root))).unwrap(),
        }
    }
    world
}

/// The files of `folder` that the game's result has too, and the names of all of them.
fn read_back(folder: &Path, expected: &Nbt) -> (Nbt, Vec<String>) {
    let mut names = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(dir) = folders.pop() {
        for entry in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if entry.is_dir() {
                folders.push(entry);
            } else {
                names.push(entry.strip_prefix(folder).unwrap().to_str().unwrap().replace('\\', "/"));
            }
        }
    }
    names.sort();
    let read = fields(expected).iter().filter(|(name, _)| names.contains(name)).map(|(name, content)| {
        let path = folder.join(name);
        let content = match content {
            Nbt::String(_) => Nbt::String(std::fs::read_to_string(path).unwrap()),
            _ if name.ends_with(".mca") => {
                let mut region = RegionFile::open(&path, false).unwrap();
                let present: Vec<usize> = region.present().collect();
                Nbt::Compound(
                    present
                        .into_iter()
                        .map(|i| {
                            let (x, z) = ((i % 32) as i32, (i / 32) as i32);
                            let bytes = region.read(i, x, z).unwrap().expect("a chunk");
                            (format!("{x} {z}"), nbtio::parse_root(&bytes).unwrap())
                        })
                        .collect(),
                )
            }
            _ => nbtio::read_dat(&path).unwrap(),
        };
        (name.clone(), content)
    });
    (Nbt::Compound(read.collect()), names)
}

/// Where two values differ; the fields of a compound have no order.
fn differences(at: &str, game: &Nbt, ours: &Nbt, found: &mut Vec<String>) {
    match (game, ours) {
        (Nbt::Compound(g), Nbt::Compound(o)) => {
            for (key, value) in g {
                match ours.get(key) {
                    Some(ours) => differences(&format!("{at}/{key}"), value, ours, found),
                    None => found.push(format!("{at}/{key}: missing, the game has {value:?}")),
                }
            }
            for (key, value) in o.iter().filter(|(key, _)| game.get(key).is_none()) {
                found.push(format!("{at}/{key}: {value:?}, not in the game's"));
            }
        }
        (Nbt::List(g), Nbt::List(o)) if g.len() == o.len() => {
            for (i, (game, ours)) in g.iter().zip(o).enumerate() {
                differences(&format!("{at}[{i}]"), game, ours, found);
            }
        }
        _ if game == ours => {}
        _ => found.push(format!("{at}: {ours:?}, the game has {game:?}")),
    }
}

/// Every file of an older world goes where the game puts it, with what the game writes in it; then
/// "Optimize World", which reads each chunk as the running game does, gives the game's chunks. The
/// old code refused these worlds.
#[test]
fn older_worlds_become_what_the_game_makes_of_them() {
    let cases = cases();
    assert!(!cases.is_empty());
    for case in cases {
        let world = written(&case, "files");
        let progress = Progress::default();
        let lock = upgrade(&world, SessionLock::take(&world).unwrap(), &progress);
        lock.unwrap_or_else(|e| panic!("{}: {e}", case.name)).release();
        // Before the optimisation, which writes it too. The date is the test's.
        let mut level = nbtio::read_dat(&world.join("level.dat")).unwrap();
        let data = nbtio::get_mut(&mut level, "Data").expect("Data");
        assert!(data.get("LastPlayed").and_then(Nbt::as_i64).is_some_and(|date| date > 1_700_000_000_000));
        nbtio::set(data, "LastPlayed", Nbt::Long(0));

        let (_, work) = storage::refresh_level(&world, None, Default::default()).expect("optimised");
        storage::optimize(&world, false, &work);
        assert_eq!((work.stage.load(Ordering::Relaxed), work.skipped.load(Ordering::Relaxed)), (2, 0), "{}", case.name);

        let (mut ours, mut names) = read_back(&world, &case.upgraded);
        nbtio::set(&mut ours, "level.dat", level);
        names.retain(|name| name != "level.dat_old" && name != "session.lock");
        let mut found = Vec::new();
        differences("", &case.upgraded, &ours, &mut found);
        found.extend(
            names
                .iter()
                .filter(|name| case.upgraded.get(name).is_none())
                .map(|name| format!("{name}: not in the game's")),
        );
        assert!(found.is_empty(), "{}:\n{}", case.name, found.join("\n"));
        let _ = std::fs::remove_dir_all(world.ancestors().nth(2).unwrap());
    }
}

/// Fields that change with the time played, and those an older version wrote and the game leaves
/// beside the new ones.
const NOT_COMPARED: [&str; 15] = [
    "Age",
    "Air",
    "EggLayTime",
    "Fire",
    "Fuse",
    "OnGround",
    "Particle",
    "cooking_time_spent",
    "duration",
    "foodTickTimer",
    "fuse",
    "life",
    "lit_time_remaining",
    "ticks_in_hive",
    "ticks_since_song_started",
];

/// What tells an element of a saved list from the others: an entity, a block entity, a stack, an
/// attribute or an effect.
fn identity(element: &Nbt) -> Option<Vec<&Nbt>> {
    let keys = [&["UUID"][..], &["x", "y", "z"], &["Slot"], &["slot"], &["id"]];
    keys.iter().find_map(|keys| keys.iter().map(|key| element.get(key)).collect())
}

/// The value as the running game writes it: a compound of one name is that name, an array of a
/// component a list, and `minecraft:` always there.
fn as_written(value: &Nbt) -> Nbt {
    match value {
        Nbt::Compound(f) if matches!(&f[..], [(key, Nbt::String(_))] if key == "text" || key == "id") => f[0].1.clone(),
        Nbt::IntArray(values) => Nbt::List(values.iter().copied().map(Nbt::Int).collect()),
        Nbt::String(s) => Nbt::String(s.strip_prefix("minecraft:").unwrap_or(s).to_owned()),
        Nbt::Short(value) => Nbt::Int((*value).into()),
        _ => value.clone(),
    }
}

/// What of the game's value ours has lost, changed or doubled; it may hold more.
fn lost(at: &str, game: &Nbt, ours: &Nbt, found: &mut Vec<String>) {
    match (game, ours) {
        (Nbt::Compound(g), Nbt::Compound(_)) => {
            for (key, value) in g.iter().filter(|(key, _)| !NOT_COMPARED.contains(&key.as_str())) {
                // The values components take when they say nothing are not written.
                let unsaid = matches!((key.as_str(), value), ("count", Nbt::Int(1)) | (_, Nbt::Byte(0)))
                    || *value == Nbt::Compound(Vec::new());
                match ours.get(key) {
                    Some(ours) => lost(&format!("{at}/{key}"), value, ours, found),
                    None if unsaid => {}
                    None => found.push(format!("{at}/{key}: lost {value:?}")),
                }
            }
        }
        (Nbt::List(g), Nbt::List(o)) if g.iter().all(|e| identity(e).is_some()) => {
            for game in g {
                let id = identity(game);
                let count = |list: &[Nbt]| list.iter().filter(|e| identity(e) == id).count();
                if count(o) > count(g) {
                    found.push(format!("{at}{id:?}: {} times, {} in the game", count(o), count(g)));
                }
                match o.iter().find(|ours| identity(ours) == id) {
                    Some(ours) => lost(&format!("{at}{:?}", id.unwrap_or_default()), game, ours, found),
                    None => found.push(format!("{at}: lost {game:?}")),
                }
            }
        }
        (Nbt::List(g), Nbt::List(o)) if g.len() == o.len() => {
            for (i, (game, ours)) in g.iter().zip(o).enumerate() {
                lost(&format!("{at}[{i}]"), game, ours, found);
            }
        }
        // The recipes, with those unlocked since.
        (Nbt::List(g), Nbt::List(o)) if g.iter().all(|e| o.contains(e)) => {}
        _ if as_written(&as_written(game)) == as_written(&as_written(ours)) => {}
        _ => found.push(format!("{at}: {ours:?}, the game has {game:?}")),
    }
}

/// The 4,096 block states of a section, a state without properties as its name.
fn blocks(section: &Nbt) -> Vec<&Nbt> {
    let states = section.get("block_states").expect("block states");
    let palette = nbtio::list(states.get("palette"));
    let bits = (palette.len().next_power_of_two().trailing_zeros() as usize).max(4);
    let index = |i: usize| match states.get("data") {
        Some(Nbt::LongArray(words)) => words[i / (64 / bits)] as u64 >> (i % (64 / bits) * bits) & ((1 << bits) - 1),
        _ => 0,
    };
    (0..4096).map(|i| &palette[index(i) as usize]).collect()
}

/// What was built in `game`'s first section with a palette, block by block, that ours has not kept.
/// The ground is left out: chunks made around it since may have grown grass on its edge.
fn blocks_lost(game: &Nbt, ours: &Nbt, found: &mut Vec<String>) {
    let y = |section: &Nbt| section.get("Y").and_then(Nbt::as_i64);
    let several = |section: &&Nbt| nbtio::list(section.get("block_states").and_then(|s| s.get("palette"))).len() > 1;
    let game = nbtio::list(game.get("sections")).iter().find(several).expect("a section of the player's");
    let ours = nbtio::list(ours.get("sections")).iter().find(|section| y(section) == y(game)).expect("the section");
    let name = |state: &Nbt| state.get("id").unwrap_or(state).as_str().expect("a block").replace("minecraft:", "");
    for (i, (game, ours)) in blocks(game).into_iter().zip(blocks(ours)).enumerate() {
        if ["air", "bedrock", "stone", "dirt", "grass_block"].contains(&name(game).as_str()) {
            continue;
        }
        // The properties of a default state are not written; a trial spawner changes by itself.
        let property = |state: &Nbt, key: &str| state.get("properties").and_then(|p| p.get(key)).cloned();
        let written = fields(ours.get("properties").unwrap_or(&Nbt::Byte(0)));
        let kept = |(key, value): &(String, Nbt)| {
            key == "trial_spawner_state" || property(game, key).is_none_or(|game| game == *value)
        };
        if name(game) != name(ours) || !written.iter().all(kept) {
            found.push(format!("block {} {} {}: {ours:?}, the game has {game:?}", i & 15, i >> 8, i >> 4 & 15));
        }
    }
}

/// The world opened without the screens, played for two seconds and left: its player, and the
/// blocks, the block entities and the entities of their chunk, are saved with all that the game's
/// own conversion gives them.
#[test]
fn older_worlds_are_played_and_saved_with_what_they_held() {
    let Some(data) = rc_testdata::version_data().map(std::sync::Arc::new) else { return };
    for case in cases() {
        let world = written(&case, "played");
        // The world's owner, whoever opens it.
        let player = "players/data/00000001-0000-0002-0000-000300000004.dat";
        let mut game = case.upgraded.get(player).expect("a player").clone();
        let outcome = nbtio::upgrade(rc_datafix::FileKind::Player, &mut game, &rc_datafix::Context::default());
        assert!(matches!(outcome, rc_datafix::Outcome::Upgraded(_)), "{}: {outcome:?}", case.name);

        let (session, handle, at) = crate::tests::start_test(&world, data.clone());
        let left: Vec<f64> = nbtio::list(game.get("Pos")).iter().filter_map(crate::mobs::mob::f64_of).collect();
        assert_eq!(at.pos[..], left, "{}: the place its player left", case.name);
        crate::tests::wait_ticks(&session, 40);
        session.link.disconnect();
        handle.wait();

        let mut found = Vec::new();
        for (kind, list) in [("region", "block_entities"), ("entities", "Entities")] {
            let name = format!("dimensions/minecraft/overworld/{kind}/r.0.0.mca");
            let bytes = crate::old_world_tests::read_raw(&world.join(&name), (0, 0)).expect("the first chunk");
            let saved = nbtio::parse_root(&bytes).unwrap();
            assert_eq!(saved.get("DataVersion"), Some(&Nbt::Int(CURRENT_VERSION)), "{}: saved anew", case.name);
            let game = |name: &str| case.upgraded.get(name).and_then(|region| region.get("0 0"));
            // Before 1.17, the entities were in the chunk itself.
            let game = match game(&name) {
                Some(chunk) => chunk.get(list),
                None => game("dimensions/minecraft/overworld/region/r.0.0.mca").and_then(|chunk| chunk.get("entities")),
            };
            lost(kind, game.expect(list), saved.get(list).expect(list), &mut found);
            if kind == "region" {
                let game = case.upgraded.get(&name).and_then(|region| region.get("0 0"));
                blocks_lost(game.expect("the game's chunk"), &saved, &mut found);
            }
        }
        let saved = nbtio::read_dat(&world.join(player)).unwrap();
        lost("player", &game, &saved, &mut found);
        // Seated in a boat, the player is not where it was left; the place it came back to is checked above.
        found.retain(|what| !what.starts_with("player/Pos["));
        assert!(found.is_empty(), "{}:\n{}", case.name, found.join("\n"));
        let _ = std::fs::remove_dir_all(world.ancestors().nth(2).unwrap());
    }
}

/// A chunk the game itself fails to convert (a block predicate it cannot read, on a stack of a
/// chest) is damaged, not old: the reader says where the conversion stopped, and a new chunk takes
/// its place, like the game.
#[test]
fn a_chunk_the_game_does_not_convert_is_made_again() {
    use crate::old_world_tests::{read_raw, snbt, write_raw};
    let (p, dir) = crate::tests_g3f13::open("am5-failing-chunk");
    let (data, path) = (p.s.data.clone(), p.s.dim.region_path("region", (0, 0)));
    drop(p);
    let chunk = snbt(
        r#"{DataVersion: 3463, xPos: 0, zPos: 0, Status: "minecraft:full", sections: [], block_entities: [
            {id: "minecraft:chest", x: 0, y: 64, z: 0,
                Items: [{Slot: 0b, id: "stick", Count: 1b, tag: {CanPlaceOn: ["stone}a{"]}}]}]}"#,
    );
    write_raw(&path, (0, 0), &chunk);
    let mut p = crate::blocks::probe::Probe::open(&dir, data);
    let read = crate::loader::Read::of(&p.s.dim, &[(0, 0)], &p.s.data, &p.s.states, usize::MAX);
    match &read.chunks[..] {
        [(_, crate::world::Load::Skipped(crate::chunk::Skip::Corrupt(why)))] => {
            assert!(why.starts_with("data of version 3463 not converted"), "{why}");
        }
        _ => panic!("not read as damaged"),
    }
    p.s.load_now(&[(0, 0)]);
    p.s.save(true);
    let saved = nbtio::parse_root(&read_raw(&path, (0, 0)).expect("a chunk")).unwrap();
    assert_eq!(saved.get("DataVersion"), Some(&Nbt::Int(CURRENT_VERSION)));
    assert!(matches!(saved.get("sections"), Some(Nbt::List(sections)) if !sections.is_empty()), "no new terrain");
    crate::tests_g3f13::finish(p, dir);
}

/// A world played since before 1.13 may still hold the lists of structures of that time, which the
/// first file move reads: as long as we do not, it is refused, and left as it was.
#[test]
fn a_world_with_the_structure_lists_of_before_1_13_is_kept() {
    let case = cases().remove(0);
    let world = written(&case, "lists");
    let list = crate::old_world_tests::snbt("{DataVersion: 1343, data: {Features: {}}}");
    std::fs::write(world.join("data").join("Monument.dat"), nbtio::gzip(&nbtio::encode_root(&list))).unwrap();
    let content = || {
        let everything = read_back(&world, &case.files);
        (everything, std::fs::read(world.join("data").join("Monument.dat")).unwrap())
    };
    let before = content();
    assert_eq!(before.0.0, case.files);
    let refused = upgrade(&world, SessionLock::take(&world).unwrap(), &Progress::default());
    assert!(matches!(refused.map(SessionLock::release), Err(UpgradeError::Unsupported(_))));
    let mut after = content();
    after.0.1.retain(|name| name != "session.lock");
    assert_eq!(after, before);
    let _ = std::fs::remove_dir_all(world.ancestors().nth(2).unwrap());
}
