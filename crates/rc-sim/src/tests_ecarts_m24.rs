//! Saves and region files: streams of a server set to LZ4, damaged or misplaced chunks told to the
//! host, `level.dat` and the dimensions of an optimisation, damaged player file, dates of the
//! other season.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use rc_proto::nbt::Nbt;

use crate::chunk::DATA_VERSION;
use crate::nbtio;
use crate::region::{RegionFile, Unreadable, local_index};
use crate::storage::{self, Optimize};

fn scratch(tag: &str) -> PathBuf {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m24-{tag}-{}", std::process::id())));
    std::fs::create_dir_all(&dir).expect("folder");
    dir
}

fn bytes(hex: &str) -> Vec<u8> {
    let digit = |c: u8| (c as char).to_digit(16).expect("hexadecimal") as u8;
    hex.as_bytes().as_chunks::<2>().0.iter().map(|[a, b]| digit(*a) << 4 | digit(*b)).collect()
}

fn compound(fields: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.to_owned())
}

/// A region file whose chunks (local index, compression byte, stream, length written instead of the
/// true one) take one sector each.
pub(crate) fn raw_region(path: &Path, chunks: &[(usize, u8, &[u8], Option<u32>)]) {
    let mut file = vec![0u8; 8192];
    for (k, (index, kind, stream, length)) in chunks.iter().enumerate() {
        let slot = ((k as u32 + 2) << 8) | 1;
        file[index * 4..index * 4 + 4].copy_from_slice(&slot.to_be_bytes());
        let start = file.len();
        file.extend(length.unwrap_or(stream.len() as u32 + 1).to_be_bytes());
        file.push(*kind);
        file.extend(*stream);
        assert!(file.len() - start <= 4096, "one sector per chunk");
        file.resize(start + 4096, 0);
    }
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(path, file).expect("region file");
}

/// Keeps a file from being opened as long as the result lives, like a backup program at work on it.
pub(crate) struct Held {
    #[cfg(windows)]
    _file: std::fs::File,
    #[cfg(unix)]
    path: PathBuf,
}

/// `None` where nothing keeps us from opening it (superuser): the test says that it checks nothing.
pub(crate) fn hold(path: &Path) -> Option<Held> {
    #[cfg(windows)]
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        Held { _file: std::fs::OpenOptions::new().read(true).share_mode(0).open(path).expect("file to hold") }
    };
    #[cfg(unix)]
    let held = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).expect("file to hold");
        Held { path: path.to_owned() }
    };
    let held = std::fs::File::open(path).is_err().then_some(held);
    if held.is_none() {
        eprintln!("NOT CHECKED: this account opens every file, none can be held");
    }
    held
}

#[cfg(unix)]
impl Drop for Held {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o644));
    }
}

// Streams made by the library the game uses (its own compressor, not ours).
const LZ4_NBT: &str = "4c5a34426c6f636b160c0000000c0000008090560d0a00000300017600000007004c5a34426c6f636b16000000000000000000000000";
const LZ4_TEXT: &str = "4c5a34426c6f636b261b0000004e000000d534a0096f68656c6c6f200600167f2c2073746f6e650600005073746f6e654c5a34426c6f636b16000000000000000000000000";
const LZ4_TWO_BLOCKS: &str = "4c5a34426c6f636b201d0000004000000094a561046f68656c6c6f20060016f0022c2073746f6e652073746f6e652073746f4c5a34426c6f636b100e0000000e000000fe110b0a6e652073746f6e652073746f6e654c5a34426c6f636b10000000000000000000000000";
const LZ4_EMPTY: &str = "4c5a34426c6f636b16000000000000000000000000";
const TEXT: &str = "hello hello hello hello hello hello hello hello, stone stone stone stone stone";

/// The stream of two blocks, for other test files.
pub(crate) fn lz4_two_blocks() -> Vec<u8> {
    bytes(LZ4_TWO_BLOCKS)
}

/// The four shapes of a stream: a block kept as it is, a compressed one with its repeats, several
/// blocks, nothing.
#[test]
fn lz4_streams_of_the_game_are_read() {
    let read = |hex: &str| crate::lz4_blocks::decompress(&bytes(hex));
    assert_eq!(read(LZ4_NBT), Ok(vec![10, 0, 0, 3, 0, 1, b'v', 0, 0, 0, 7, 0]));
    assert_eq!(read(LZ4_TEXT), Ok(TEXT.as_bytes().to_vec()));
    assert_eq!(read(LZ4_TWO_BLOCKS), Ok(TEXT.as_bytes().to_vec()));
    assert_eq!(read(LZ4_EMPTY), Ok(Vec::new()));
    // Only the first of two streams put end to end, like the game.
    assert_eq!(read(&(LZ4_TEXT.to_owned() + LZ4_NBT)), Ok(TEXT.as_bytes().to_vec()));
}

/// A damaged stream is an error, never wrong bytes nor a crash: each byte of the stream changed in
/// turn, and the stream cut at each length.
#[test]
fn a_damaged_lz4_stream_is_refused() {
    let whole = bytes(LZ4_TEXT);
    for at in 0..whole.len() {
        let mut damaged = whole.clone();
        damaged[at] ^= 0x55;
        // The high bits of the checksum's last byte and the size class do not count.
        if let Ok(got) = crate::lz4_blocks::decompress(&damaged) {
            assert_eq!(got, TEXT.as_bytes(), "byte {at} changed");
        }
        let cut = crate::lz4_blocks::decompress(&whole[..at]);
        assert!(cut.is_err() || cut == Ok(TEXT.as_bytes().to_vec()), "cut at {at}: {cut:?}");
    }
    let mut wrong_sum = whole.clone();
    wrong_sum[17] ^= 1;
    assert_eq!(crate::lz4_blocks::decompress(&wrong_sum), Err("corrupted LZ4 stream"));
    assert_eq!(crate::lz4_blocks::decompress(&[]), Err("LZ4 stream ended prematurely"));
}

/// A world of a server set to `region-file-compression=lz4` opens: compression 4 read from the
/// region file by the opening of the world and by the optimisation, a wrong sum still refused.
#[test]
fn chunks_compressed_with_lz4_are_read() {
    let dir = scratch("lz4");
    let good = bytes(LZ4_NBT);
    let mut wrong = good.clone();
    wrong[17] ^= 1;
    let path = dir.join("region").join("r.0.0.mca");
    raw_region(&path, &[(0, 4, &good, None), (1, 4, &wrong, None)]);
    let want = compound(&[("v", Nbt::Int(7))]);
    let mut r = RegionFile::open(&path, false).expect("region");
    for plan in [crate::region::ReadPlan::OLD, crate::region::ReadPlan::from_switches()] {
        r.read_plan = plan;
        let root = r.read(0, 0, 0).expect("read").expect("there");
        assert_eq!(nbtio::parse_root(&root).expect("compound"), want);
        assert!(matches!(r.read(1, 1, 0), Err(Unreadable::Inflate(_))));
    }
    let data = rc_testdata::version_data().expect("version data missing");
    let mut dim = crate::world::Dimension::new(&dir, crate::dims::OVERWORLD, crate::dimension_height(&data, crate::dims::OVERWORLD));
    dim.dir = dir.clone();
    // Its position, left out, is written in.
    let want = compound(&[("v", Nbt::Int(7)), ("xPos", Nbt::Int(0)), ("zPos", Nbt::Int(0))]);
    assert_eq!(dim.load_raw("region", &[(0, 0)]), [((0, 0), Some(want))]);
}

fn dimension_folder(world: &Path, dimension: &str, folder: &str) -> PathBuf {
    crate::world::dimension_dir(world, dimension).join(folder)
}

