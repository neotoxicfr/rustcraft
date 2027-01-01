// Direct read allowed (tests and benches: settings read at launch, outside the measured path); the game goes through rc_data::env_*!.
#![allow(clippy::disallowed_methods)]
//! Equivalence proofs of the concentric rings and the start cache (C1-M01).
//! Game data required (jar 26.3 and rc-data cache); absent: tests skipped, except
//! `RUSTCRAFT_OPT_REQUIRE=1` (explicit failure). The expected fingerprints were taken with the
//! code from before laziness (read / release / compute / insert pattern).

use std::sync::{Arc, OnceLock};

use crate::chunkgen::{DimGen, FlatSpec, GenSpec, SourceSpec, WorldData};
use crate::structure::{Placement, ReferencePaths, StructureGen};
use crate::terrain::TerrainGenerator;

fn required() -> bool {
    std::env::var("RUSTCRAFT_OPT_REQUIRE").is_ok_and(|v| v == "1")
}

pub(crate) fn world_data() -> Option<&'static WorldData> {
    static W: OnceLock<Option<WorldData>> = OnceLock::new();
    let w = W
        .get_or_init(|| {
            let jar = rc_data::locate(rc_data::game::VERSION).ok()?.client_jar;
            if !jar.is_file() {
                return None;
            }
            let v = rc_data::load_cached(rc_data::game::VERSION)?;
            let reports = rc_data::cache_root().join(rc_data::game::VERSION).join("generated").join("reports");
            WorldData::load(&jar, Some(&reports), &v).ok()
        })
        .as_ref();
    if w.is_none() {
        assert!(!required(), "game data missing (RUSTCRAFT_OPT_REQUIRE=1)");
        eprintln!("game data missing: test skipped");
    }
    w
}

/// Seeds of the main world (noise) and classic flat world (ring seed zero).
const SEEDS: [i64; 4] = [20261011, 1, 42, -4172144997902289642];

pub(crate) fn dim(w: &WorldData, seed: Option<i64>) -> DimGen {
    let (spec, s) = match seed {
        Some(s) => (
            GenSpec::Noise {
                settings: "minecraft:overworld".into(),
                source: SourceSpec::MultiNoise("minecraft:overworld".into()),
            },
            s,
        ),
        None => (GenSpec::Flat(FlatSpec::classic()), 0),
    };
    let mut dg = DimGen::new(w, &spec, "minecraft:overworld", s).unwrap();
    dg.enable_structures(w).unwrap();
    dg
}

/// Main world of the "single biome" type: overworld noise, fixed biome source.
pub(crate) fn single_biome(w: &WorldData, seed: i64, biome: &str) -> DimGen {
    let spec = GenSpec::Noise { settings: "minecraft:overworld".into(), source: SourceSpec::Fixed(biome.into()) };
    let mut dg = DimGen::new(w, &spec, "minecraft:overworld", seed).unwrap();
    dg.enable_structures(w).unwrap();
    dg
}

fn parts(dg: &DimGen) -> (Arc<StructureGen>, &TerrainGenerator, usize) {
    let sg = dg.structures.clone().expect("structures");
    let t = dg.structure_terrain().expect("terrain");
    let set = sg.sets.iter().position(|s| matches!(s.placement, Placement::Rings { .. })).expect("ring set");
    (sg, t, set)
}

