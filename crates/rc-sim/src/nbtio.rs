//! File NBT (`anvil-world.md` § 1): named root, gzip compression of `.dat`, tolerant
//! reading (gzip, otherwise zlib, otherwise raw).

use std::io::{Read, Write};
use std::path::Path;

use rc_proto::Reader;
use rc_proto::nbt::{self, Nbt};

use crate::Error;

/// Decompresses according to the signature: gzip (`1f 8b`), zlib (`78`), otherwise raw.
pub fn decompress_auto(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len() * 4);
    match bytes {
        [0x1f, 0x8b, ..] => flate2::read::MultiGzDecoder::new(bytes).read_to_end(&mut out).map(|_| out),
        [0x78, ..] => flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut out).map(|_| out),
        _ => Ok(bytes.to_vec()),
    }
}

/// Root compound of an uncompressed file NBT; the root name is ignored.
pub fn parse_root(bytes: &[u8]) -> Result<Nbt, Error> {
    let mut r = Reader::new(bytes);
    match nbt::read_named(&mut r) {
        Ok(Some((_, v @ Nbt::Compound(_)))) => Ok(v),
        Ok(_) => Err(Error::Format("NBT root is not a compound".into())),
        Err(e) => Err(Error::Format(format!("NBT : {e}"))),
    }
}

/// Of bytes [`parse_root`] refuses: whether the game finds no compound there (cut before its content,
/// an end mark, another kind of tag read whole), which it takes for a failed read of the disk. A root
/// damaged further on is worse to it: a failure of the program.
pub(crate) fn holds_no_root(bytes: &[u8]) -> bool {
    bytes.len() < 3 || nbt::read_named(&mut Reader::new(bytes)).is_ok()
}

/// Starting capacity of an encoded root when nothing better is known.
const DEFAULT_ROOT_CAPACITY: usize = 4096;

/// Empty named root, uncompressed.
pub fn encode_root(v: &Nbt) -> Vec<u8> {
    encode_root_with_capacity(v, DEFAULT_ROOT_CAPACITY)
}

fn encode_root_with_capacity(v: &Nbt, capacity: usize) -> Vec<u8> {
    let mut w = Vec::with_capacity(capacity);
    nbt::write_named(&mut w, "", v);
    w
}

/// True (default): [`RootEncoder`] sizes each buffer from the previous root.
/// `RUSTCRAFT_OPT_NBT_SIZE_HINT=0`: every root starts at 4 KiB.
fn size_hint_enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_NBT_SIZE_HINT")
}

/// Encodes a run of similar roots (the chunk columns of one save, the proto-chunks of one
/// batch). A column takes tens of KiB: starting at 4 KiB and doubling costs 3 to 5
/// reallocations and copies, so each buffer starts at the size of the previous root instead.
/// Under rayon's `map_init` there is one encoder per rayon task, not per thread: rayon splits a
/// batch into as many tasks as it likes, and the first root of each task starts at 4 KiB.
#[derive(Debug)]
pub struct RootEncoder {
    next_capacity: usize,
}

impl Default for RootEncoder {
    fn default() -> Self {
        RootEncoder { next_capacity: DEFAULT_ROOT_CAPACITY }
    }
}

impl RootEncoder {
    pub fn encode(&mut self, v: &Nbt) -> Vec<u8> {
        let bytes = encode_root_with_capacity(v, self.next_capacity);
        if size_hint_enabled() {
            self.next_capacity = capacity_after(bytes.len());
        }
        bytes
    }
}

/// Capacity for the root that follows one of `len` bytes: an eighth more, so that a slightly
/// bigger root still fits without a doubling; never below the default, so that small roots grow
/// no more often than before.
fn capacity_after(len: usize) -> usize {
    (len + len / 8).max(DEFAULT_ROOT_CAPACITY)
}

pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::with_capacity(bytes.len() / 2), flate2::Compression::default());
    // Writing into a Vec cannot fail.
    let _ = e.write_all(bytes);
    e.finish().unwrap_or_default()
}

