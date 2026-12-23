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
fn raw_region(path: &Path, chunks: &[(usize, u8, &[u8], Option<u32>)]) {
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

// Streams made by the library the game uses (its own compressor, not ours).
const LZ4_NBT: &str = "4c5a34426c6f636b160c0000000c0000008090560d0a00000300017600000007004c5a34426c6f636b16000000000000000000000000";
const LZ4_TEXT: &str = "4c5a34426c6f636b261b0000004e000000d534a0096f68656c6c6f200600167f2c2073746f6e650600005073746f6e654c5a34426c6f636b16000000000000000000000000";
const LZ4_TWO_BLOCKS: &str = "4c5a34426c6f636b201d0000004000000094a561046f68656c6c6f20060016f0022c2073746f6e652073746f6e652073746f4c5a34426c6f636b100e0000000e000000fe110b0a6e652073746f6e652073746f6e654c5a34426c6f636b10000000000000000000000000";
const LZ4_EMPTY: &str = "4c5a34426c6f636b16000000000000000000000000";
const TEXT: &str = "hello hello hello hello hello hello hello hello, stone stone stone stone stone";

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
    let data = rc_testdata::version_data().expect("26.3 version data missing");
    let mut dim = crate::world::Dimension::new(&dir, crate::dims::OVERWORLD, crate::dimension_height(&data, crate::dims::OVERWORLD));
    dim.dir = dir.clone();
    assert_eq!(dim.load_raw("region", &[(0, 0)]), [((0, 0), Some(want))]);
}

fn level(data: &[(&str, Nbt)]) -> Vec<u8> {
    nbtio::gzip(&nbtio::encode_root(&compound(&[("Data", compound(data)), ("Other", Nbt::Int(1))])))
}

fn data_of(world: &Path) -> Nbt {
    let root = storage::read_level(world, false).expect("level.dat");
    assert!(matches!(&root, Nbt::Compound(f) if f.len() == 1), "`Data` alone: {root:?}");
    root.get("Data").expect("Data").clone()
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
    assert_eq!(crate::player::PlayerData::read(&world, uuid).xp_level, 12);
    assert_eq!(std::fs::read_dir(&dir).expect("folder").count(), 1);
    std::fs::write(dir.join(format!("{name}.dat")), [7, 7, 7]).expect("damaged file");
    assert_eq!(crate::player::PlayerData::read(&world, uuid).xp_level, 12, "the older copy is used");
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