fn fnv(v: impl IntoIterator<Item = i32>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for x in v {
        for b in x.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

fn ring_digest(r: &[(i32, i32)]) -> u64 {
    fnv(r.iter().flat_map(|&(x, z)| [x, z]))
}

/// Chunks (cx, cz) of the 600 × 600 square around the origin where the ring set says yes.
fn sweep(sg: &StructureGen, set: usize, t: &TerrainGenerator, lazy: bool) -> Vec<(i32, i32)> {
    let mut v = Vec::new();
    for cx in -300..300 {
        for cz in -300..300 {
            if sg.is_structure_chunk_with(set, cx, cz, t, lazy) {
                v.push((cx, cz));
            }
        }
    }
    v
}

/// (seed or None = flat, fingerprint of the 128 positions, count, fingerprint of the sweep, count).
/// The flat world's values were taken again when its single biome stopped walking the square
/// (a block of the square drawn, like the game; before: 0x7ed58547ac941c28, 0x6b6dae48738ef09d, 6).
/// Those of the four seeds were taken again for the biomes of 26.4.1; `tests/structure_ref.rs`
/// compares the rings of three other seeds with the game.
const EXPECTED: [(Option<i64>, u64, usize, u64, usize); 5] = [
    (Some(20261011), 0x9ffe21171fac7ac4, 128, 0x91ea81ba946fc2ec, 6),
    (Some(1), 0x3df2f612ae1e5383, 128, 0xb59540c4cfa18305, 6),
    (Some(42), 0x03536a2e1420e23c, 128, 0x080d62c958389bb5, 7),
    (Some(-4172144997902289642), 0x21131285356095e5, 128, 0xf5624379775ed726, 7),
    (None, 0x9c933a126905fa4f, 128, 0x5c36aa0b9e056a7e, 7),
];

/// Ring positions and 600 × 600 sweep: the two paths agree (lazy: sweep first, strongholds
/// resolved one by one, then full computation), and on Windows, where they were taken, they give
/// the values of the old code.
#[test]
fn rings_match_stored_values() {
    let Some(w) = world_data() else { return };
    let [eager, lazy] = [false, true].map(|lazy| {
        let mut got = Vec::new();
        for &(seed, ..) in &EXPECTED {
            let dg = dim(w, seed);
            let (sg, t, set) = parts(&dg);
            let s = sweep(&sg, set, t, lazy);
            let r = if lazy { sg.ring_positions_lazy(set, t) } else { sg.ring_positions_old(set, t) };
            got.push((seed, ring_digest(&r), r.len(), ring_digest(&s), s.len()));
        }
        for g in &got {
            eprintln!("    ({:?}, 0x{:016x}, {}, 0x{:016x}, {}),", g.0, g.1, g.2, g.3, g.4);
        }
        got
    });
    assert_eq!(lazy, eager, "rings differ between the two paths");
    if cfg!(windows) {
        assert_eq!(eager.as_slice(), EXPECTED.as_slice(), "rings differ from the stored values");
    }
}

/// Window of 31 × 31 chunks around each draw (more than twice the bound): the two
/// paths say the same everywhere; each position stays within RING_REACH of its draw.
#[test]
fn rings_lazy_matches_old_around_every_job() {
    let Some(w) = world_data() else { return };
    for seed in SEEDS.iter().copied().map(Some).chain([None]) {
        let dg = dim(w, seed);
        let (sg, t, set) = parts(&dg);
        let Placement::Rings { jobs, .. } = &sg.sets[set].placement else { unreachable!() };
        let full = sg.ring_positions_old(set, t);
        let (mut dup, mut fallback, mut far) = (0, 0, 0u32);
        for (i, &(x0, z0, _)) in jobs.jobs().iter().enumerate() {
            let (x, z) = full[i];
            far = far.max(x.abs_diff(x0)).max(z.abs_diff(z0));
            fallback += usize::from((x, z) == (x0, z0));
            dup += usize::from(full[..i].contains(&(x, z)));
            for cx in x0 - 15..=x0 + 15 {
                for cz in z0 - 15..=z0 + 15 {
                    assert_eq!(
                        sg.is_structure_chunk_with(set, cx, cz, t, true),
                        sg.is_structure_chunk_with(set, cx, cz, t, false),
                        "seed {seed:?}, stronghold {i}, chunk ({cx}, {cz})"
                    );
                }
            }
        }
        assert!(far <= crate::structure::RING_REACH, "seed {seed:?}: difference {far}");
        eprintln!("seed {seed:?}: max difference {far}, positions at the draw {fallback}, duplicates {dup}");
    }
}

/// No preferred biome: each search fails, fallback on the drawn chunk, same answers.
#[test]
fn rings_fallback_without_preferred_biome() {
    let Some(w) = world_data() else { return };
    let mut dg = dim(w, Some(20261011));
    let sg = Arc::get_mut(dg.structures.as_mut().unwrap()).unwrap();
    let set = sg.sets.iter().position(|s| matches!(s.placement, Placement::Rings { .. })).unwrap();
    if let Placement::Rings { preferred, .. } = &mut sg.sets[set].placement {
        preferred.iter_mut().for_each(|b| *b = false);
    }
    let (sg, t, set) = parts(&dg);
    let Placement::Rings { jobs, .. } = &sg.sets[set].placement else { unreachable!() };
    let drawn: Vec<(i32, i32)> = jobs.jobs().iter().map(|&(x, z, _)| (x, z)).collect();
    assert_eq!(*sg.ring_positions_old(set, t), drawn);
    for &(x, z) in &drawn {
        assert!(sg.is_structure_chunk_with(set, x, z, t, true));
    }
    assert_eq!(*sg.ring_positions_lazy(set, t), drawn);
}

/// Construction: no noise computation; parallel generation of 1,000 chunks around
/// the spawn then of chunks near strongholds: each stronghold searched only once.
#[test]
fn rings_lazy_one_search_per_job() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(20261011));
    let (sg, t, set) = parts(&dg);
    assert_eq!(sg.ring_searches(), 0, "search at construction");
    let pool = rayon::ThreadPoolBuilder::new().num_threads(32).build().unwrap();
    let spawn: Vec<(i32, i32)> = (-16..16).flat_map(|x| (-16..16).map(move |z| (x, z))).take(1000).collect();
    pool.install(|| {
        use rayon::prelude::*;
        spawn.par_iter().for_each(|&(x, z)| {
            sg.is_structure_chunk_with(set, x, z, t, true);
        });
    });
    // No stronghold falls within 7 chunks of a 32 square around the origin.
    assert_eq!(sg.ring_searches(), 0, "searches launched far from any stronghold");
    let Placement::Rings { jobs, .. } = &sg.sets[set].placement else { unreachable!() };
    let near: Vec<(i32, i32)> = jobs.jobs()[..3]
        .iter()
        .flat_map(|&(x0, z0, _)| (-8..8).flat_map(move |dx| (-8..8).map(move |dz| (x0 + dx, z0 + dz))))
        .collect();
    pool.install(|| {
        use rayon::prelude::*;
        near.par_iter().for_each(|&(x, z)| {
            sg.is_structure_chunk_with(set, x, z, t, true);
        });
    });
    assert_eq!(sg.ring_searches(), 3, "searches for 3 neighbouring strongholds");
    pool.install(|| {
        use rayon::prelude::*;
        (0..64).into_par_iter().for_each(|_| {
            sg.ring_positions_lazy(set, t);
        });
    });
    assert_eq!(sg.ring_searches(), 128, "a single computation per stronghold");
}

/// Reentrancy: full computation launched from 32 pool tasks while other tasks ask
/// the question chunk by chunk; must finish (300 s safeguard).
#[test]
fn rings_lazy_reentrant_in_pool() {
    let Some(w) = world_data() else { return };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let dg = dim(w, Some(42));
        let (sg, t, set) = parts(&dg);
        let Placement::Rings { jobs, .. } = &sg.sets[set].placement else { unreachable!() };
        let pool = rayon::ThreadPoolBuilder::new().num_threads(32).build().unwrap();
        let out: Vec<usize> = pool.install(|| {
            use rayon::prelude::*;
            (0..64usize)
                .into_par_iter()
                .map(|i| {
                    if i % 2 == 0 {
                        sg.ring_positions_lazy(set, t).len()
                    } else {
                        let (x0, z0, _) = jobs.jobs()[i];
                        (x0 - 7..=x0 + 7)
                            .flat_map(|x| (z0 - 7..=z0 + 7).map(move |z| (x, z)))
                            .filter(|&(x, z)| sg.is_structure_chunk_with(set, x, z, t, true))
                            .count()
                    }
                })
                .collect()
        });
        let _ = tx.send((out, sg.ring_searches()));
    });
    let (out, searches) = rx.recv_timeout(std::time::Duration::from_secs(300)).expect("ring deadlock");
    assert!(out.iter().step_by(2).all(|&n| n == 128));
    assert!(out.iter().skip(1).step_by(2).all(|&n| n >= 1));
    assert_eq!(searches, 128);
}