/// Which compressor writes the zlib streams of region chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZlibCompressor {
    /// flate2 (zlib-rs) at the default level 6: the old path.
    Flate2,
    /// libdeflate at `level` (1 to 12): other compressed bytes, the same data once inflated.
    Libdeflate { level: i32 },
}

/// libdeflate at level 6, decided on 22/10 (`RUSTCRAFT_OPT_SAVE_LIBDEFLATE`): the stream differs
/// from flate2's but inflates to the same NBT, which is all the game reads; `=0`: flate2.
pub(crate) fn save_compressor() -> ZlibCompressor {
    if rc_data::opt_switch!("RUSTCRAFT_OPT_SAVE_LIBDEFLATE") {
        ZlibCompressor::Libdeflate { level: 6 }
    } else {
        ZlibCompressor::Flate2
    }
}

/// zlib stream of a region chunk, with the save's compressor.
pub fn zlib(bytes: &[u8]) -> Vec<u8> {
    zlib_with(bytes, save_compressor())
}

pub fn zlib_with(bytes: &[u8], compressor: ZlibCompressor) -> Vec<u8> {
    match compressor {
        ZlibCompressor::Flate2 => zlib_flate2(bytes),
        ZlibCompressor::Libdeflate { level } => zlib_libdeflate(bytes, level).unwrap_or_else(|| zlib_flate2(bytes)),
    }
}

fn zlib_flate2(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::with_capacity(bytes.len() / 2), flate2::Compression::default());
    let _ = e.write_all(bytes);
    e.finish().unwrap_or_default()
}

thread_local! {
    /// libdeflate compressor of this thread and its level: its tables are built once, not per chunk.
    static DEFLATER: std::cell::RefCell<Option<(i32, libdeflater::Compressor)>> = const { std::cell::RefCell::new(None) };
    /// Output buffer of this thread, as large as the largest bound seen: the stream is copied out
    /// at its exact size, so that a batch holding hundreds of streams keeps no slack.
    static DEFLATED: std::cell::Cell<Vec<u8>> = const { std::cell::Cell::new(Vec::new()) };
}

/// A thread's output buffer is kept up to this size.
const KEEP_DEFLATED_AT_MOST: usize = 8 << 20;

/// `None` when libdeflate refuses the level or the input (flate2 then compresses it).
fn zlib_libdeflate(bytes: &[u8], level: i32) -> Option<Vec<u8>> {
    let lvl = libdeflater::CompressionLvl::new(level).ok()?;
    DEFLATER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().is_none_or(|(l, _)| *l != level) {
            *slot = Some((level, libdeflater::Compressor::new(lvl)));
        }
        let (_, compressor) = slot.as_mut()?;
        let mut out = DEFLATED.take();
        let bound = compressor.zlib_compress_bound(bytes.len());
        if out.len() < bound {
            out.resize(bound, 0);
        }
        let stream = compressor.zlib_compress(bytes, &mut out).ok().map(|n| out[..n].to_vec());
        // An oversized chunk (external stream) does not leave its buffer behind.
        if out.len() <= KEEP_DEFLATED_AT_MOST {
            DEFLATED.set(out);
        }
        stream
    })
}

/// Reads a `.dat` file (gzip in practice), as far as the end of its root compound (see
/// [`gunzip_as_far`]).
pub fn read_dat(path: &Path) -> Result<Nbt, Error> {
    read_dat_with(path, parse_root)
}

/// [`read_dat`] with another reader of the decompressed bytes.
pub(crate) fn read_dat_with(path: &Path, parse: impl FnOnce(&[u8]) -> Result<Nbt, Error>) -> Result<Nbt, Error> {
    let raw = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    let (bytes, damage) = match decompress_auto(&raw) {
        Ok(bytes) => (bytes, None),
        Err(e) if raw.starts_with(&[0x1f, 0x8b]) => (gunzip_as_far(&raw).0, Some(e)),
        Err(e) => return Err(Error::io(path, e)),
    };
    parse(&bytes).map_err(|e| match damage {
        Some(damage) => Error::io(path, damage),
        None => Error::Format(format!("{} : {e}", path.display())),
    })
}

