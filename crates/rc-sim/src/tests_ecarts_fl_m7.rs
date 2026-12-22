//! World optimisation cancelled in the middle of a region file: the file is left whole, as it was,
//! and the next optimisation does it from its first chunk.

use super::*;

const NOW: i32 = crate::chunk::DATA_VERSION;
/// Chunks of each region file, in the order they are worked through.
const CHUNKS: [usize; 5] = [0, 32, 1, 33, 1023];

fn folder(world: &Path, name: &str) -> PathBuf {
    crate::world::dimension_dir(world, "minecraft:overworld").join(name)
}

/// Two block region files and one of entities, every chunk one data version late.
fn older_world(world: &Path) {
    for (name, files) in [("region", 2), ("entities", 1)] {
        for f in 0..files {
            let mut r = RegionFile::open_or_create(&folder(world, name).join(format!("r.{f}.0.mca"))).unwrap();
            for i in CHUNKS {
                let root = Nbt::Compound(vec![
                    ("DataVersion".into(), Nbt::Int(NOW - 1)),
                    ("Noise".into(), Nbt::ByteArray((0..6000).map(|n| (n * (i + 3) % 251) as u8).collect())),
                ]);
                r.write(i, f * 32 + (i % 32) as i32, (i / 32) as i32, &nbtio::encode_root(&root)).unwrap();
            }
            r.close().unwrap();
        }
    }
}

/// Every region file of the world: its bytes without the dates of the chunks (second header sector).
fn bytes_on_disk(world: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    for name in ["region", "entities"] {
        for e in std::fs::read_dir(folder(world, name)).unwrap() {
            let path = e.unwrap().path();
            let mut bytes = std::fs::read(&path).unwrap();
            bytes[4096..8192].fill(0);
            all.insert(path.strip_prefix(world).unwrap().to_owned(), bytes);
        }
    }
    all
}

/// Data versions of the chunks of a region file, in order.
fn versions(world: &Path, name: &str, f: i32) -> Vec<i32> {
    let mut r = RegionFile::open(&folder(world, name).join(format!("r.{f}.0.mca")), false).unwrap();
    CHUNKS
        .iter()
        .map(|&i| {
            let bytes = r.read(i, f * 32 + (i % 32) as i32, (i / 32) as i32).unwrap().unwrap();
            match nbtio::parse_root(&bytes).unwrap().get("DataVersion") {
                Some(&Nbt::Int(v)) => v,
                other => panic!("chunk {i}: {other:?}"),
            }
        })
        .collect()
}

fn cancelled_after(chunks: u32) -> Optimize {
    let p = Optimize::default();
    p.cancel_after.store(chunks, Ordering::Relaxed);
    p
}

fn counts(p: &Optimize) -> (u8, u32, u32) {
    (p.pass.load(Ordering::Relaxed), p.converted.load(Ordering::Relaxed), p.skipped.load(Ordering::Relaxed))
}

/// Cancelled at the third chunk of a file: nothing of it is written, neither the other files nor the
/// later passes are started, and optimising again converts every chunk. Half a file written would
/// never be finished: its first chunk, up to date, ends it.
#[test]
fn cancelling_leaves_the_file_for_the_next_optimisation() {
    let world = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-fl-m7-c-{}", std::process::id())));
    older_world(&world);
    let before = bytes_on_disk(&world);

    let p = cancelled_after(2);
    optimize_with(&world, false, &p, 1, HELD_BYTES);
    assert_eq!(counts(&p), (1, 2, 0), "stopped in the entity pass, at its third chunk");
    assert!(bytes_on_disk(&world) == before, "nothing written");

    // Entities done: cancelled in the block pass, in the first file then in the second.
    std::fs::remove_dir_all(folder(&world, "entities")).unwrap();
    std::fs::create_dir_all(folder(&world, "entities")).unwrap();
    let p = cancelled_after(4);
    optimize_with(&world, false, &p, 1, HELD_BYTES);
    assert_eq!(counts(&p), (3, 4, 0));
    assert!((0..2).all(|f| versions(&world, "region", f) == [NOW - 1; 5]), "neither file touched");
    let p = cancelled_after(7);
    optimize_with(&world, false, &p, 1, HELD_BYTES);
    assert_eq!(counts(&p), (3, 7, 0));
    let mut both = [versions(&world, "region", 0), versions(&world, "region", 1)];
    both.sort();
    assert_eq!(both, [[NOW - 1; 5], [NOW; 5]], "one file whole, the other untouched");

    let p = Optimize::default();
    optimize_with(&world, false, &p, 1, HELD_BYTES);
    // The finished file is skipped at its first chunk, the other one converted whole.
    assert_eq!(counts(&p), (3, 5, 1));
    assert!((0..2).all(|f| versions(&world, "region", f) == [NOW; 5]));
}

/// More to hold than allowed (an extraordinary region file), or nothing held (the old path): once a
/// chunk is written its file is finished whatever happens, like the game, and the next one not begun.
#[test]
fn a_file_begun_on_disk_is_finished() {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-fl-m7-f-{}", std::process::id())));
    for hold in [0, 1] {
        let world = dir.join(hold.to_string());
        older_world(&world);
        let p = cancelled_after(2);
        optimize_with(&world, false, &p, 1, hold);
        assert_eq!(counts(&p), (1, 5, 0), "hold {hold}");
        assert_eq!(versions(&world, "entities", 0), [NOW; 5]);
        assert!((0..2).all(|f| versions(&world, "region", f) == [NOW - 1; 5]));
    }
}

/// Without a cancellation, chunks held then written together leave the files of the old path, byte
/// for byte (dates of the chunks aside).
#[test]
fn held_chunks_write_the_same_files() {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-fl-m7-h-{}", std::process::id())));
    let run = |hold: usize| {
        let world = dir.join(hold.to_string());
        older_world(&world);
        let p = Optimize::default();
        optimize_with(&world, true, &p, 1, hold);
        assert_eq!(counts(&p), (3, 10, 0));
        bytes_on_disk(&world)
    };
    let old = run(0);
    // 1: everything written from the first chunk on; 100: two chunks at a time, then one by one.
    for hold in [1, 100, HELD_BYTES] {
        assert!(run(hold) == old, "hold {hold}");
    }
}