/// Micro-bench: disk compound of the structures (starts + references) of 1,000 chunks around
/// the spawn, new world, at 1, 2, 4… threads up to the number of logical cores. Compare
/// `RUSTCRAFT_OPT_RINGS_LAZY=0` and `=1` (read once per process):
/// `cargo test --release -p rc-worldgen --lib structure::tests::bench_rings -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark"]
fn bench_rings_first_chunks() {
    use rayon::prelude::*;
    let Some(w) = world_data() else { return };
    let max = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut counts: Vec<usize> = std::iter::successors(Some(1usize), |n| Some(n * 2)).take_while(|&n| n <= max).collect();
    if counts.last() != Some(&max) {
        counts.push(max);
    }
    let chunks: Vec<(i32, i32)> = (-16..16).flat_map(|x| (-16..16).map(move |z| (x, z))).take(1000).collect();
    eprintln!("RUSTCRAFT_OPT_RINGS_LAZY={}", std::env::var("RUSTCRAFT_OPT_RINGS_LAZY").unwrap_or_else(|_| "default".into()));
    for &n in &counts {
        let dg = dim(w, Some(20261011));
        let sg = dg.structures.clone().unwrap();
        let pool = rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
        let t0 = std::time::Instant::now();
        let first = pool.install(|| {
            // First batch: 32 chunks, like the first send to the generator.
            chunks[..32].par_iter().for_each(|&(x, z)| {
                std::hint::black_box(dg.structures_nbt(x, z));
            });
            t0.elapsed()
        });
        pool.install(|| {
            chunks[32..].par_iter().for_each(|&(x, z)| {
                std::hint::black_box(dg.structures_nbt(x, z));
            });
        });
        let total = t0.elapsed();
        eprintln!(
            "{n:>3} threads: first batch {:>8.1} ms, 1,000 chunks {:>8.1} ms, stronghold searches {}",
            first.as_secs_f64() * 1e3,
            total.as_secs_f64() * 1e3,
            sg.ring_searches()
        );
    }
}

/// Survey: calls to the base height and answers served by the memo (repetitions) during the
/// disk compound of the structures of 1,024 chunks around the spawn, all threads.
/// Compare `RUSTCRAFT_OPT_BASEH_MEMO=0` and `=1`, `RUSTCRAFT_OPT_BASEH_LAZY=0` and `=1`:
/// `cargo test --release -p rc-worldgen --lib structure::tests::base_height_repeats -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark"]
fn base_height_repeats() {
    use rayon::prelude::*;
    let Some(w) = world_data() else { return };
    let chunks: Vec<(i32, i32)> = (-16..16).flat_map(|x| (-16..16).map(move |z| (x, z))).collect();
    for seed in [20261011, 1, -6_214_586_474_519_478_921] {
        let dg = dim(w, Some(seed));
        let t = dg.structure_terrain().expect("terrain");
        let t0 = std::time::Instant::now();
        chunks.par_iter().for_each(|&(x, z)| {
            std::hint::black_box(dg.structures_nbt(x, z));
        });
        let (calls, hits) = t.base_height_stats();
        eprintln!(
            "seed {seed}: {:.1} ms, {calls} calls, {hits} served by the memo (opts {:?})",
            t0.elapsed().as_secs_f64() * 1e3,
            t.opts
        );
    }
}

/// Old path in the pool: the race recomputes (survey for the bench, not a requirement).
#[test]
fn rings_old_path_duplicates_under_contention() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(1));
    let (sg, t, set) = parts(&dg);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(32).build().unwrap();
    pool.install(|| {
        use rayon::prelude::*;
        (0..32).into_par_iter().for_each(|_| {
            sg.ring_positions_old(set, t);
        });
    });
    eprintln!("old path, 32 threads: {} searches for 128 strongholds", sg.ring_searches());
}

pub(crate) fn nether(w: &WorldData, seed: i64) -> DimGen {
    let spec = GenSpec::Noise {
        settings: "minecraft:nether".into(),
        source: SourceSpec::MultiNoise("minecraft:nether".into()),
    };
    let mut dg = DimGen::new(w, &spec, "minecraft:the_nether", seed).unwrap();
    dg.enable_structures(w).unwrap();
    dg
}

/// Stable form of a list of starts (the full debug form goes through tables with random
/// hashing in the template elements).
pub(crate) fn stable(st: &[crate::structure::Start]) -> String {
    use crate::structure::Piece;
    let mut s = String::new();
    for x in st {
        s += &format!("[{} {},{} {:?}", x.structure, x.cx, x.cz, x.bbox);
        for p in &x.pieces {
            match p {
                Piece::Jigsaw(j) => {
                    s += &format!(
                        " J{:?} {} {:?} {:?} {:?} {}",
                        j.pos, j.ground_delta, j.rot, j.bbox, j.junctions, j.waterlog
                    )
                }
                Piece::Coded { id, bbox, .. } => s += &format!(" C{id} {bbox:?}"),
            }
        }
        s += "]";
    }
    s
}

/// Fields added to the piece compounds so that the game reads back the template, stronghold and
/// fortress pieces (the ruined portal's `Rotation` was written `Rot` before).
const ADDED_FOR_OFFICIAL_READER: [&str; 21] = [
    "Integrity",
    "BiomeType",
    "IsLarge",
    "Mirror",
    "VerticalPlacement",
    "Properties",
    "isBeached",
    "height_adjusted",
    "EntryDoor",
    "Left",
    "Right",
    "Type",
    "Source",
    "leftLow",
    "leftHigh",
    "rightLow",
    "rightHigh",
    "Tall",
    "Steps",
    "Chest",
    "Mob",
];