/// A chunk with stored heights: "converted" by an optimisation that erases them.
fn chunk_with_heights() -> Vec<u8> {
    let root = compound(&[("DataVersion", Nbt::Int(DATA_VERSION)), ("Heightmaps", compound(&[]))]);
    nbtio::zlib(&nbtio::encode_root(&root))
}

/// The optimisation counts the chunks the game counts: one whose header is damaged is left out
/// and does not end its file, the chunk after it is optimised too.
#[test]
fn a_damaged_header_does_not_stop_an_optimised_file() {
    let good = chunk_with_heights();
    // In the order of the work: a column of the region after the other.
    let second_damaged: [(&str, u8, Option<u32>); 5] = [
        ("no length", 2, Some(0)),
        ("longer than its sector", 2, Some(4098)),
        ("unknown compression", 9, None),
        ("no compression", 0, None),
        ("external stream missing", 2 | 0x80, None),
    ];
    for (what, kind, length) in second_damaged {
        let world = scratch("optimize-header");
        let path = dimension_folder(&world, "minecraft:overworld", "region").join("r.0.0.mca");
        raw_region(&path, &[(0, 2, &good, None), (32, kind, &good, length), (64, 2, &good, None)]);
        let p = Optimize::default();
        storage::optimize(&world, true, &p);
        let counts = [&p.total, &p.converted, &p.skipped].map(|c| c.load(Ordering::Relaxed));
        assert_eq!(counts, [2, 2, 0], "{what}");
    }
    // The headers the game takes: an external stream that is there, the largest length.
    let world = scratch("optimize-external");
    let folder = dimension_folder(&world, "minecraft:overworld", "region");
    raw_region(&folder.join("r.-1.0.mca"), &[(31, 2 | 0x80, &[], None), (30, 3, &[], Some(4097)), (29, 127, &[], None)]);
    std::fs::write(folder.join("c.-1.0.mcc"), &good).expect("external stream");
    let r = RegionFile::open(&folder.join("r.-1.0.mca"), false).expect("region");
    let held: Vec<bool> = [31, 30, 29, 28].map(|i| r.holds_chunk(i, i as i32 - 32, 0)).to_vec();
    assert_eq!(held, [true, true, true, false]);
}

fn level(data: &[(&str, Nbt)]) -> Vec<u8> {
    nbtio::gzip(&nbtio::encode_root(&compound(&[("Data", compound(data)), ("Other", Nbt::Int(1))])))
}

fn data_of(world: &Path) -> Nbt {
    let root = storage::read_level(world, false).expect("level.dat");
    assert!(matches!(&root, Nbt::Compound(f) if f.len() == 1), "`Data` alone: {root:?}");
    root.get("Data").expect("Data").clone()
}

/// The generation settings of `world`: its overworld, and `others`.
fn write_settings(world: &Path, others: &str) {
    let flat = r#"{type: "minecraft:overworld", generator: {type: "minecraft:flat", settings: {}}}"#;
    let settings = crate::old_world_tests::snbt(&format!(
        r#"{{DataVersion: {DATA_VERSION}, data: {{seed: 1L, dimensions: {{"minecraft:overworld": {flat}{}}}}}}}"#,
        others.replace("FLAT", flat)
    ));
    let file = world.join("data").join("minecraft").join("world_gen_settings.dat");
    std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
    std::fs::write(&file, nbtio::gzip(&nbtio::encode_root(&settings))).expect("settings");
}

/// An optimised world has its `level.dat` brought to this version first: without it, the world
/// list went on asking to optimise it (and to back it up before playing) forever.
#[test]
fn an_optimisation_brings_level_dat_up_to_date() {
    let world = scratch("refresh");
    let old = level(&[
        ("DataVersion", Nbt::Int(4900)),
        ("Version", compound(&[("Id", Nbt::Int(4900)), ("Name", text("older"))])),
        ("LevelName", text("Mine")),
        ("LastPlayed", Nbt::Long(1)),
        ("Time", Nbt::Long(77)),
        ("ServerBrands", Nbt::List(vec![text("fabric")])),
        ("WasModded", Nbt::Byte(1)),
        ("CustomThing", Nbt::Int(3)),
    ]);
    std::fs::write(world.join("level.dat"), &old).expect("level.dat");
    write_settings(&world, "");
    let (name, p) = storage::refresh_level(&world, None, Default::default()).expect("brought up to date");
    assert_eq!(name, "Mine");
    assert_eq!(p.dims, ["minecraft:overworld", "minecraft:the_nether", "minecraft:the_end"]);
    let d = data_of(&world);
    assert_eq!(d.get("DataVersion"), Some(&Nbt::Int(DATA_VERSION)));
    assert_eq!(d.get("Version").and_then(|v| v.get("Id")), Some(&Nbt::Int(DATA_VERSION)));
    assert!(matches!(d.get("LastPlayed"), Some(Nbt::Long(ms)) if *ms > 1), "opened now, like the game");
    assert_eq!(d.get("Time"), Some(&Nbt::Long(77)));
    // No server ran: the brands stay as they were.
    assert_eq!(d.get("ServerBrands"), Some(&Nbt::List(vec![text("fabric")])));
    assert_eq!(d.get("WasModded"), Some(&Nbt::Byte(1)));
    assert_eq!(d.get("CustomThing"), None);
    assert_eq!(std::fs::read(world.join("level.dat_old")).expect("kept"), old);
}

/// What cannot be brought up to date is refused and left as it was: a world whose files are to be
/// moved first, one whose version cannot be converted, a damaged `level.dat` (its older copy is the
/// recovery screen's business).
#[test]
fn a_world_that_cannot_be_optimised_is_left_alone() {
    let world = scratch("refresh-refused");
    for version in [rc_datafix::LATEST_FILE_FIX - 1, nbtio::UNCONVERTED] {
        let old = level(&[("DataVersion", Nbt::Int(version)), ("LevelName", text("Old"))]);
        std::fs::write(world.join("level.dat"), &old).expect("level.dat");
        assert!(storage::refresh_level(&world, None, Default::default()).is_err(), "{version}");
        assert_eq!(std::fs::read(world.join("level.dat")).expect("level.dat"), old, "{version}");
        assert!(!world.join("level.dat_old").exists(), "{version}");
    }
    let good = level(&[("DataVersion", Nbt::Int(DATA_VERSION)), ("LevelName", text("Good"))]);
    std::fs::write(world.join("level.dat"), b"damaged").expect("level.dat");
    std::fs::write(world.join("level.dat_old"), &good).expect("level.dat_old");
    assert!(storage::refresh_level(&world, None, Default::default()).is_err());
    assert_eq!(std::fs::read(world.join("level.dat")).expect("level.dat"), b"damaged");
    assert_eq!(std::fs::read(world.join("level.dat_old")).expect("level.dat_old"), good);
}