/// What a gzip file gives before what stops its reading, if anything does. The game reads a file in
/// blocks and stops at the end of the root compound: a wrong checksum, or bytes added after the
/// file, do it no harm.
pub(crate) fn gunzip_as_far(bytes: &[u8]) -> (Vec<u8>, Option<std::io::Error>) {
    // Sizes of the game's blocks: they decide how much is read before damaged data is noticed.
    let mut gzip = flate2::bufread::GzDecoder::new(std::io::BufReader::with_capacity(512, bytes));
    let mut block = [0; 8192];
    let mut raw = Vec::new();
    loop {
        match gzip.read(&mut block) {
            Ok(0) => return (raw, None),
            Ok(n) => raw.extend_from_slice(&block[..n]),
            Err(e) => return (raw, Some(e)),
        }
    }
}

/// Brings `root`, a file of `kind` just read, to the current data version. What it answers is never
/// to be ignored: data left unconverted are not to be read as current ones, nor written over.
#[must_use]
pub(crate) fn upgrade(
    kind: rc_datafix::FileKind,
    root: &mut Nbt,
    context: &rc_datafix::Context<'_>,
) -> rc_datafix::Outcome {
    let from = rc_datafix::data_version(root, kind);
    #[cfg(test)]
    if let Some(outcome) = made_up(root, from, context) {
        return outcome;
    }
    rc_datafix::upgrade_from(kind, root, from, context)
}

/// [`upgrade`] of data the game leaves at the version they were last changed in, `from`
/// ([`rc_datafix::upgrade_from_or_unchanged`]).
#[must_use]
pub(crate) fn upgrade_or_unchanged(
    kind: rc_datafix::FileKind,
    root: &mut Nbt,
    from: i32,
    context: &rc_datafix::Context<'_>,
) -> rc_datafix::Outcome {
    #[cfg(test)]
    if let Some(outcome) = made_up(root, from, context) {
        return outcome;
    }
    rc_datafix::upgrade_from_or_unchanged(kind, root, from, context)
}

/// [`rc_datafix::upgrade_to`], for the file moves.
#[must_use]
pub(crate) fn upgrade_to(kind: rc_datafix::FileKind, root: &mut Nbt, from: i32, to: i32) -> rc_datafix::Outcome {
    let context = rc_datafix::Context::default();
    #[cfg(test)]
    if let Some(outcome) = made_up(root, from, &context) {
        return outcome;
    }
    rc_datafix::upgrade_to(kind, root, from, to, &context)
}

#[cfg(test)]
fn made_up(root: &Nbt, from: i32, context: &rc_datafix::Context<'_>) -> Option<rc_datafix::Outcome> {
    if from == UNCONVERTED {
        return Some(rc_datafix::Outcome::TooOld(from));
    }
    let wanted = root.get(CONVERTS_FOR)?.as_str()?;
    let (version, reason) = (rc_datafix::CURRENT_VERSION, "made to fail by a test");
    let failure = rc_datafix::Failure { from, version, step: 0, reason };
    (context.generator != Some(wanted)).then_some(rc_datafix::Outcome::Failed(failure))
}

/// Tests: data of this version, which no version of the game wrote, are too old to be converted.
#[cfg(test)]
pub(crate) const UNCONVERTED: i32 = 7;

/// Tests: data with this field convert only for a generator of the type it holds, and stop the
/// conversion otherwise: a failure for any kind of data, at any version. Data that fail by
/// themselves, as in the game, are in `tests_ecarts_am1` and `world_upgrade::tests_ecarts_am5`.
#[cfg(test)]
pub(crate) const CONVERTS_FOR: &str = "rustcraft_test_converts_for";

/// Field of a compound, modifiable.
pub fn get_mut<'a>(v: &'a mut Nbt, key: &str) -> Option<&'a mut Nbt> {
    match v {
        Nbt::Compound(fields) => fields.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// Replaces (in place, order kept) or adds a field.
pub fn set(v: &mut Nbt, key: &str, value: Nbt) {
    if let Nbt::Compound(fields) = v {
        match fields.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => fields.push((key.to_owned(), value)),
        }
    }
}