/// Disk compound seen without the fields of [`ADDED_FOR_OFFICIAL_READER`] only (as written before
/// they were added).
pub(crate) fn without_official_reader_fields(n: &rc_proto::nbt::Nbt) -> rc_proto::nbt::Nbt {
    use rc_proto::nbt::Nbt;
    match n {
        Nbt::Compound(f) => Nbt::Compound(
            legacy_piece_fields(f).iter().map(|(k, v)| (k.clone(), without_official_reader_fields(v))).collect(),
        ),
        Nbt::List(l) => Nbt::List(l.iter().map(without_official_reader_fields).collect()),
        o => o.clone(),
    }
}

/// Start as it was saved up to 26.3: its structure repeated in an `id`; and, a mistake of ours, a name
/// of its own for the first piece of a fortress.
fn former_start(name: &str, start: &mut rc_proto::nbt::Nbt) {
    use rc_proto::nbt::Nbt;
    let Nbt::Compound(fields) = start else { return };
    if name == "minecraft:fortress"
        && let Some((_, Nbt::List(pieces))) = fields.iter_mut().find(|(k, _)| k == "Children")
        && let Some(Nbt::Compound(first)) = pieces.first_mut()
        && let Some((_, id)) = first.iter_mut().find(|(k, _)| k == "id")
    {
        *id = Nbt::String("minecraft:nestart".into());
    }
    fields.insert(0, ("id".into(), Nbt::String(name.to_owned())));
}

/// Piece compound (it holds a box) seen without the fields of [`ADDED_FOR_OFFICIAL_READER`], and with
/// those the comparison with the game's own files corrected as they were: no depth for a mineshaft, the
/// direction of its crossing an integer, no facing for a template, the default liquid setting written.
fn legacy_piece_fields(f: &[(String, rc_proto::nbt::Nbt)]) -> Vec<(String, rc_proto::nbt::Nbt)> {
    use rc_proto::nbt::Nbt;
    let get = |key: &str| f.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    if get("BB").is_none() {
        let mut f = f.to_vec();
        if let Some((_, Nbt::Compound(starts))) = f.iter_mut().find(|(k, _)| k == "starts") {
            starts.iter_mut().for_each(|(name, start)| former_start(name, start));
        }
        return f;
    }
    let id = get("id").and_then(Nbt::as_str).unwrap_or_default().trim_start_matches("minecraft:");
    let of_template = get("Template").is_some();
    let mut f = f.to_vec();
    for (k, v) in &mut f {
        match (k.as_str(), &*v) {
            ("GD", _) if ["mscorridor", "mscrossing", "msstairs"].contains(&id) => *v = Nbt::Int(0),
            ("D", &Nbt::Byte(d)) if id == "mscrossing" => *v = Nbt::Int(i32::from(d)),
            ("O", Nbt::Int(2)) if of_template => *v = Nbt::Int(-1),
            _ => {}
        }
    }
    if let Some(at) = f.iter().position(|(k, _)| k == "junctions")
        && !f.iter().any(|(k, _)| k == "liquid_settings")
    {
        f.insert(at + 1, ("liquid_settings".into(), Nbt::String("apply_waterlogging".into())));
    }
    f.iter()
        .filter(|(k, _)| !ADDED_FOR_OFFICIAL_READER.contains(&k.as_str()))
        .map(|(k, v)| (if k == "Rotation" { "Rot".to_owned() } else { k.clone() }, v.clone()))
        .collect()
}

/// Disk compound seen as before G6-F19: without the fields added to the scattered and jigsaw pieces
/// (dimensions, height, flags, liquid settings), empty junctions, nor those added for the
/// official reader. Used to prove that the starts themselves have not moved.
fn legacy_view(n: &rc_proto::nbt::Nbt) -> rc_proto::nbt::Nbt {
    use rc_proto::nbt::Nbt;
    const ADDED: [&str; 17] = [
        "Width",
        "Height",
        "Depth",
        "HPos",
        "hasPlacedChest0",
        "hasPlacedChest1",
        "hasPlacedChest2",
        "hasPlacedChest3",
        "placedMainChest",
        "placedHiddenChest",
        "placedTrap1",
        "placedTrap2",
        "Witch",
        "Cat",
        "liquid_settings",
        "override_liquid_settings",
        "junctions",
    ];
    match n {
        Nbt::Compound(f) => Nbt::Compound(
            legacy_piece_fields(f)
                .iter()
                .filter(|(k, _)| k == "junctions" || !ADDED.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), if k == "junctions" { Nbt::List(Vec::new()) } else { legacy_view(v) }))
                .collect(),
        ),
        Nbt::List(l) => Nbt::List(l.iter().map(legacy_view).collect()),
        o => o.clone(),
    }
}