/// The dimensions a world adds to the three of the game are optimised after them.
#[test]
fn every_dimension_of_the_world_is_optimised() {
    let world = scratch("optimize-dimensions");
    std::fs::write(world.join("level.dat"), level(&[("DataVersion", Nbt::Int(DATA_VERSION))])).expect("level.dat");
    write_settings(&world, r#", "t:void": FLAT"#);
    let good = chunk_with_heights();
    for dimension in ["minecraft:the_nether", "t:void"] {
        raw_region(&dimension_folder(&world, dimension, "region").join("r.0.0.mca"), &[(0, 2, &good, None)]);
    }
    let (_, p) = storage::refresh_level(&world, None, Default::default()).expect("brought up to date");
    assert_eq!(p.dims, ["minecraft:overworld", "minecraft:the_nether", "minecraft:the_end", "t:void"]);
    storage::optimize(&world, true, &p);
    assert_eq!(p.converted.load(Ordering::Relaxed), 2);
    assert_eq!([0, 1, 2, 3].map(|k| p.dim_progress(k)), [0.0, 0.5, 0.0, 0.5]);
    let path = dimension_folder(&world, "t:void", "region").join("r.0.0.mca");
    let root = RegionFile::open(&path, false).expect("region").read(0, 0, 0).expect("read").expect("there");
    assert_eq!(nbtio::parse_root(&root).expect("compound").get("Heightmaps"), None, "optimised");
}

/// The save writes the fields of `level.dat` the game knows, not whatever the file held besides.
#[test]
fn unknown_level_keys_are_dropped() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-level-keys");
    let before: Vec<String> = match p.s.level.root.get("Data") {
        Some(Nbt::Compound(f)) => f.iter().map(|(k, _)| k.clone()).collect(),
        other => panic!("Data: {other:?}"),
    };
    let root = &mut p.s.level.root;
    nbtio::set(root, "ModData", Nbt::Int(1));
    let d = nbtio::get_mut(root, "Data").expect("Data");
    nbtio::set(d, "CustomThing", Nbt::Int(3));
    nbtio::set(d, "Player", compound(&[("Health", Nbt::Float(3.0))]));
    nbtio::set(d, "removed_features", Nbt::List(Vec::new()));
    p.s.save(true);
    let d = data_of(&dir);
    for key in &before {
        assert!(d.get(key).is_some(), "{key} lost by the save");
    }
    for key in ["CustomThing", "Player", "removed_features"] {
        assert_eq!(d.get(key), None, "{key}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// The features a world lost stay listed: only an empty list goes.
#[test]
fn removed_features_are_kept() {
    let lost = Nbt::List(vec![text("minecraft:winter_drop")]);
    let mut root = compound(&[("Data", compound(&[("removed_features", lost.clone())]))]);
    crate::save::refresh_level_root(&mut root, None);
    assert_eq!(root.get("Data").and_then(|d| d.get("removed_features")), Some(&lost));
}

/// A player file that cannot be read is kept under another name before its older copy is used:
/// the next save would otherwise have replaced both.
#[test]
fn a_damaged_player_file_is_kept_aside() {
    let world = scratch("player");
    let dir = world.join("players").join("data");
    std::fs::create_dir_all(&dir).expect("folder");
    let uuid = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef_u128;
    let name = nbtio::uuid_text(uuid);
    let older = compound(&[("DataVersion", Nbt::Int(DATA_VERSION)), ("XpLevel", Nbt::Int(12))]);
    std::fs::write(dir.join(format!("{name}.dat_old")), nbtio::gzip(&nbtio::encode_root(&older))).expect("older copy");
    // Without a file, nothing to keep.
    assert_eq!(crate::player::PlayerData::read(&world, uuid).expect("player read").xp_level, 12);
    assert_eq!(std::fs::read_dir(&dir).expect("folder").count(), 1);
    std::fs::write(dir.join(format!("{name}.dat")), [7, 7, 7]).expect("damaged file");
    assert_eq!(crate::player::PlayerData::read(&world, uuid).expect("player read").xp_level, 12, "the older copy is used");
    let mut names: Vec<String> =
        std::fs::read_dir(&dir).expect("folder").map(|e| e.expect("entry").file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let kept = names.iter().find(|n| n.contains("_corrupted_")).expect("kept aside").clone();
    let date = kept.strip_prefix(&format!("{name}_corrupted_")).and_then(|r| r.strip_suffix(".dat")).expect("name");
    let shape: String = date.chars().map(|c| if c.is_ascii_digit() { '9' } else { c }).collect();
    assert_eq!(shape, "9999-99-99_99-99-99");
    assert_eq!(std::fs::read(dir.join(&kept)).expect("kept"), [7, 7, 7]);
    assert_eq!(names.len(), 3, "{names:?}");
}

/// Upper and lower case follow the file system: two worlds differing by their case alone live side
/// by side on Linux, the second one does not get a number.
#[cfg(target_os = "linux")]
#[test]
fn folder_names_follow_the_case_of_the_file_system() {
    let dir = scratch("case");
    std::fs::create_dir_all(dir.join("world")).expect("folder");
    assert_eq!(storage::find_available_name(&dir, "World", ""), "World");
    assert_eq!(storage::find_available_name(&dir, "world", ""), "world (1)");
    std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("Linked")).expect("link");
    assert_eq!(storage::find_available_name(&dir, "Linked", ""), "Linked (1)");
}

/// Free space of a volume that surely has some.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn the_free_space_is_known_on_linux() {
    let free = storage::usable_space(Path::new("/"));
    assert!(free > 0 && free < u64::MAX, "{free}");
}

/// Offset of a zone an hour ahead of UTC, two in summer (the European rule of 2026).
fn central_europe(ms: i64) -> i64 {
    if (1_774_746_000_000..1_792_890_000_000).contains(&ms) { 7200 } else { 3600 }
}

/// A date is shown with the offset it had: a world played in July keeps its hour in December, and
/// the dates of the advancements are read back as they were written.
#[test]
fn dates_of_the_other_season_keep_their_hour() {
    storage::TEST_ZONE.set(Some(central_europe));
    let at = |month: u32| (storage::days_from_civil(2026, month, 14) * 86_400 + 10 * 3600) * 1000;
    let (winter, summer) = (at(1), at(7));
    assert_eq!(storage::local_datetime(winter), (2026, 1, 14, 11, 0, 0));
    assert_eq!(storage::local_datetime(summer), (2026, 7, 14, 12, 0, 0));
    assert_eq!(crate::progress::format_date(winter), "2026-01-14 11:00:00 +0100");
    assert_eq!(crate::progress::format_date(summer), "2026-07-14 12:00:00 +0200");
    for ms in [winter, summer] {
        assert_eq!(crate::progress::parse_date(&crate::progress::format_date(ms)), Some(ms));
    }
    storage::TEST_ZONE.set(None);
}

/// Far from the spawn: no chunk of this region file is there otherwise.
const FAR: (i32, i32) = (320, 0);

fn failures(p: &mut crate::blocks::probe::Probe) -> Vec<(bool, String, &'static str, (i32, i32))> {
    p.s.report_storage_failures();
    p.s.alerts.take_failures().into_iter().map(|f| (f.load, f.dimension, f.storage, f.chunk)).collect()
}

fn stone() -> crate::player::Stack {
    crate::player::Stack { id: "minecraft:stone".into(), count: 1, components: None }
}

fn far_region(dir: &Path, folder: &str) -> PathBuf {
    dimension_folder(dir, "minecraft:overworld", folder).join("r.10.0.mca")
}

/// Chunks that cannot be written (a folder in the place of the region file): the host is told, at
/// a save under way as at the closing one, once the world is left.
#[test]
fn a_failed_chunk_write_tells_the_host() {
    crate::save::TEST_WRITER_NO_THREAD.set(true);
    let (mut p, dir) = crate::tests_g3f13::open("m24-write-failure");
    std::fs::create_dir_all(far_region(&dir, "entities")).expect("folder");
    let stone = stone();
    let at = [f64::from(FAR.0 * 16) + 0.5, 64.0, 0.5];
    p.s.spawn_item(at, [0.0; 3], stone, 0);
    assert!(failures(&mut p).is_empty());
    p.s.save(false);
    let told = (false, "minecraft:overworld".to_owned(), "entities", FAR);
    assert_eq!(failures(&mut p), [told]);
    assert!(failures(&mut p).is_empty(), "told once");
    p.s.save(true);
    let last = p.s.alerts.take_failures();
    assert_eq!(last.len(), 1, "the closing save tells before the server is gone");
    assert_eq!(Some(last[0].level.as_str()), dir.file_name().and_then(|n| n.to_str()));
    assert!(!last[0].error.is_empty());
    crate::save::TEST_WRITER_NO_THREAD.set(false);
    crate::tests_g3f13::finish(p, dir);
}

/// A chunk whose stream is damaged: the host is told for each folder, and the entities that could
/// not be read are not written over by the next save, even when something of this session lies there.
/// An unknown compression, which the game takes as absent, is not reported, but its entities are kept
/// all the same: they may be sound.
#[test]
fn an_unreadable_chunk_tells_the_host() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-read-failure");
    let next = (FAR.0 + 1, FAR.1);
    let (i, j) = (local_index(FAR.0, FAR.1), local_index(next.0, next.1));
    for folder in ["region", "entities", "poi"] {
        raw_region(&far_region(&dir, folder), &[(i, 2, b"not a stream", None), (j, 9, b"unknown", None)]);
    }
    let before = std::fs::read(far_region(&dir, "entities")).expect("entities");
    p.s.load_now(&[FAR, next]);
    let mut told = failures(&mut p);
    told.sort();
    let told_for = |storage| (true, "minecraft:overworld".to_owned(), storage, FAR);
    assert_eq!(told, ["chunk", "entities", "poi"].map(told_for));
    for chunk in [FAR, next] {
        p.s.spawn_item([f64::from(chunk.0 * 16) + 0.5, 64.0, 0.5], [0.0; 3], stone(), 0);
    }
    p.s.save(true);
    assert!(std::fs::read(far_region(&dir, "entities")).expect("entities") == before, "entity file written over");
    crate::tests_g3f13::finish(p, dir);
}

/// An entity chunk cut short or whose external stream is gone holds nothing any more: it is saved anew
/// with what lies there. All that came to live there was lost each time the world was opened.
#[test]
fn an_entity_chunk_with_nothing_left_is_saved_again() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-entities-anew");
    let lost = [(FAR, 2, &b"cut"[..], Some(9000)), ((FAR.0 + 1, FAR.1), 0x82, &b""[..], None)];
    let chunks = lost.map(|((x, z), kind, stream, length)| (local_index(x, z), kind, stream, length));
    raw_region(&far_region(&dir, "entities"), &chunks);
    let places = lost.map(|(at, ..)| at);
    let why = p.s.dim.read_raw("entities", &places).into_iter().map(|(_, read)| read.err());
    assert_eq!(why.collect::<Vec<_>>(), [Some(Unreadable::Truncated), Some(Unreadable::NoExternal)]);
    p.s.load_now(&places);
    assert_eq!(failures(&mut p), [], "only logged");
    for (x, z) in places {
        p.s.spawn_item([f64::from(x * 16) + 0.5, 64.0, f64::from(z * 16) + 0.5], [0.0; 3], stone(), 0);
    }
    p.s.save(true);
    for (at, nbt) in p.s.dim.load_raw("entities", &places) {
        let nbt = nbt.unwrap_or_else(|| panic!("entities of {at:?} not saved"));
        let items = nbtio::list(nbt.get("Entities")).iter().map(|e| e.get("Item").and_then(|i| i.get("id")));
        assert_eq!(items.collect::<Vec<_>>(), [Some(&text("minecraft:stone"))], "{at:?}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// A damaged chunk gets new terrain, as if it had never been saved, and the next save writes it over
/// the damage: it was a hole in the world. What may be sound keeps its bytes: unknown compression,
/// version too old to convert, newer version not readable here (a disk failure:
/// `a_region_file_that_does_not_open_is_not_made_again`).
#[test]
fn a_damaged_chunk_is_generated_again() {
    crate::save::TEST_WRITER_NO_THREAD.set(true);
    let (mut p, dir) = crate::tests_g3f13::open("m24-made-again");
    let east = |n: i32| (FAR.0 + n, FAR.1);
    // Out of reach of the generation of the damaged ones.
    let (cut, unknown, newer, old) = (east(1), east(12), east(18), east(24));
    let slot = |(x, z): (i32, i32)| local_index(x, z);
    // Sections in a form that is not ours.
    let version = |(x, z): (i32, i32), version| {
        let section = compound(&[("Y", Nbt::Int(0)), ("block_states", compound(&[("runs", Nbt::Int(1))]))]);
        let fields = [
            ("DataVersion", Nbt::Int(version)),
            ("xPos", Nbt::Int(x)),
            ("zPos", Nbt::Int(z)),
            ("status", text("minecraft:full")),
            ("sections", Nbt::List(vec![section])),
        ];
        nbtio::zlib(&nbtio::encode_root(&compound(&fields)))
    };
    let (newer_stream, old_stream) = (version(newer, DATA_VERSION + 1), version(old, nbtio::UNCONVERTED));
    let chunks = [
        (slot(FAR), 2, &b"not a stream"[..], None),
        (slot(cut), 2, b"cut", Some(9000)),
        (slot(unknown), 9, b"unknown", None),
        (slot(newer), 2, &newer_stream, None),
        (slot(old), 2, &old_stream, None),
    ];
    raw_region(&far_region(&dir, "region"), &chunks);
    let bytes = |at: (i32, i32)| {
        let file = std::fs::read(far_region(&dir, "region")).expect("region file");
        let word = u32::from_be_bytes(file[slot(at) * 4..slot(at) * 4 + 4].try_into().expect("slot"));
        file[(word >> 8) as usize * 4096..][..4096].to_vec()
    };
    let kept = [unknown, newer, old];
    let before = kept.map(bytes);
    p.s.load_now(&[FAR, cut, unknown, newer, old]);
    let told = [FAR, newer].map(|at| (true, "minecraft:overworld".to_owned(), "chunk", at));
    assert_eq!(failures(&mut p), told, "the chunk cut short is taken as absent, not told");
    let loaded = |at| p.s.chunks.get(&at).is_some_and(Option::is_some);
    assert!(loaded(FAR) && loaded(cut), "damaged chunk left as a hole");
    assert!(!kept.into_iter().any(loaded), "chunk made over one that may be sound");
    p.s.save(true);
    let read = |at| p.s.dim.load_one(at, &p.s.data, &p.s.states);
    assert!(matches!(read(FAR), crate::world::Load::Loaded(_)), "the new terrain is saved");
    assert!(matches!(read(cut), crate::world::Load::Loaded(_)), "the new terrain is saved");
    assert!(kept.map(bytes) == before, "bytes of a chunk that may be sound changed");
    crate::tests_g3f13::finish(p, dir);
}

/// A chunk saved by hand with a stone section: the generation keeps it whole unless `damage` spoils it.
fn saved_chunk(at: (i32, i32), damage: impl FnOnce(&mut Vec<(String, Nbt)>)) -> Vec<u8> {
    nbtio::zlib(&nbtio::encode_root(&chunk_root(at, damage)))
}

fn chunk_root(at: (i32, i32), damage: impl FnOnce(&mut Vec<(String, Nbt)>)) -> Nbt {
    let stone = compound(&[("palette", Nbt::List(vec![text("minecraft:stone")]))]);
    let Nbt::Compound(mut section) = compound(&[("Y", Nbt::Byte(0)), ("block_states", stone)]) else { unreachable!() };
    damage(&mut section);
    compound(&[
        ("DataVersion", Nbt::Int(DATA_VERSION)),
        ("xPos", Nbt::Int(at.0)),
        ("zPos", Nbt::Int(at.1)),
        ("status", text("minecraft:full")),
        ("sections", Nbt::List(vec![Nbt::Compound(section)])),
    ])
}

/// Damaged chunks the generation meets first, next to the chunk the server asks for and farther than
/// it loads: the host is told of each, once, whichever reads it again. New terrain was made and written
/// over them without a word.
#[test]
fn damage_met_by_the_generation_alone_is_told() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-generation-first");
    let east = |n: i32| (FAR.0 + n, FAR.1);
    let (stream, nbt, section, light, sound) = (east(0), east(6), east(12), east(18), east(24));
    let set = |key: &'static str, v: Nbt| move |s: &mut Vec<(String, Nbt)>| s.push((key.into(), v));
    let not_nbt = nbtio::zlib(b"not a compound");
    let two = compound(&[("palette", Nbt::List(vec![text("minecraft:stone"), text("minecraft:dirt")]))]);
    let bad_section = saved_chunk(section, |s| s[1].1 = two);
    let bad_light = saved_chunk(light, set("SkyLight", Nbt::ByteArray(vec![0; 10])));
    let whole = saved_chunk(sound, |_| ());
    let chunks = [
        (local_index(stream.0, stream.1), 2, &b"not a stream"[..], None),
        (local_index(nbt.0, nbt.1), 2, &not_nbt, None),
        (local_index(section.0, section.1), 2, &bad_section, None),
        (local_index(light.0, light.1), 2, &bad_light, None),
        (local_index(sound.0, sound.1), 2, &whole, None),
    ];
    raw_region(&far_region(&dir, "region"), &chunks);
    let damaged = [stream, nbt, section, light];
    let west = |(x, z): (i32, i32)| (x - 1, z);
    let asked: Vec<(i32, i32)> = damaged.into_iter().chain([sound]).map(west).collect();
    p.s.load_now(&asked);
    assert!(asked.iter().all(|at| p.s.chunks.get(at).is_some_and(Option::is_some)), "chunks next to them not made");
    assert!(!damaged.iter().any(|at| p.s.chunks.contains_key(at)), "read by the server: nothing is shown here");
    let mut told = failures(&mut p);
    told.sort();
    assert_eq!(told, damaged.map(|at| (true, "minecraft:overworld".to_owned(), "chunk", at)));
    // The server reads them in turn, before anything was saved over them.
    p.s.load_now(&damaged);
    assert_eq!(failures(&mut p), []);
    crate::tests_g3f13::finish(p, dir);
}

/// The same with a chunk the disk does not give: the generation reads it at each request around it, the
/// host is told the first time. And the other way round, when the server was the first to read it.
#[test]
fn a_disk_failure_met_by_the_generation_is_told_once() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-generation-held");
    let other = (FAR.0 + 12, FAR.1);
    let path = far_region(&dir, "region");
    raw_region(&path, &[FAR, other].map(|(x, z)| (local_index(x, z), 0x82, &b""[..], None)));
    let held = [FAR, other].map(|(x, z)| {
        let stream = path.with_file_name(format!("c.{x}.{z}.mcc"));
        std::fs::write(&stream, b"sound").expect("stream");
        hold(&stream)
    });
    if held.iter().all(Option::is_some) {
        let told_for = |at| (true, "minecraft:overworld".to_owned(), "chunk", at);
        let beside = |(x, z): (i32, i32), dz| (x - 1, z + dz);
        p.s.load_now(&[beside(FAR, 0)]);
        assert_eq!(failures(&mut p), [told_for(FAR)]);
        p.s.load_now(&[beside(FAR, 1)]);
        assert!(p.s.unread.refused.contains(&beside(FAR, 1)), "the generation did not reach it");
        p.s.load_now(&[FAR]);
        assert_eq!(failures(&mut p), [], "told twice");
        p.s.load_now(&[other]);
        p.s.load_now(&[beside(other, 0)]);
        assert!(p.s.unread.refused.contains(&beside(other, 0)), "the generation did not reach it");
        assert_eq!(failures(&mut p), [told_for(other)]);
    }
    drop(held);
    crate::tests_g3f13::finish(p, dir);
}

/// Oddities the game reads without a word are not damage, or the player's terrain would be made again:
/// a section without its height (0), a light layer or biomes of another type (left out), an entry that is
/// not a section. For the server as for the generation.
#[test]
fn odd_sections_the_game_reads_are_kept() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-odd-sections");
    let odd = saved_chunk(FAR, |s| {
        s.remove(0);
        s.push(("SkyLight".into(), Nbt::Int(3)));
        s.push(("biomes".into(), Nbt::Int(3)));
    });
    raw_region(&far_region(&dir, "region"), &[(local_index(FAR.0, FAR.1), 2, &odd, None)]);
    p.s.load_now(&[(FAR.0 - 1, FAR.1)]);
    p.s.load_now(&[FAR]);
    assert_eq!(failures(&mut p), []);
    let at = [FAR.0 * 16 + 3, 5, 5];
    let stone = p.s.states.state_of(&p.s.data, &text("minecraft:stone")).expect("stone");
    assert_eq!(p.s.state_at(at), Some(stone), "new terrain made over the saved one");
    crate::tests_g3f13::finish(p, dir);
}

