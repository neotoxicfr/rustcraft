//! Opening of an old world: what its `level.dat` says, the upgrade without screens, and what a cut
//! upgrade leaves behind.

use super::tests::{assert_untouched, world};
use super::*;
use crate::level::Level;
use crate::storage;

fn compound(fields: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.into())
}

/// Writes a `level.dat` with this `Data`, and gives its bytes.
fn write_level(world: &Path, data: &[(&str, Nbt)]) -> Vec<u8> {
    let bytes = nbtio::gzip(&nbtio::encode_root(&compound(&[("Data", compound(data))])));
    std::fs::create_dir_all(world).unwrap();
    std::fs::write(world.join("level.dat"), &bytes).unwrap();
    bytes
}

fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rc-am4-{tag}-{}", std::process::id()));
    rc_testdata::scratch(dir).join("saves").join("My World")
}

/// The storage format from before 1.2: listed, but refused by everything that would read or write
/// the world, which stays as it is. The old code read it as a world without chunks.
#[test]
fn a_world_from_before_1_2_is_refused_everywhere() {
    let world = folder("before-anvil");
    // Without the format's say, each of these versions would be taken.
    for version in [CURRENT_VERSION, rc_datafix::OLDEST_CONVERTIBLE - 1, -1] {
        let data = [("version", Nbt::Int(19132)), ("DataVersion", Nbt::Int(version)), ("LevelName", text("Old"))];
        let level = write_level(&world, &data);
        assert!(matches!(Level::read(&world), Err(Error::Refused(_))), "{version}: played");
        assert!(matches!(crate::server::ready_to_open(&world), (None, _)), "{version}: opened");
        let optimised = storage::refresh_level(&world, None, Default::default());
        assert!(matches!(optimised, Err(Error::Refused(_))), "{version}: optimised");
        let upgraded = upgrade(&world, SessionLock::take(&world).unwrap(), &Progress::default());
        assert!(matches!(upgraded.map(SessionLock::release), Err(UpgradeError::Aborted(_))), "{version}: upgraded");
        assert!(crate::level::is_before_anvil(&storage::read_level_summary(&world).expect("listed")));
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), level);
        assert!(!world.join(WORK_FOLDER).exists() && !world.join("level.dat_old").exists());
        SessionLock::take(&world).expect("free").release();
    }
}

/// What the world list knows of an old world is brought to this version, whatever its own, and
/// still says which one that was. The old code read an old `level.dat` as a current one: no
/// hardcore, normal difficulty.
#[test]
fn the_settings_of_an_old_world_are_read_like_current_ones() {
    let world = folder("summary");
    let summary = |data: &[(&str, Nbt)]| {
        let level = write_level(&world, data);
        let read = storage::read_level_summary(&world);
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), level, "only read");
        read
    };
    let settings = [("version", Nbt::Int(19133)), ("hardcore", Nbt::Byte(1)), ("Difficulty", Nbt::Byte(3))];
    for version in [None, Some(100), Some(2000), Some(4770)] {
        let mut data = settings.to_vec();
        data.extend(version.map(|v| ("DataVersion", Nbt::Int(v))));
        let read = summary(&data).expect("readable");
        let difficulty = read.get("difficulty_settings").expect("converted");
        assert_eq!(difficulty.get("hardcore").and_then(Nbt::as_i64), Some(1), "{version:?}");
        assert_eq!(difficulty.get("difficulty"), Some(&text("hard")), "{version:?}");
        assert_eq!(read.get("DataVersion"), version.map(Nbt::Int).as_ref());
    }
    // A format the game does not know, or none: the world is unreadable, and offered to recovery.
    for format in [None, Some(0), Some(19134)] {
        let data: Vec<_> = format.map(|f| ("version", Nbt::Int(f))).into_iter().collect();
        assert!(summary(&data).is_err(), "{format:?}");
    }
}