/// Fingerprint of the starts (types, pieces, boxes) of a square of
/// 2,000 blocks (125 × 125 chunks) and number of starts.
fn starts_digest_with(dg: &DimGen, legacy: bool) -> (u64, usize) {
    let sg = dg.structures.clone().expect("structures");
    let t = dg.structure_terrain().expect("terrain");
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut n = 0;
    for cx in -62..63 {
        for cz in -62..63 {
            let st = sg.starts(cx, cz, t, &dg.blocks);
            n += st.len();
            // Disk compound (starts and references), plus the stable form of the pieces.
            let nbt = dg.structures_nbt(cx, cz);
            let nbt = if legacy { legacy_view(&nbt) } else { nbt };
            for b in format!("{cx},{cz}:{};{nbt:?}", stable(&st)).bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    (h, n)
}

/// (seed, main world fingerprint, starts, Nether fingerprint, starts).
const EXPECTED_STARTS: [(i64, u64, usize, u64, usize); 3] = [
    (20261011, 0x9865810b7562e1b1, 139, 0xd081054f684115bc, 462),
    (1, 0x516cae3251dee064, 152, 0x181b29d3f38ad641, 552),
    (-4172144997902289642, 0x54a70f38ee068b4e, 169, 0xedd2e3c5cd1a05d8, 369),
];

/// Same fingerprints, full disk compound (fields of the scattered and jigsaw pieces of G6-F19,
/// fields the game reads back from the template, stronghold and fortress pieces). Retaken when
/// those fields were added, then when the comparison with the game's own files corrected some, then when
/// 26.4.1 dropped the `id` of the starts; the old view above, unchanged, proves nothing else moved.
const EXPECTED_STARTS_NBT: [(i64, u64, usize, u64, usize); 3] = [
    (20261011, 0xb9285b77f1fdea7e, 139, 0x211595e88f9d0715, 462),
    (1, 0x6d8a5001e4452939, 152, 0xeddcb4bc72a49487, 552),
    (-4172144997902289642, 0x8eea95e5225e3dec, 169, 0x59db2ca8d83ec5ab, 369),
];

/// Starts of a 2,000-block square, main world and Nether = values of the old code
/// (compound seen without the added fields), then full compound = stored values (taken on
/// Windows, checked there only).
#[test]
fn starts_match_stored_values() {
    if !cfg!(windows) {
        return;
    }
    let Some(w) = world_data() else { return };
    for (legacy, expected) in [(true, &EXPECTED_STARTS), (false, &EXPECTED_STARTS_NBT)] {
        let mut got = Vec::new();
        for &(seed, ..) in expected {
            let (a, na) = starts_digest_with(&dim(w, Some(seed)), legacy);
            let (b, nb) = starts_digest_with(&nether(w, seed), legacy);
            eprintln!("    ({seed}, 0x{a:016x}, {na}, 0x{b:016x}, {nb}),");
            got.push((seed, a, na, b, nb));
        }
        assert_eq!(got.as_slice(), expected.as_slice(), "starts differ from the stored values (old view {legacy})");
    }
}

/// Biome context kept per attempt = new context per point: same starts, chunk by
/// chunk, main world and Nether.
#[test]
fn genstart_ctx_matches_uncached() {
    let Some(w) = world_data() else { return };
    for &(seed, ..) in &EXPECTED_STARTS {
        for dg in [dim(w, Some(seed)), nether(w, seed)] {
            let sg = dg.structures.clone().unwrap();
            let t = dg.structure_terrain().unwrap();
            for cx in -62..63 {
                for cz in -62..63 {
                    let a = stable(&sg.compute_starts(cx, cz, t, &dg.blocks, false));
                    let b = stable(&sg.compute_starts(cx, cz, t, &dg.blocks, true));
                    assert_eq!(a, b, "seed {seed}, chunk ({cx}, {cz})");
                }
            }
        }
    }
}

/// 32 threads, each chunk of a 64 × 64 square requested twice: a single `Arc` per chunk,
/// a single empty list for all; then the disk compound = that of the old code (stored values on
/// Windows, elsewhere a generator walked by this thread alone).
#[test]
fn starts_parallel_share_one_arc() {
    use rayon::prelude::*;
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(20261011));
    let sg = dg.structures.clone().unwrap();
    let t = dg.structure_terrain().unwrap();
    let mut list: Vec<(i32, i32)> = (-32..32).flat_map(|x| (-32..32).map(move |z| (x, z))).collect();
    let back: Vec<(i32, i32)> = list.iter().rev().copied().collect();
    list.extend(back);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(32).build().unwrap();
    let got: Vec<((i32, i32), super::Starts)> =
        pool.install(|| list.par_iter().map(|&(x, z)| ((x, z), sg.starts_with(x, z, t, &dg.blocks, true, true))).collect());
    let mut first: hashbrown::HashMap<(i32, i32), super::Starts> = hashbrown::HashMap::new();
    let mut empties = hashbrown::HashSet::new();
    for (k, v) in got {
        if v.is_empty() {
            empties.insert(Arc::as_ptr(&v) as usize);
        }
        let f = first.entry(k).or_insert_with(|| v.clone());
        assert!(Arc::ptr_eq(f, &v), "two lists for the chunk {k:?}");
    }
    assert_eq!(empties.len(), 1, "distinct empty lists");
    let expected = if cfg!(windows) {
        (EXPECTED_STARTS[0].1, EXPECTED_STARTS[0].2)
    } else {
        starts_digest_with(&dim(w, Some(20261011)), true)
    };
    assert_eq!(starts_digest_with(&dg, true), expected);
}

/// A start computation that panics leaves its thread free to try again: the second list goes to
/// the cache, where every later request finds it. (The computing thread kept its name after the
/// panic: it took its own new request for one nested in the failed computation, and never stored
/// the list.)
#[test]
fn a_failed_start_computation_is_stored_once_its_thread_retries() {
    let Some(w) = world_data() else { return };
    let mut dg = dim(w, Some(SEEDS[0]));
    Arc::get_mut(dg.structures.as_mut().unwrap()).unwrap().starts_computed_once = true;
    let sg = parts(&dg).0;
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        sg.computed_once(7, 7, || panic!("computation failed (expected by the test)"), Arc::clone)
    }));
    assert!(failed.is_err(), "the failed computation did not propagate");
    let list: super::Starts = Arc::new(Vec::new());
    let got = sg.computed_once(7, 7, || list.clone(), Arc::clone);
    assert!(Arc::ptr_eq(&got, &list), "another list than the one computed");
    let kept = sg.computed_once(7, 7, || unreachable!("already in the cache"), Arc::clone);
    assert!(Arc::ptr_eq(&kept, &list), "the cache did not keep the list of the second try");
}