/// A position left out, or that is not a number, is 0: where that is the right place, the chunk is read
/// without a word, by the generation as by the server. New terrain was made and saved over it.
#[test]
fn a_position_left_out_where_it_is_zero_is_not_damage() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-no-position");
    let (no_x, no_z, text_z) = ((0, 320), FAR, (FAR.0 + 12, FAR.1));
    let stream = |at, field: &str, instead: Option<Nbt>| {
        let Nbt::Compound(mut fields) = chunk_root(at, |_| ()) else { unreachable!() };
        fields.retain(|(key, _)| key != field);
        fields.extend(instead.map(|v| (field.to_owned(), v)));
        nbtio::zlib(&nbtio::encode_root(&Nbt::Compound(fields)))
    };
    let slot = |(x, z): (i32, i32)| local_index(x, z);
    let [a, b, c] = [stream(no_x, "xPos", None), stream(no_z, "zPos", None), stream(text_z, "zPos", Some(text("0")))];
    let south = far_region(&dir, "region").with_file_name("r.0.10.mca");
    raw_region(&south, &[(slot(no_x), 2, &a, None)]);
    raw_region(&far_region(&dir, "region"), &[(slot(no_z), 2, &b, None), (slot(text_z), 2, &c, None)]);
    let all = [no_x, no_z, text_z];
    p.s.load_now(&all.map(|(x, z)| (x - 1, z)));
    p.s.load_now(&all);
    assert_eq!(failures(&mut p), []);
    let stone = p.s.states.state_of(&p.s.data, &text("minecraft:stone")).expect("stone");
    for (x, z) in all {
        assert_eq!(p.s.state_at([x * 16 + 3, 5, z * 16 + 5]), Some(stone), "new terrain made over ({x}, {z})");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// A region file that is there but does not open (held by a backup program, too many files open): the
/// host is told, nothing is generated in its place, and it is as it was once the world is left. It
/// was taken as absent, new terrain made and saved over the player's.
#[test]
fn a_region_file_that_does_not_open_is_not_made_again() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-held");
    for folder in ["region", "entities"] {
        raw_region(&far_region(&dir, folder), &[(local_index(FAR.0, FAR.1), 9, b"sound", None)]);
    }
    let read = |folder| std::fs::read(far_region(&dir, folder)).expect("region file");
    let before = ["region", "entities"].map(read);
    let held = ["region", "entities"].map(|folder| hold(&far_region(&dir, folder)));
    if held.iter().all(Option::is_some) {
        p.s.load_now(&[FAR]);
        let mut told = failures(&mut p);
        told.sort();
        assert_eq!(told, ["chunk", "entities"].map(|storage| (true, "minecraft:overworld".to_owned(), storage, FAR)));
        let stone = stone();
        p.s.spawn_item([f64::from(FAR.0 * 16) + 0.5, 64.0, 0.5], [0.0; 3], stone, 0);
    }
    drop(held);
    assert!(p.s.chunks.get(&FAR).is_none_or(Option::is_none), "new terrain made over a file that may be sound");
    p.s.save(true);
    assert!(["region", "entities"].map(read) == before, "region files written over");
    crate::tests_g3f13::finish(p, dir);
}