/// `allowCommands` is not in the oldest worlds: creative mode then decides.
#[test]
fn a_world_that_says_nothing_of_commands_allows_them_in_creative() {
    let allowed = |mode: i32, commands: Option<i8>| {
        let mut data = vec![("DataVersion", Nbt::Int(CURRENT_VERSION)), ("GameType", Nbt::Int(mode))];
        data.extend(commands.map(|on| ("allowCommands", Nbt::Byte(on))));
        Level::from_root(compound(&[("Data", compound(&data))])).unwrap().allow_commands
    };
    assert!(allowed(1, None) && !allowed(0, None));
    assert!(!allowed(1, Some(0)) && allowed(0, Some(1)));
}

/// A file read as far as the end of its content: a wrong checksum or bytes after it are nothing to
/// the game. The old code took the world for a damaged one.
#[test]
fn a_file_damaged_after_its_content_reads() {
    let world = folder("lenient");
    let data = [("version", Nbt::Int(19133)), ("DataVersion", Nbt::Int(CURRENT_VERSION)), ("LevelName", text("Mine"))];
    let good = write_level(&world, &data);
    let level = world.join("level.dat");
    let whole = nbtio::read_dat(&level).unwrap();
    let mut checksum = good.clone();
    let at = good.len() - 8;
    checksum[at] ^= 0xff;
    for (what, bytes) in [
        ("checksum", checksum),
        ("no checksum", good[..at].to_vec()),
        ("bytes after", [&good[..], b"added"].concat()),
    ] {
        std::fs::write(&level, bytes).unwrap();
        assert_eq!(nbtio::read_dat(&level).ok().as_ref(), Some(&whole), "{what}");
        assert_eq!(storage::read_level_summary(&world).unwrap().get("LevelName"), Some(&text("Mine")), "{what}");
    }
    for bytes in [&good[..good.len() / 2], &good[..5], b"", b"text"] {
        std::fs::write(&level, bytes).unwrap();
        assert!(nbtio::read_dat(&level).is_err() && storage::read_level_summary(&world).is_err());
    }
}

#[test]
fn the_percentage_is_logged_once_a_second() {
    let progress = Progress::default();
    progress.add_total(37);
    let start = Instant::now();
    let at = |ms: u64| progress.percent_to_log(start + Duration::from_millis(ms));
    // The first operation, then nothing until a second has gone by.
    progress.operations.done.store(1, Ordering::Relaxed);
    assert_eq!((at(0), at(1), at(999)), (Some(2), None, None));
    progress.operations.done.store(18, Ordering::Relaxed);
    assert_eq!((at(1000), at(1999), at(5000)), (Some(48), None, Some(48)));
    progress.operations.done.store(37, Ordering::Relaxed);
    assert_eq!(at(6000), Some(100));
}

/// A world opened without the screens has its files moved before its owner is looked for; when they
/// cannot be, it is refused and left as it was. The version is the one of the last file moves: the
/// outcome is the one our conversion allows.
#[test]
fn files_are_moved_before_a_world_opens_without_the_screens() {
    let world = world("unattended");
    let owner = |last: i32| Nbt::IntArray(vec![0, 0, 0, last]);
    let settings = compound(&[("difficulty", text("hard")), ("hardcore", Nbt::Byte(0)), ("locked", Nbt::Byte(0))]);
    let fields = |version: i32| {
        [
            ("version", Nbt::Int(19133)),
            ("DataVersion", Nbt::Int(version)),
            ("LevelName", text("w")),
            ("difficulty_settings", settings.clone()),
            ("singleplayer_uuid", owner(7)),
        ]
    };
    let old = write_level(&world, &fields(4898));
    let (uuid, upgraded) = crate::server::ready_to_open(&world);
    assert_eq!(uuid, Some(7));
    if rc_datafix::OLDEST_CONVERTIBLE > 4898 {
        assert!(upgraded.is_err_and(|e| e.to_string().contains("4898")));
        assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), old);
        assert!(world.join("level.dat_old").exists());
    } else {
        upgraded.expect("upgraded");
        assert_eq!(Level::read(&world).unwrap().data_version, CURRENT_VERSION);
        assert!(!world.join("level.dat_old").exists());
    }
    assert!(!world.join(WORK_FOLDER).exists());
    // Nothing to do on a world of today, whose lock stays free for the server.
    let current = write_level(&world, &fields(CURRENT_VERSION));
    let held = SessionLock::take(&world).unwrap();
    let (uuid, ready) = crate::server::ready_to_open(&world);
    assert!(uuid == Some(7) && ready.is_ok());
    assert_eq!(std::fs::read(world.join("level.dat")).unwrap(), current);
    held.release();
}