/// A shipwreck saved while another thread adjusts its height: the compound holds the piece as it
/// was before or after, never the old height next to the flag saying it is the final one (read
/// back after a restart, the rest of the wreck would be placed at that height).
#[test]
fn a_shipwreck_saved_during_its_height_adjustment_is_never_half_written() {
    use crate::structure::Piece;
    use crate::structure_coded::CodedPiece;
    use crate::structure_templ::{TKind, TemplPiece};
    use rc_proto::nbt::Nbt;
    use std::sync::{Barrier, Mutex};
    const DRAWN: [i32; 3] = [16, 90, -32];
    const PLACED_Y: i32 = 41;
    let tp = Arc::new(TemplPiece {
        location: "minecraft:shipwreck/with_mast".into(),
        pos: Mutex::new(DRAWN),
        mirror: crate::template::Mirror::None,
        rot: crate::template::Rot::None,
        pivot: [4, 0, 15],
        procs: Arc::default(),
        kind: TKind::Shipwreck { beached: true, adjusted: Mutex::new(false) },
    });
    let bbox = crate::template::BBox::new(DRAWN, [24, 98, -5]);
    let piece = Piece::Coded { id: "shipwreck", bbox, data: Arc::new(CodedPiece::Template(tp.clone())) };
    let TKind::Shipwreck { adjusted, .. } = &tp.kind else { unreachable!() };
    let start = Barrier::new(2);
    // Every round holds whatever the order of the two threads: more rounds only cross them in
    // more ways.
    for round in 0..2_000 {
        *adjusted.lock().unwrap() = false;
        *tp.pos.lock().unwrap() = DRAWN;
        let saved = std::thread::scope(|scope| {
            scope.spawn(|| {
                // The steps of the placement: the flag is held from the measure to the end.
                let mut flag = adjusted.lock().unwrap();
                start.wait();
                std::thread::yield_now();
                tp.pos.lock().unwrap()[1] = PLACED_Y;
                *flag = true;
            });
            start.wait();
            crate::structure_nbt::piece_nbt(&piece)
        });
        let int =
            |k: &str| saved.get(k).and_then(Nbt::as_i64).unwrap_or_else(|| panic!("field {k} missing: {saved:?}"));
        let Some(Nbt::IntArray(bb)) = saved.get("BB") else { panic!("BB missing: {saved:?}") };
        let written = (int("height_adjusted"), int("TPY"), bb[1]);
        assert!(
            [(0, i64::from(DRAWN[1]), DRAWN[1]), (1, i64::from(PLACED_Y), PLACED_Y)].contains(&written),
            "round {round}: flag, height and box of two instants: {written:?}"
        );
    }
}

/// Desert pyramid placed chunk by chunk: its 83 positions of buried sand are kept once, not once
/// more for each chunk it covers (the start stays in the cache for the session).
#[test]
fn a_pyramid_keeps_its_sand_positions_once() {
    use crate::decor_region::DecoChunk;
    use crate::structure::Piece;
    use crate::structure_coded::CodedPiece;
    use crate::structure_scattered::SKind;
    let Some(w) = world_data() else { return };
    let dg = single_biome(w, SEEDS[0], "minecraft:desert");
    let defs = &dg.structures.as_ref().unwrap().defs;
    let start = (-100..100)
        .flat_map(|x| (-100..100).map(move |z| (x, z)))
        .find_map(|(x, z)| {
            dg.structure_starts(x, z).iter().find(|s| defs[s.structure].id == "minecraft:desert_pyramid").cloned()
        })
        .expect("a desert pyramid in a desert world");
    let (min, max) = (start.bbox.min, start.bbox.max);
    let (x0, z0, x1, z1) = (min[0] >> 4, min[2] >> 4, max[0] >> 4, max[2] >> 4);
    let around: Vec<(i32, i32)> = (x0 - 1..=x1 + 1).flat_map(|x| (z0 - 1..=z1 + 1).map(move |z| (x, z))).collect();
    let mut cache = crate::terrain::BiomeCache::default();
    dg.prepare_biomes(&mut cache, &around);
    let mut chunks: hashbrown::HashMap<(i32, i32), DecoChunk> =
        around.iter().map(|&(x, z)| ((x, z), dg.terrain(x, z, &cache, None))).collect();
    let mut covered = 0;
    for x in x0..=x1 {
        for z in z0..=z1 {
            let mut region: Vec<DecoChunk> =
                (0..9).map(|i| chunks.remove(&(x + i % 3 - 1, z + i / 3 - 1)).expect("neighbouring terrain")).collect();
            let mut each = region.iter_mut();
            dg.decorate(std::array::from_fn(|_| each.next().unwrap()));
            chunks.extend(region.into_iter().map(|c| ((c.cx, c.cz), c)));
            covered += 1;
        }
    }
    assert!(covered > 1, "a pyramid in one chunk only: pointless check");
    let Some(Piece::Coded { data, .. }) = start.pieces.first() else { panic!("pyramid piece") };
    let CodedPiece::Scattered(piece) = &**data else { panic!("pyramid piece") };
    let state = piece.state.lock().unwrap();
    let SKind::Pyramid { sand, .. } = &state.kind else { panic!("pyramid piece") };
    assert!(state.hpos >= 0, "pyramid not placed");
    assert_eq!(sand.len(), 83, "positions kept after {covered} chunks");
}

/// Stable form of the references of a chunk.
pub(crate) fn refs_stable(r: &super::References) -> String {
    r.iter().map(|(s, l)| format!("{s}:{}", l.iter().map(|v| stable(v)).collect::<Vec<_>>().join("|"))).collect()
}

/// Reference prefilter: same references as without, chunk by chunk (48 × 48 square,
/// main world and Nether, two seeds), and fewer entries in the start cache.
#[test]
fn references_prefilter_matches_full() {
    let Some(w) = world_data() else { return };
    for seed in [20261011, -4172144997902289642] {
        for mk in [dim as fn(&WorldData, Option<i64>) -> DimGen, |w, s| nether(w, s.unwrap())] {
            let (a, b) = (mk(w, Some(seed)), mk(w, Some(seed)));
            let (sa, sb) = (a.structures.clone().unwrap(), b.structures.clone().unwrap());
            let (ta, tb) = (a.structure_terrain().unwrap(), b.structure_terrain().unwrap());
            let mut refs = 0;
            for cx in -24..24 {
                for cz in -24..24 {
                    let ra = sa.references_with(cx, cz, ta, &a.blocks, ReferencePaths::UNFILTERED);
                    let rb = sb.references_with(cx, cz, tb, &b.blocks, ReferencePaths::PER_CHUNK);
                    refs += ra.len();
                    assert_eq!(refs_stable(&ra), refs_stable(&rb), "seed {seed}, chunk ({cx}, {cz})");
                }
            }
            let (na, nb) = (sa.starts.chunks().len(), sb.starts.chunks().len());
            eprintln!("seed {seed}: {refs} references, cache entries {na} without prefilter, {nb} with");
            assert!(refs > 0, "no reference: pointless test");
            assert!(nb < na, "the prefilter avoids no entry");
        }
    }
}