fn turn_at(p: &mut crate::blocks::probe::Probe, tick: u64) {
    p.s.turn_without_sleep = true;
    p.s.tick = tick - 1;
    let now = std::time::Instant::now();
    assert!(p.s.run_turn(&mut crate::tickrate::Schedule::new(now), &mut now.clone()));
    assert_eq!(p.s.tick, tick);
}

/// Waits for the attempt under way: what it gave is adopted by the next turn.
fn attempt_done(p: &crate::blocks::probe::Probe) {
    while p.s.rereading.as_ref().is_some_and(|a| !a.finished()) {
        std::thread::yield_now();
    }
}

/// Attempts started over `ticks`, each over before the next tick.
fn attempts(p: &mut crate::blocks::probe::Probe, ticks: impl Iterator<Item = u64>) -> usize {
    let mut started = 0;
    for tick in ticks {
        p.s.tick = tick;
        p.s.read_failed_chunks_again();
        started += usize::from(p.s.rereading.is_some());
        attempt_done(p);
    }
    started
}

/// What reading again costs. The entity file of a whole region is held, its blocks are sound: the
/// server thread reads nothing, the block file is not even opened, the attempts are farther and
/// farther apart; once the file is free, its chunks come back a few per tick. All three folders were
/// read and decoded on the server thread every five seconds, for as long as the world was open.
#[test]
fn reading_again_costs_the_failed_folder_alone_away_from_the_server_thread() {
    use crate::unread_chunks::{BATCH, FIRST_WAIT, LONGEST_WAIT};
    let (mut p, dir) = crate::tests_g3f13::open("m24-held-cost");
    let area: Vec<(i32, i32)> = (0..8).flat_map(|x| (0..16).map(move |z| (FAR.0 + x, z))).collect();
    for folder in ["region", "entities"] {
        // Known at once to be out of reach: nothing is generated.
        let unknown: Vec<_> = area.iter().map(|&(x, z)| (local_index(x, z), 9, &b"unknown"[..], None)).collect();
        raw_region(&far_region(&dir, folder), &unknown);
    }
    let Some(held) = hold(&far_region(&dir, "entities")) else { return crate::tests_g3f13::finish(p, dir) };
    p.s.load_now(&area);
    assert!(p.s.unread.chunks.is_empty() && p.s.unread.entities.len() == area.len());
    p.s.dim.close_region_files();
    let _ = p.s.dim.region_files.take_threads();
    let start = p.s.tick;
    // 100, 200, 400… ticks apart, then the longest wait; each answer is adopted one tick later.
    assert_eq!(attempts(&mut p, start..start + FIRST_WAIT), 0);
    assert_eq!(attempts(&mut p, start + FIRST_WAIT..start + 10 * LONGEST_WAIT), 14);
    assert_eq!(p.s.unread.entities.len(), area.len());
    assert_eq!(p.s.dim.region_files.open_count(), 0, "the block file was opened");
    drop(held);
    let mut left = area.len();
    let again = p.s.tick + LONGEST_WAIT;
    for tick in again..again + 10 {
        attempts(&mut p, tick..=tick);
        let now = p.s.unread.entities.len();
        assert!(left - now <= BATCH, "{} chunks adopted in one tick", left - now);
        left = now;
    }
    assert_eq!(left, 0);
    assert_eq!(p.s.dim.region_files.open_count(), 1, "the entity file alone");
    let readers: Vec<String> = p.s.dim.region_files.take_threads().into_iter().collect();
    assert_eq!(readers, ["solo-reread"]);
    assert!(p.s.rereading.is_none() && attempts(&mut p, again + 10..again + 1000) == 0, "read for nothing");
    crate::tests_g3f13::finish(p, dir);
}