/// A field of a compound that is no longer needed.
pub(crate) fn take(compound: Nbt, key: &str) -> Option<Nbt> {
    match compound {
        Nbt::Compound(fields) => fields.into_iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

pub fn remove(v: &mut Nbt, key: &str) {
    if let Nbt::Compound(fields) = v {
        fields.retain(|(k, _)| k != key);
    }
}

pub fn list(v: Option<&Nbt>) -> &[Nbt] {
    match v {
        Some(Nbt::List(l)) => l,
        _ => &[],
    }
}

/// Heterogeneous list element (§ 1): compound with a single entry of empty name unwrapped.
pub fn unwrap_hetero(v: &Nbt) -> &Nbt {
    match v {
        Nbt::Compound(f) if f.len() == 1 && f[0].0.is_empty() => &f[0].1,
        _ => v,
    }
}

/// The first `N` numbers of a list, read like the game: any number type, mixed at will, typed
/// arrays included; an element that is not a number is skipped. `None` when fewer than `N` remain.
pub fn f64s<const N: usize>(v: Option<&Nbt>) -> Option<[f64; N]> {
    fn first<const N: usize>(mut numbers: impl Iterator<Item = f64>) -> Option<[f64; N]> {
        let mut out = [0.0; N];
        for slot in &mut out {
            *slot = numbers.next()?;
        }
        Some(out)
    }
    match v? {
        Nbt::List(l) => first(l.iter().filter_map(|e| crate::mobs::mob::f64_of(unwrap_hetero(e)))),
        Nbt::ByteArray(a) => first(a.iter().map(|&x| f64::from(x as i8))),
        Nbt::IntArray(a) => first(a.iter().map(|&x| f64::from(x))),
        Nbt::LongArray(a) => first(a.iter().map(|&x| x as f64)),
        _ => None,
    }
}

/// `Motion` velocity read like the game: a component beyond 10 (in absolute value) is 0.
pub fn motion(v: Option<&Nbt>) -> Option<[f64; 3]> {
    f64s::<3>(v).map(|m| m.map(|c| if c.abs() > 10.0 { 0.0 } else { c }))
}

/// `Pos` of an entity read like the game: the origin without it, held inside the world's limits.
pub fn entity_pos(n: &Nbt) -> [f64; 3] {
    const LIMIT: [f64; 3] = [3.000_051_2e7, 2.0e7, 3.000_051_2e7];
    let p = f64s::<3>(n.get("Pos")).unwrap_or_default();
    std::array::from_fn(|i| p[i].clamp(-LIMIT[i], LIMIT[i]))
}

/// `Rotation` of an entity (yaw, pitch) read like the game: 0 without it, the yaw within one
/// turn, the pitch between straight up and straight down.
pub fn entity_rot(n: &Nbt) -> [f32; 2] {
    let [yaw, pitch] = f32s::<2>(n.get("Rotation")).unwrap_or_default();
    [yaw % 360.0, (pitch % 360.0).clamp(-90.0, 90.0)]
}

/// [`f64s`] for the lists of floats (`Rotation`).
pub fn f32s<const N: usize>(v: Option<&Nbt>) -> Option<[f32; N]> {
    f64s::<N>(v).map(|a| a.map(|x| x as f32))
}

pub fn int(v: &Nbt, key: &str) -> Option<i64> {
    v.get(key).and_then(Nbt::as_i64)
}

pub fn float(v: &Nbt, key: &str) -> Option<f32> {
    match v.get(key)? {
        Nbt::Float(f) => Some(*f),
        Nbt::Double(d) => Some(*d as f32),
        o => o.as_i64().map(|i| i as f32),
    }
}

/// UUID as `int[4]`, most significant first.
pub fn uuid(v: Option<&Nbt>) -> Option<u128> {
    match v? {
        Nbt::IntArray(a) if a.len() == 4 => Some(a.iter().fold(0u128, |acc, &x| (acc << 32) | u128::from(x as u32))),
        _ => None,
    }
}

pub fn uuid_nbt(u: u128) -> Nbt {
    Nbt::IntArray((0..4).map(|i| (u >> (96 - 32 * i)) as u32 as i32).collect())
}

#[cfg(test)]
thread_local! {
    /// Tests: UUIDs formatted by [`uuid_text`] in this thread (proof that a team found by UUID
    /// formats none).
    pub(crate) static UUID_TEXTS_FORMATTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// UUID as text with dashes (player file names).
pub fn uuid_text(u: u128) -> String {
    #[cfg(test)]
    UUID_TEXTS_FORMATTED.with(|n| n.set(n.get() + 1));
    let h = format!("{u:032x}");
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// The UUID whose [`uuid_text`] is exactly `s` (32 lowercase hex digits grouped 8-4-4-4-12), read
/// without allocating; `None` for any other text (uppercase, short groups, signs…).
pub fn canonical_uuid(s: &str) -> Option<u128> {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return None;
    }
    let mut u: u128 = 0;
    for (i, &c) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return None;
            }
            continue;
        }
        let digit = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => return None,
        };
        u = u << 4 | u128::from(digit);
    }
    Some(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_forms() {
        let u = 0x6c36f763_6526_3b48_9820_8f008743cbebu128;
        assert_eq!(uuid(Some(&uuid_nbt(u))), Some(u));
        assert_eq!(uuid_text(u), "6c36f763-6526-3b48-9820-8f008743cbeb");
    }

    /// `canonical_uuid` = the command parser's UUID kept only when its text is canonical (the
    /// test of the former scoreboard paths), without allocating.
    #[test]
    fn canonical_uuid_is_the_inverse_of_uuid_text() {
        let former = |s: &str| crate::commands::snbt::parse_uuid(s).filter(|u| uuid_text(*u) == s);
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut samples = vec![0u128, u128::MAX, 1, 0x6c36f763_6526_3b48_9820_8f008743cbeb];
        samples.extend((0..1000).map(|_| u128::from(next()) << 64 | u128::from(next())));
        for u in samples {
            let text = uuid_text(u);
            assert_eq!(canonical_uuid(&text), Some(u), "{text}");
            for other in [text.to_uppercase(), text.replacen('-', "", 1), format!("{text}0"), text[1..].to_owned()] {
                assert_eq!(canonical_uuid(&other), former(&other), "{other}");
            }
        }
        for s in
            ["1-2-3-4-5", "", "Steve", "-0000001-0002-0003-0004-000000000005", "0000000g-0000-0000-0000-000000000000"]
        {
            assert_eq!(canonical_uuid(s), former(s), "{s}");
            assert_eq!(canonical_uuid(s), None, "{s}");
        }
    }

    /// Every chunk of the region files (terrain, entities, points of interest) of the test world,
    /// parsed; `None` without the test world.
    fn test_world_roots() -> Option<Vec<Nbt>> {
        let world = crate::tests::test_world()?;
        let mut roots = Vec::new();
        for entry in walk_files(&world) {
            let Some(name) = entry.file_name().and_then(|n| n.to_str()) else { continue };
            let mut parts = name.split('.');
            let (Some("r"), Some(rx), Some(rz), Some("mca")) = (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let (Ok(rx), Ok(rz)) = (rx.parse::<i32>(), rz.parse::<i32>()) else { continue };
            let mut region = crate::region::RegionFile::open(&entry, false).expect("region");
            let present: Vec<usize> = region.present().collect();
            for i in present {
                let (cx, cz) = (rx * 32 + (i % 32) as i32, rz * 32 + (i / 32) as i32);
                if let Ok(Some(bytes)) = region.read(i, cx, cz) {
                    roots.push(parse_root(&bytes).expect("chunk NBT"));
                }
            }
        }
        Some(roots)
    }

    fn walk_files(dir: &Path) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() { files.extend(walk_files(&path)) } else { files.push(path) }
        }
        files
    }

    fn encode_with(v: &Nbt, capacity: usize, options: nbt::WriteOptions) -> Vec<u8> {
        let mut w = Vec::with_capacity(capacity);
        nbt::write_named_with(&mut w, "", v, options);
        w
    }

    /// Model world: every chunk encodes to the same bytes with the reference and the optimised
    /// writer, and the run encoder gives the bytes of `encode_root`.
    #[test]
    fn model_world_encodes_identically() {
        let Some(roots) = test_world_roots() else { return };
        assert!(roots.len() > 100, "{} chunks", roots.len());
        let mut encoder = RootEncoder::default();
        let mut bytes = 0;
        for (i, root) in roots.iter().enumerate() {
            let reference = encode_with(root, DEFAULT_ROOT_CAPACITY, nbt::WriteOptions::REFERENCE);
            assert_eq!(encode_with(root, 0, nbt::WriteOptions::OPTIMISED), reference, "chunk {i}");
            assert_eq!(encoder.encode(root), reference, "chunk {i}");
            bytes += reference.len();
        }
        eprintln!("{} chunks, {bytes} bytes: same encoding", roots.len());
    }

    /// Bench (loaded machine): encoding the real columns of the test world, reference writer
    /// with 4 KiB buffers against each option. `RUSTCRAFT_SOLO_WORLD=<world> cargo test --release
    /// -p rc-sim -- --ignored encode_root_bench --nocapture`.
    #[test]
    #[ignore = "bench"]
    fn encode_root_bench() {
        let roots = test_world_roots().expect("test world (RUSTCRAFT_SOLO_WORLD)");
        let columns: Vec<&Nbt> = roots.iter().filter(|r| r.get("sections").is_some()).collect();
        bench_columns("every column", &columns);
        // The columns an autosave writes: full ones, around the players.
        let full: Vec<&Nbt> = columns
            .iter()
            .copied()
            .filter(|r| r.get("Status").and_then(Nbt::as_str) == Some("minecraft:full"))
            .collect();
        bench_columns("full columns", &full);
    }

    fn bench_columns(label: &str, columns: &[&Nbt]) {
        let total: usize = columns.iter().map(|r| encode_root(r).len()).sum();
        eprintln!("{label}: {} columns, {} KiB on average", columns.len(), total / columns.len() / 1024);
        let time = |encode: &mut dyn FnMut(&Nbt) -> Vec<u8>| {
            let t = std::time::Instant::now();
            let mut sink = 0;
            for _ in 0..5 {
                for r in columns {
                    sink += encode(r).len();
                }
            }
            assert_eq!(sink, total * 5);
            t.elapsed() / (5 * columns.len() as u32)
        };
        use nbt::WriteOptions;
        let strings_only = WriteOptions { string_fast_path: true, array_bulk: false };
        let arrays_only = WriteOptions { string_fast_path: false, array_bulk: true };
        for pass in 0..3 {
            let reference = time(&mut |r| encode_with(r, DEFAULT_ROOT_CAPACITY, WriteOptions::REFERENCE));
            let strings = time(&mut |r| encode_with(r, DEFAULT_ROOT_CAPACITY, strings_only));
            let arrays = time(&mut |r| encode_with(r, DEFAULT_ROOT_CAPACITY, arrays_only));
            let both = time(&mut |r| encode_with(r, DEFAULT_ROOT_CAPACITY, WriteOptions::OPTIMISED));
            let mut hint = DEFAULT_ROOT_CAPACITY;
            let reference_with_hint = time(&mut |r| {
                let bytes = encode_with(r, hint, WriteOptions::REFERENCE);
                hint = capacity_after(bytes.len());
                bytes
            });
            let mut hint = DEFAULT_ROOT_CAPACITY;
            let all = time(&mut |r| {
                let bytes = encode_with(r, hint, WriteOptions::OPTIMISED);
                hint = capacity_after(bytes.len());
                bytes
            });
            eprintln!(
                "pass {pass}, per column: reference {reference:?}, strings {strings:?}, arrays {arrays:?}, \
                 both {both:?}, size hint alone {reference_with_hint:?}, all three {all:?}"
            );
        }
    }

    #[test]
    fn auto_detects_compression() {
        let v = Nbt::Compound(vec![("a".into(), Nbt::Int(3))]);
        let raw = encode_root(&v);
        for bytes in [gzip(&raw), zlib(&raw), raw.clone()] {
            assert_eq!(parse_root(&decompress_auto(&bytes).unwrap()).unwrap(), v);
        }
    }
}