/// Every biome list the game data can ask for: the `biomes` of each structure, the preferred
/// biomes of each ring set, and each biome tag asked alone.
fn biome_list_specs(d: &crate::decor_data::DecorData) -> Vec<Option<crate::json::Json>> {
    use crate::json::Json;
    let mut specs = Vec::new();
    for id in d.ids("structure") {
        specs.push(d.json("structure", &id).ok().and_then(|j| j.get("biomes").cloned()));
    }
    for id in d.ids("structure_set") {
        specs.push(d.json("structure_set", &id).ok().and_then(|j| j.get("placement")?.get("preferred_biomes").cloned()));
    }
    for tag in d.ids("tags_worldgen_biome") {
        specs.push(Some(Json::Str(format!("#{tag}"))));
    }
    specs
}

/// Biome lists through the kept tag files = through `biome_set`, list by list, for the biome
/// names of the main world and of the Nether, each list asked twice (the second time everything
/// comes from what was kept).
#[test]
fn biome_lists_with_kept_tags_match_biome_set() {
    let Some(w) = world_data() else { return };
    let specs = biome_list_specs(&w.decor);
    for dg in [dim(w, Some(1)), nether(w, 1)] {
        let mut kept = super::BiomeLists::new(&w.decor, &dg.biome_names, true);
        let (mut biomes, mut tags_inside_tags) = (0, 0);
        for pass in 0..2 {
            for spec in &specs {
                let expected = super::biome_set(&w.decor, spec.as_ref(), &dg.biome_names);
                assert_eq!(kept.resolve(spec.as_ref()), expected, "{}, pass {pass}, list {spec:?}", dg.dimension);
                biomes += expected.iter().filter(|b| **b).count();
            }
        }
        for entries in kept.tag_entries.values().flatten() {
            tags_inside_tags += format!("{entries:?}").matches("\"#").count();
        }
        eprintln!("{}: {} lists, {biomes} biomes set, {tags_inside_tags} tags inside tags", dg.dimension, specs.len());
        assert!(biomes > 0 && tags_inside_tags > 0, "{}: nothing resolved, or no tag inside a tag", dg.dimension);
    }
}