/// The other way round: the block file alone is held, the entities already read are not read again.
#[test]
fn held_blocks_are_read_again_without_their_entities() {
    use crate::unread_chunks::FIRST_WAIT;
    let (mut p, dir) = crate::tests_g3f13::open("m24-held-blocks");
    for folder in ["region", "entities"] {
        raw_region(&far_region(&dir, folder), &[(local_index(FAR.0, FAR.1), 9, b"unknown", None)]);
    }
    let Some(held) = hold(&far_region(&dir, "region")) else { return crate::tests_g3f13::finish(p, dir) };
    p.s.load_now(&[FAR]);
    assert!(p.s.unread.chunks.contains(&FAR) && p.s.unread.entities.is_empty());
    p.s.dim.close_region_files();
    let first = p.s.tick + FIRST_WAIT;
    assert_eq!(attempts(&mut p, first..=first + 5), 1);
    assert_eq!(p.s.dim.region_files.open_count(), 0, "the entity file was opened");
    drop(held);
    assert_eq!(attempts(&mut p, first + 3 * FIRST_WAIT..=first + 3 * FIRST_WAIT + 5), 1);
    assert_eq!(p.s.dim.region_files.open_count(), 1, "the block file alone");
    assert!(p.s.unread.chunks.is_empty());
    crate::tests_g3f13::finish(p, dir);
}

/// One chunk the disk never gives (its external stream is held) does not keep those after it away:
/// the next attempt starts after it, and the wait grows again only once it is alone. A region file put
/// back in the place of the one first opened is the one read.
#[test]
fn one_chunk_never_given_does_not_hold_the_others_back() {
    use crate::unread_chunks::FIRST_WAIT;
    let (mut p, dir) = crate::tests_g3f13::open("m24-held-stream");
    let next = (FAR.0 + 1, FAR.1);
    let slot = |(x, z): (i32, i32), kind| (local_index(x, z), kind, &b"unknown"[..], None);
    let path = far_region(&dir, "entities");
    raw_region(&path, &[slot(FAR, 0x82), slot(next, 0x82)]);
    let stream = |(x, z): (i32, i32)| path.with_file_name(format!("c.{x}.{z}.mcc"));
    [FAR, next].iter().for_each(|&c| std::fs::write(stream(c), b"not a stream").expect("stream"));
    let (Some(first), Some(second)) = (hold(&stream(FAR)), hold(&stream(next))) else {
        return crate::tests_g3f13::finish(p, dir);
    };
    p.s.load_now(&[FAR, next]);
    let unread = |p: &crate::blocks::probe::Probe| [FAR, next].map(|c| p.s.unread.entities.contains(&c));
    assert_eq!(unread(&p), [true, true]);
    drop(second);
    let start = p.s.tick + FIRST_WAIT;
    assert_eq!(attempts(&mut p, start..=start + 1), 1);
    assert_eq!(unread(&p), [true, true], "the attempt went on past a failure");
    let start = start + 1 + 2 * FIRST_WAIT;
    assert_eq!(attempts(&mut p, start..=start + 1), 1);
    assert_eq!(unread(&p), [true, false]);
    // Something came: a short wait again. The file is another one by then.
    let other = path.with_extension("new");
    raw_region(&other, &[slot(FAR, 9)]);
    std::fs::rename(&other, &path).expect("region file put back");
    let start = start + 1 + FIRST_WAIT;
    assert_eq!(attempts(&mut p, start..=start + 1), 1);
    assert_eq!(unread(&p), [false, false], "the file first opened was read");
    drop(first);
    crate::tests_g3f13::finish(p, dir);
}