/// The folder a cut upgrade left beside the world, and none of the player's own.
#[test]
fn a_cut_upgrade_is_found_by_its_name() {
    let world = folder("beside").with_file_name("My.World");
    std::fs::create_dir_all(&world).unwrap();
    assert_eq!(cut_upgrade_of(&world), None);
    let beside = |name: &str| world.with_file_name(name);
    for name in ["My_World upgraded copy", "My_World upgraded (x)", "My_World OUTDATED", "Another upgraded"] {
        write_level(&beside(name), &[]);
    }
    // Without a level, no world.
    std::fs::create_dir(beside("My_World upgraded")).unwrap();
    assert_eq!(cut_upgrade_of(&world), None);
    write_level(&beside("My_World upgraded"), &[]);
    assert_eq!(cut_upgrade_of(&world).as_deref(), Some("My_World upgraded"));
    // The last one written, whichever number it got.
    write_level(&beside("My_World upgraded (1)"), &[]);
    let dated = |name: &str, day: u64| {
        let file = std::fs::File::options().write(true).open(beside(name).join("level.dat")).unwrap();
        file.set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(86_400 * day)).unwrap();
    };
    dated("My_World upgraded", 2);
    dated("My_World upgraded (1)", 3);
    assert_eq!(cut_upgrade_of(&world).as_deref(), Some("My_World upgraded (1)"));
    dated("My_World upgraded", 4);
    assert_eq!(cut_upgrade_of(&world).as_deref(), Some("My_World upgraded"));
    // Nor the folder itself.
    std::fs::remove_dir_all(&world).unwrap();
    assert_eq!(cut_upgrade_of(&beside("My_World upgraded")), None);
}

/// A world of the same name upgraded long ago does not stop an upgrade that had only begun: its
/// working folder still holds something, or there is none.
#[test]
fn an_upgrade_that_had_only_begun_starts_again() {
    const NO_RULE: &[FileRule] = &[];
    for begun in [true, false] {
        let world = world(&format!("begun-{begun}"));
        write_level(&world.with_file_name("My World upgraded"), &[]);
        if begun {
            std::fs::create_dir_all(world.join(WORK_FOLDER).join(NEW_WORLD)).unwrap();
        }
        let lock = SessionLock::take(&world).unwrap();
        upgrade_with(&world, lock, &Progress::default(), NO_RULE, 4903, has_hard_links).unwrap().release();
        let (data, version) = level_data(nbtio::read_dat(&world.join("level.dat")).unwrap());
        assert_eq!((version, data.get("gossip")), (CURRENT_VERSION, Some(&Nbt::Int(7))));
    }
}

/// No new world in a folder that lost its `level.dat` to a cut upgrade: nothing is written there.
#[test]
fn no_world_is_created_over_a_cut_upgrade() {
    let world = world("created");
    std::fs::create_dir(world.join(WORK_FOLDER)).unwrap();
    let level = std::fs::read(world.join("level.dat")).unwrap();
    std::fs::remove_file(world.join("level.dat")).unwrap();
    let new = crate::newworld::NewWorld::new("New");
    let data = std::sync::Arc::new(rc_data::VersionData::default());
    let error = crate::newworld::create_world(&world, &data, &new).unwrap_err();
    assert!(error.to_string().contains("interrupted"), "{error}");
    assert!(!world.join("level.dat").exists());
    std::fs::remove_dir(world.join(WORK_FOLDER)).unwrap();
    std::fs::write(world.join("level.dat"), level).unwrap();
    assert_untouched(&world);
}