/// Same on hand-written tags: two tags that include each other, a tag that does not exist, an
/// entry written as an object, lists inside lists, an unknown biome, and a name listed twice
/// (its first index wins).
#[test]
fn biome_lists_with_kept_tags_match_on_odd_tags() {
    use crate::json::Json;
    let mut d = crate::decor_data::DecorData::default();
    d.insert("tags_worldgen_biome/test:a", r##"{"values":["test:one","#test:b",{"id":"test:two","required":false}]}"##.into());
    d.insert("tags_worldgen_biome/test:b", r##"{"values":[["test:three",["#test:a"]],"#test:missing","test:unknown"]}"##.into());
    d.insert("tags_worldgen_biome/test:empty", r#"{"replace":false}"#.into());
    let names: Vec<String> = ["test:one", "test:two", "test:three", "test:four", "test:two"].map(String::from).to_vec();
    let text = |s: &str| Some(Json::Str(s.to_owned()));
    let specs = [
        text("#test:a"),
        text("#test:b"),
        text("#test:empty"),
        text("#test:missing"),
        text("test:four"),
        Some(Json::Arr(vec![Json::Str("#test:b".into()), Json::Str("test:four".into())])),
        None,
    ];
    let mut kept = super::BiomeLists::new(&d, &names, true);
    for spec in specs.iter().chain(&specs) {
        assert_eq!(kept.resolve(spec.as_ref()), super::biome_set(&d, spec.as_ref(), &names), "list {spec:?}");
    }
    // What the lists must be, written out: a wrong walk shared by both paths would be seen here.
    assert_eq!(kept.resolve(specs[0].as_ref()), [true, true, true, false, false]);
    assert_eq!(kept.resolve(specs[5].as_ref()), [true, true, true, true, false]);
    assert_eq!(kept.resolve(specs[3].as_ref()), [false; 5]);
}

/// Micro-bench of the biome lists of a structure generator (main world): all the lists through
/// `biome_set` against the kept tag files, and the whole construction of the structure generator
/// both ways. One thread (the construction is sequential), best of 9.
/// `cargo test --release -p rc-worldgen --lib bench_biome_lists -- --ignored --nocapture --test-threads=1`.
#[test]
#[ignore = "benchmark"]
fn bench_biome_lists_of_a_generator() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(1));
    let specs = biome_list_specs(&w.decor);
    let best_millis = |work: &dyn Fn()| {
        (0..9)
            .map(|_| {
                let started = std::time::Instant::now();
                work();
                started.elapsed().as_secs_f64() * 1e3
            })
            .fold(f64::INFINITY, f64::min)
    };
    let lists = |kept: bool| {
        let mut biome_lists = super::BiomeLists::new(&w.decor, &dg.biome_names, kept);
        for spec in &specs {
            std::hint::black_box(biome_lists.resolve(spec.as_ref()));
        }
    };
    eprintln!("{} biome lists: biome_set {:.3} ms, kept tag files {:.3} ms", specs.len(), best_millis(&|| lists(false)), best_millis(&|| lists(true)));
    eprintln!(
        "(the switch RUSTCRAFT_OPT_BIOME_TAG_CACHE={} of this process) whole structure generator: {:.2} ms",
        std::env::var("RUSTCRAFT_OPT_BIOME_TAG_CACHE").unwrap_or_else(|_| "default".into()),
        best_millis(&|| {
            let built = StructureGen::new(&w.decor, &w.blocks, w.templates.clone(), w.proc_lists(), &dg.biome_names, 1, false);
            std::hint::black_box(built.is_ok());
        })
    );
}

/// Single-biome world: the game does not walk the ±112 square around a ring point there. When
/// strongholds accept the biome, each lands on a block drawn in the square (x then z, with the
/// stronghold's own generator); otherwise it stays on its ring point. Walking the square instead
/// kept a quart corner chosen by reservoir sampling: other chunks for most strongholds.
#[test]
fn single_biome_rings_draw_a_block_of_the_square() {
    let Some(w) = world_data() else { return };
    for (biome, accepted) in [("minecraft:plains", true), ("minecraft:ocean", false)] {
        let dg = single_biome(w, 12345, biome);
        let (sg, t, set) = parts(&dg);
        let Placement::Rings { jobs, .. } = &sg.sets[set].placement else { unreachable!() };
        let positions = sg.ring_positions(set, t);
        let mut moved = 0;
        for (i, &(x0, z0, fork)) in jobs.jobs().iter().enumerate() {
            let expected = if accepted {
                let mut rng = crate::decor_rng::DecoRng::legacy(fork);
                let x = 16 * x0 + 8 - 112 + rng.next_int_bounded(225);
                let z = 16 * z0 + 8 - 112 + rng.next_int_bounded(225);
                (x >> 4, z >> 4)
            } else {
                (x0, z0)
            };
            moved += usize::from(expected != (x0, z0));
            assert_eq!(positions[i], expected, "{biome}: stronghold {i}");
        }
        assert_eq!(moved > 0, accepted, "{biome}: {moved} strongholds off their ring point");
    }
}

/// A set impossible in the dimension still excludes: in a grove world (outposts possible,
/// villages not) and in a flat world whose list keeps the outposts only, the game refuses an
/// outpost within 10 chunks of a village grid chunk, so the outposts land exactly where the main
/// world puts them, through the chunk-by-chunk test and through the reference window. Without the
/// village set kept for the exclusion zone, the refused outposts came back.
#[test]
fn exclusion_zone_sees_a_set_impossible_in_the_dimension() {
    let Some(w) = world_data() else { return };
    let outposts =
        |sg: &StructureGen| sg.sets.iter().position(|s| s.id == "minecraft:pillager_outposts").expect("outposts");
    let normal = dim(w, Some(12345));
    let (ns, nt) = (normal.structures.clone().unwrap(), normal.structure_terrain().unwrap());
    let flat_outposts =
        FlatSpec { structure_overrides: Some(vec!["minecraft:pillager_outposts".into()]), ..FlatSpec::classic() };
    let mut flat = DimGen::new(w, &GenSpec::Flat(flat_outposts), "minecraft:overworld", 12345).unwrap();
    flat.enable_structures(w).unwrap();
    for (name, world) in [("grove", single_biome(w, 12345, "minecraft:grove")), ("flat", flat)] {
        let (sg, t) = (world.structures.clone().unwrap(), world.structure_terrain().unwrap());
        assert!(!sg.sets.iter().any(|s| s.id == "minecraft:villages"), "{name}: villages possible");
        let (mine, theirs) = (outposts(&sg), outposts(&ns));
        let mut placed = 0;
        for x in -160..160 {
            for z in -160..160 {
                let expected = ns.is_structure_chunk(theirs, x, z, nt);
                assert_eq!(sg.is_structure_chunk(mine, x, z, t), expected, "{name}: outpost chunk ({x}, {z})");
                if expected {
                    placed += 1;
                    let window = sg.candidate_window(x, z, t, sg.reference_paths);
                    assert!(window.contains(x, z), "{name}: outpost chunk ({x}, {z}) missing from its window");
                }
            }
        }
        // Chunks where the outpost grid falls but a village grid chunk is too close.
        let refused = refused_outposts(&ns, theirs, nt);
        for &(x, z) in &refused {
            let window = sg.candidate_window(x, z, t, sg.reference_paths);
            assert_eq!(window.contains(x, z), sg.any_structure_chunk(x, z, t), "{name}: refused chunk ({x}, {z})");
        }
        eprintln!("{name}: {placed} outposts placed, {} refused near a village", refused.len());
        assert!(!refused.is_empty(), "{name}: no outpost refused, test without effect");
    }
}

/// Chunks of the ±160 square where the outpost grid and its frequency say yes but the main
/// world's exclusion zone says no.
fn refused_outposts(sg: &StructureGen, outposts: usize, t: &TerrainGenerator) -> Vec<(i32, i32)> {
    let Placement::Random { spacing, separation, salt, frequency, reducer, triangular: false, .. } =
        &sg.sets[outposts].placement
    else {
        panic!("outposts spread linearly at random")
    };
    let mut refused = Vec::new();
    for x in -160..160i32 {
        for z in -160..160i32 {
            let (gx, gz) = (x.div_euclid(*spacing), z.div_euclid(*spacing));
            let mut rng = crate::decor_rng::DecoRng::legacy(0);
            rng.set_seed(
                i64::from(gx)
                    .wrapping_mul(341873128712)
                    .wrapping_add(i64::from(gz).wrapping_mul(132897987541))
                    .wrapping_add(sg.seed)
                    .wrapping_add(i64::from(*salt)),
            );
            let (ox, oz) = (rng.next_int_bounded(spacing - separation), rng.next_int_bounded(spacing - separation));
            let on_grid = (gx * spacing + ox, gz * spacing + oz) == (x, z);
            if on_grid && sg.reduce(*reducer, *salt, x, z, *frequency) && !sg.is_structure_chunk(outposts, x, z, t) {
                refused.push((x, z));
            }
        }
    }
    refused
}