/// Chunks sent to the client since the last call.
fn chunks_sent(p: &mut crate::blocks::probe::Probe) -> Vec<(i32, i32)> {
    let of = |e| if let rc_client::Event::Chunk(c) = e { Some((c.x, c.z)) } else { None };
    p.take_events().into_iter().filter_map(of).collect()
}

/// Region files held for a moment while the player looks at their chunks: a hole, told once, then the
/// chunk and its entities come back on the player's screen without the world being left, the chunks
/// refused for being next to it are made, and its entities are saved again with what came there in
/// the meantime. The hole stayed until the world was opened again, and so did the ban on saving.
#[test]
fn chunks_the_disk_failed_to_give_come_back() {
    use crate::unread_chunks::FIRST_WAIT;
    let (mut p, dir) = crate::tests_g3f13::open("m24-held-then-freed");
    let mut saved = p.s.chunks.get(&(0, 0)).and_then(Option::as_deref).expect("chunk of the spawn").clone();
    (saved.x, saved.z) = FAR;
    let x = f64::from(FAR.0 * 16);
    let chest = [("id", text("minecraft:chest")), ("x", Nbt::Int(FAR.0 * 16 + 5)), ("y", Nbt::Int(-60)), ("z", Nbt::Int(7))];
    saved.block_entities = vec![compound(&chest)];
    let mut root = saved.encode(&p.s.data, &p.s.states, p.s.dim.height, p.s.time).expect("encoded");
    nbtio::set(&mut root, "xPos", Nbt::Int(FAR.0));
    nbtio::set(&mut root, "zPos", Nbt::Int(FAR.1));
    let entity = |id: &str, more: (&str, Nbt)| {
        let pos = [x + 0.5, -60.0, 0.5].map(Nbt::Double).to_vec();
        compound(&[("id", text(id)), ("Pos", Nbt::List(pos)), more])
    };
    let diamond = compound(&[("id", text("minecraft:diamond")), ("count", Nbt::Int(1))]);
    let display = |tag: &str| entity("minecraft:text_display", ("Tags", Nbt::List(vec![text(tag)])));
    let cow = entity("minecraft:cow", ("PersistenceRequired", Nbt::Byte(1)));
    let entities = compound(&[
        ("DataVersion", Nbt::Int(DATA_VERSION)),
        ("Position", Nbt::IntArray(vec![FAR.0, FAR.1])),
        ("Entities", Nbt::List(vec![entity("minecraft:item", ("Item", diamond)), display("old"), cow])),
    ]);
    for (folder, root) in [("region", &root), ("entities", &entities)] {
        let path = far_region(&dir, folder);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        let mut r = RegionFile::open_or_create(&path).expect("region");
        r.write(local_index(FAR.0, FAR.1), FAR.0, FAR.1, &nbtio::encode_root(root)).expect("written");
        r.close().expect("closed");
    }
    let before = std::fs::read(far_region(&dir, "entities")).expect("entities");
    let held = ["region", "entities"].map(|folder| hold(&far_region(&dir, folder)));
    if held.iter().any(Option::is_none) {
        return crate::tests_g3f13::finish(p, dir);
    }
    // Not saved, and next to the held file.
    let refused = (FAR.0 - 1, FAR.1);
    let there = |p: &crate::blocks::probe::Probe, at| p.s.chunks.get(&at).is_some_and(Option::is_some);
    p.s.pos = [x + 8.0, -60.0, 14.0];
    p.s.view = 2;
    p.s.update_tracking();
    let asked = p.s.queue.clone();
    assert!(asked.contains(&FAR) && asked.contains(&refused));
    p.s.load_now(&asked);
    p.s.send_chunks();
    let sent = chunks_sent(&mut p);
    assert!(!sent.is_empty() && !sent.contains(&FAR) && !sent.contains(&refused), "{sent:?}");
    let told = failures(&mut p);
    for storage in ["chunk", "entities"] {
        let far = (true, "minecraft:overworld".to_owned(), storage, FAR);
        assert_eq!(told.iter().filter(|f| **f == far).count(), 1, "{storage}: {told:?}");
    }
    // What comes there in the meantime.
    p.s.spawn_item([x + 0.5, -60.0, 0.5], [0.0; 3], stone(), 0);
    p.s.entities.entry(FAR).or_default().push((1_000_000, display("new")));
    // Read again while the files are still held: nothing changes and nothing more is told.
    for tick in [FIRST_WAIT + 1, FIRST_WAIT + 2, FIRST_WAIT + 3] {
        turn_at(&mut p, tick);
        attempt_done(&p);
    }
    p.s.load_now(&asked);
    assert!(!there(&p, FAR) && !there(&p, refused));
    // The turn loads a little farther than the view: told for the first time there.
    assert!(failures(&mut p).iter().all(|(.., chunk)| !asked.contains(chunk)), "told twice");
    p.s.save(false);
    drop(held);
    // Between two attempts, no read.
    turn_at(&mut p, 2 * FIRST_WAIT);
    assert!(p.s.rereading.is_none() && !there(&p, FAR), "read at every tick");
    assert!(std::fs::read(far_region(&dir, "entities")).expect("entities") == before, "entity file written over");
    let _ = p.take_events();
    // Blocks and entities, each an attempt; then the chunks refused next to them.
    for tick in 0..6 {
        turn_at(&mut p, 4 * FIRST_WAIT + tick);
        attempt_done(&p);
    }
    let c = p.s.chunks.get(&FAR).and_then(Option::as_deref).expect("the chunk is back");
    assert_eq!(c.block_entities.len(), 1, "new terrain made over the saved one");
    let lives_there = |m: &crate::mobs::mob::Mob| (m.pos()[0].floor() as i32) >> 4 == FAR.0 && (m.pos()[2].floor() as i32) >> 4 == FAR.1;
    assert!(p.s.mobs.list.iter().any(lives_there), "its animal does not live");
    p.s.load_now(&asked);
    p.s.send_chunks();
    let sent = chunks_sent(&mut p);
    assert!(there(&p, refused), "chunk next to it still refused");
    assert!(sent.contains(&FAR) && sent.contains(&refused), "the player still sees a hole: {sent:?}");
    // Farther than the view, the generation may still be at work, and meet others of that file.
    assert!(failures(&mut p).iter().all(|(.., chunk)| !asked.contains(chunk)), "told twice");
    let unread = &p.s.unread;
    let empty = |at| unread.chunks.contains(at) || unread.refused.contains(at);
    assert!(unread.entities.is_empty() && !asked.iter().any(empty), "{unread:?}");
    p.s.save(true);
    let saved = p.s.dim.load_raw("entities", &[FAR]).pop().and_then(|(_, n)| n).expect("entities saved");
    let name = |e: &Nbt| {
        let item = e.get("Item").and_then(|i| i.get("id")).and_then(Nbt::as_str);
        let tag = nbtio::list(e.get("Tags")).first().and_then(Nbt::as_str);
        item.or(tag).or_else(|| e.get("id").and_then(Nbt::as_str)).unwrap_or_default().to_owned()
    };
    let mut names: Vec<String> = nbtio::list(saved.get("Entities")).iter().map(name).collect();
    names.sort();
    assert_eq!(names, ["minecraft:cow", "minecraft:diamond", "minecraft:stone", "new", "old"]);
    crate::tests_g3f13::finish(p, dir);
}

/// The same in a world nobody stands in: its chunks not read stay with it and are read again too.
#[test]
fn chunks_of_another_world_are_read_again_too() {
    use crate::dims::NETHER;
    let (mut p, dir) = crate::tests_g3f13::open("m24-held-nether");
    let paths = ["region", "entities"].map(|folder| dimension_folder(&dir, NETHER, folder).join("r.10.0.mca"));
    for path in &paths {
        raw_region(path, &[(local_index(FAR.0, FAR.1), 9, b"unknown", None)]);
    }
    let held = paths.each_ref().map(|path| hold(path));
    if held.iter().all(Option::is_some) {
        p.s.in_world(NETHER, |s| s.load_now(&[FAR]));
        let unread = |p: &mut crate::blocks::probe::Probe| {
            p.s.in_world(NETHER, |s| (s.unread.chunks.contains(&FAR), s.unread.entities.contains(&FAR)))
        };
        assert_eq!(unread(&mut p), (true, true));
        assert!(p.s.unread.chunks.is_empty() && p.s.unread.entities.is_empty(), "mixed with those of the overworld");
        let first = p.s.tick + crate::unread_chunks::FIRST_WAIT;
        assert!(attempts(&mut p, first..=first + 5) >= 2);
        assert_eq!(unread(&mut p), (true, true));
        drop(held);
        let second = first + 3 * crate::unread_chunks::FIRST_WAIT;
        assert!(attempts(&mut p, second..=second + 5) >= 2);
        // Read, in a compression this program does not know: left alone for good.
        assert_eq!(unread(&mut p), (false, false));
        assert!(p.s.in_world(NETHER, |s| s.too_old_entity_chunks.contains(&FAR)));
    }
    crate::tests_g3f13::finish(p, dir);
}

/// A treasure map whose structure starts in a chunk that could not be read: the map is made, the chunk
/// stays as it is on the disk. An unfinished chunk holding the structure alone was written over it.
#[test]
fn a_map_never_writes_over_a_chunk_that_cannot_be_read() {
    let (mut s, dir) = crate::portal_tests::open_new_world("m24-map", 20_261_018).expect("game data");
    let wanted = vec!["minecraft:buried_treasure".to_owned()];
    let search = |s: &mut crate::server::Server, mark| s.structure_search_ref(&wanted, [0, 64, 0], 100, mark).expect("treasure").0;
    let at = search(&mut s, false);
    let (cx, cz) = (at[0] >> 4, at[2] >> 4);
    let path = s.dim.region_path("region", (cx, cz));
    raw_region(&path, &[(local_index(cx, cz), 9, b"unknown", None)]);
    assert_eq!(search(&mut s, true), at);
    s.save(true);
    let read = s.dim.read_raw("region", &[(cx, cz)]);
    assert_eq!(read, [((cx, cz), Err(Unreadable::Compression(9)))], "written over");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every way of reading a region file that does not open gives the same error.
#[test]
fn a_region_file_that_does_not_open_reads_the_same_for_every_plan() {
    use crate::world::{Load, LoadPlan};
    let (p, dir) = crate::tests_g3f13::open("m24-held-plans");
    raw_region(&far_region(&dir, "region"), &[(local_index(FAR.0, FAR.1), 9, b"sound", None)]);
    if let Some(_held) = hold(&far_region(&dir, "region")) {
        let now = LoadPlan::from_switches();
        let own_files = LoadPlan { handle_cache: false, ..now };
        for plan in [LoadPlan::OLD, own_files, LoadPlan { off_pool: false, ..now }, now] {
            let read = p.s.dim.load_split_with(&[FAR], &p.s.data, &p.s.states, usize::MAX, plan);
            assert!(matches!(&read[..], [(FAR, Load::Unreadable(Unreadable::Io(_)))]), "{plan:?}: {read:?}");
            let raw = p.s.dim.load_raw_split_with("region", &[FAR], usize::MAX, plan);
            assert!(matches!(&raw[..], [(FAR, Err(Unreadable::Io(_)))]), "{plan:?}: {raw:?}");
        }
        let one = p.s.dim.load_one(FAR, &p.s.data, &p.s.states);
        assert!(matches!(one, Load::Unreadable(Unreadable::Io(_))), "{one:?}");
    }
    crate::tests_g3f13::finish(p, dir);
}

/// A region file renamed by hand moves its terrain: each chunk is used where it is stored, with its
/// block entities, and the host is told once per chunk. It was a hole in the world. Same for the
/// entities of another chunk.
#[test]
fn a_misplaced_chunk_is_used_where_it_is() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-misplaced");
    let c = p.s.chunks.get(&(0, 0)).and_then(Option::as_deref).expect("chunk of the spawn");
    let mut moved = c.clone();
    moved.block_entities =
        vec![compound(&[("id", text("minecraft:chest")), ("x", Nbt::Int(5)), ("y", Nbt::Int(-60)), ("z", Nbt::Int(23))])];
    let root = moved.encode(&p.s.data, &p.s.states, p.s.dim.height, p.s.time).expect("encoded");
    let mut r = RegionFile::open_or_create(&far_region(&dir, "region")).expect("region");
    r.write(local_index(FAR.0, FAR.1), FAR.0, FAR.1, &nbtio::encode_root(&root)).expect("written");
    r.close().expect("closed");
    let next = (FAR.0 + 1, FAR.1);
    let root = compound(&[
        ("DataVersion", Nbt::Int(DATA_VERSION)),
        ("Position", Nbt::IntArray(vec![1, 0])),
        ("Entities", Nbt::List(Vec::new())),
    ]);
    let stream = nbtio::zlib(&nbtio::encode_root(&root));
    raw_region(&far_region(&dir, "entities"), &[(local_index(next.0, next.1), 2, &stream, None)]);
    let floor = p.s.state_at([3, -61, 5]).expect("floor of the spawn");
    p.s.load_now(&[FAR, next]);
    let _ = p.s.dim.load_one(FAR, &p.s.data, &p.s.states);
    let c = p.s.chunks.get(&FAR).and_then(Option::as_deref).expect("the chunk is there");
    assert_eq!((c.x, c.z), FAR);
    assert_eq!(p.s.state_at([FAR.0 * 16 + 3, -61, 5]), Some(floor));
    let at = |axis| c.block_entities.first().and_then(|e| nbtio::int(e, axis));
    assert_eq!((at("x"), at("y"), at("z")), (Some(i64::from(FAR.0) * 16 + 5), Some(-60), Some(7)));
    let told_for = |storage, chunk| (true, "minecraft:overworld".to_owned(), storage, chunk);
    assert_eq!(failures(&mut p), [told_for("chunk", FAR), told_for("entities", next)]);
    crate::tests_g3f13::finish(p, dir);
}

/// A disk nearly full is told after each save of the running world, not only before it opens, and
/// after each chunk that failed.
#[test]
fn a_nearly_full_disk_is_told_after_a_save() {
    let (mut p, dir) = crate::tests_g3f13::open("m24-low-disk");
    storage::TEST_FREE_SPACE.set(Some(storage::LOW_DISK));
    p.s.save(false);
    assert!(!p.s.alerts.take_low_disk(), "enough room");
    storage::TEST_FREE_SPACE.set(Some(storage::LOW_DISK - 1));
    p.s.save(false);
    assert!(p.s.alerts.take_low_disk());
    assert!(!p.s.alerts.take_low_disk(), "told once per save");
    p.s.dim.note_failed_read("region", FAR, "test".into());
    p.s.report_storage_failures();
    assert!(p.s.alerts.take_low_disk());
    p.s.save(true);
    assert!(!p.s.alerts.take_low_disk(), "the closing save says nothing, like the game");
    storage::TEST_FREE_SPACE.set(None);
    crate::tests_g3f13::finish(p, dir);
}
