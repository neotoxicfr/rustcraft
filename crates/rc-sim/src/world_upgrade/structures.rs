//! The structures of worlds older than 1.13. Where each one starts was kept beside the chunks, in a
//! file per type of structure (`data/Temple.dat`...), and later versions copied it into a chunk when
//! they read that chunk. The game's rule of 1493 copies everything at once, before other rules
//! delete these files: the start into its chunk, and a reference to that chunk into every chunk the
//! structure may reach. A chunk the world does not have gets nothing.

use std::collections::BTreeMap;
use std::fmt::Display;

use rayon::prelude::*;
use rc_datafix::{FileKind, SavedData};
use rc_proto::nbt::Nbt;

use super::{Operation, Progress, Upgrade, UpgradeError, Work, converted, take};
use crate::nbtio::{self, set};
use crate::region::{self, RegionFile, Unreadable};

/// The old structure index into the chunks.
pub(super) const STRUCTURE_INDEX: &[Operation] = &[Operation::Run(store_in_chunks)];

/// The files read, and the region folder of their dimension: most versions kept them all in the `data`
/// folder of the world, some those of a dimension in its own. Village starts are not read, as in the
/// game: they are lost.
const INDEXES: [(&[&str], &str); 3] = [
    (&["data/Monument", "data/Stronghold", "data/Mineshaft", "data/Temple", "data/Mansion"], "region"),
    (&["data/Fortress", "DIM-1/data/Fortress"], "DIM-1/region"),
    (&["data/EndCity", "DIM1/data/EndCity"], "DIM1/region"),
];

/// How far from its start a structure is referred to, in chunks.
const REACH: i32 = 8;

/// Chunks of a region converted side by side, and in memory at once.
const BATCH: usize = 64;

/// Position of a chunk.
type At = (i32, i32);

/// Region by region, the chunks that have something to receive.
type Regions = BTreeMap<At, BTreeMap<At, Found>>;

/// What the index says of a chunk, by structure identifier.
#[derive(Default)]
struct Found {
    /// The structure that starts there, as its file has it.
    starts: BTreeMap<String, Nbt>,
    /// Packed positions of the chunks where those that may reach it start.
    references: BTreeMap<String, Vec<i64>>,
}

fn store_in_chunks(upgrade: &mut Upgrade<'_>) -> Result<(), UpgradeError> {
    // All the game takes from it is the overworld's generator, for the conversion of the chunks;
    // no rule up to 1493 asks for it. What is left: nothing changes without a `level.dat`.
    if upgrade.read_level()?.is_none() {
        return Ok(());
    }
    upgrade.progress.set_work(Work::LegacyStructures);
    // Every dimension is counted before the first chunk changes.
    let mut dimensions = Vec::new();
    for (names, folder) in INDEXES {
        let mut regions = Regions::new();
        for name in names {
            let index = upgrade.read_saved_data(&format!("{name}.dat"), SavedData::StructureFeatureIndices)?;
            if let Some(index) = index {
                read_index(index, &mut regions);
            }
        }
        upgrade.progress.add_total(regions.values().map(|chunks| chunks.len() as u32).sum());
        dimensions.push((folder, regions));
    }
    let (progress, version) = (upgrade.progress, upgrade.version);
    for (folder, regions) in dimensions {
        for (region, chunks) in regions {
            progress.check_canceled()?;
            let count = chunks.len() as u32;
            let edit = |file: &mut RegionFile| edit_chunks(file, chunks, version, progress);
            if !upgrade.tree.edit_region(folder, region, edit)? {
                progress.finish(count);
            }
        }
    }
    Ok(())
}

/// Adds the structures of a file, given the content of its `data`.
fn read_index(index: Nbt, regions: &mut Regions) {
    let Some(Nbt::Compound(starts)) = take(index, "Features") else { return };
    for (_, mut start) in starts {
        let (cx, cz) = (coordinate(&start, "ChunkX"), coordinate(&start, "ChunkZ"));
        // The four structures of `Temple.dat` are told apart by their first piece.
        let piece = nbtio::list(start.get("Children")).first().and_then(|piece| piece.get("id")?.as_str());
        let temple = match piece {
            Some("Iglu") => Some("Igloo"),
            Some("TeDP") => Some("Desert_Pyramid"),
            Some("TeJP") => Some("Jungle_Pyramid"),
            Some("TeSH") => Some("Swamp_Hut"),
            _ => None,
        };
        if let Some(id) = temple {
            set(&mut start, "id", Nbt::String(id.into()));
        }
        let Some(id) = start.get("id").and_then(Nbt::as_str).map(str::to_owned) else { continue };
        // Nothing is around a position less than 8 chunks from the end of the integers, as in the
        // game. At 8 exactly the game never finishes; this does.
        let around = |c: i32| c.wrapping_sub(REACH)..=c.wrapping_add(REACH);
        for x in around(cx) {
            for z in around(cz) {
                // Once each: two files, or two places of one, may hold the same start.
                let references = found(regions, (x, z)).references.entry(id.clone()).or_default();
                if !references.contains(&packed((cx, cz))) {
                    references.push(packed((cx, cz)));
                }
            }
        }
        found(regions, (cx, cz)).starts.insert(id, start);
    }
}

/// A position kept in a start: the low 32 bits of a long, a decimal cut towards zero, 0 when it is
/// not a number.
fn coordinate(start: &Nbt, key: &str) -> i32 {
    match start.get(key) {
        Some(Nbt::Float(v)) => *v as i32,
        Some(Nbt::Double(v)) => *v as i32,
        value => value.and_then(Nbt::as_i64).unwrap_or(0) as i32,
    }
}

fn found(regions: &mut Regions, (cx, cz): At) -> &mut Found {
    regions.entry((cx >> 5, cz >> 5)).or_default().entry((cx, cz)).or_default()
}

/// x in the low half, z in the high one.
fn packed((cx, cz): At) -> i64 {
    (i64::from(cz) << 32) | i64::from(cx as u32)
}

/// Gives the chunks of a region what was found for them, converted to `version` first.
fn edit_chunks(
    file: &mut RegionFile,
    chunks: BTreeMap<At, Found>,
    version: i32,
    progress: &Progress,
) -> Result<(), UpgradeError> {
    let mut chunks = chunks.into_iter().peekable();
    while chunks.peek().is_some() {
        progress.check_canceled()?;
        let mut count = 0;
        let mut present = Vec::new();
        for (at, found) in chunks.by_ref().take(BATCH) {
            count += 1;
            if let Some(bytes) = read_chunk(file, at)? {
                present.push((at, found, bytes));
            }
        }
        let changed: Result<Vec<_>, UpgradeError> = present
            .into_par_iter()
            .map(|(at, found, bytes)| with_structures(at, &bytes, found, version).map(|stream| (at, stream)))
            .collect();
        for ((cx, cz), stream) in changed? {
            file.write_compressed(region::local_index(cx, cz), cx, cz, &stream).map_err(|e| stopped_by((cx, cz), e))?;
        }
        progress.finish(count);
    }
    Ok(())
}

/// The NBT of a chunk; `None` when there is none for the game.
fn read_chunk(file: &mut RegionFile, (cx, cz): At) -> Result<Option<Vec<u8>>, UpgradeError> {
    match file.read(region::local_index(cx, cz), cx, cz) {
        Ok(chunk) => Ok(chunk),
        // The file was read whole just before, for its copy: these are a head cut by the end of the
        // file, a missing external file, a wrong length or an unknown compression. The chunk stays
        // as it is.
        Err(Unreadable::Io(_) | Unreadable::Truncated | Unreadable::NoExternal | Unreadable::Compression(_)) => Ok(None),
        // Like the game, one damaged chunk in reach of an old structure stops the whole upgrade.
        Err(e @ (Unreadable::Inflate(_) | Unreadable::Damaged(_))) => Err(stopped_by((cx, cz), e)),
    }
}

/// The compressed stream of a chunk converted to `version`, its structures added: an entry the
/// chunk already has for one of them is replaced, not merged.
fn with_structures(at: At, bytes: &[u8], found: Found, version: i32) -> Result<Vec<u8>, UpgradeError> {
    let mut chunk = nbtio::parse_root(bytes).map_err(|e| stopped_by(at, e))?;
    let from = rc_datafix::data_version(&chunk, FileKind::Chunk);
    let outcome = nbtio::upgrade_to(FileKind::Chunk, &mut chunk, from, version);
    converted(outcome).map_err(|e| match e {
        UpgradeError::Unexpected(reason) => stopped_by(at, reason),
        other => other,
    })?;
    // A chunk of version 2842 or later has no `Level` any more, and gets one all the same: nothing
    // reads it.
    let mut level = take_compound(&mut chunk, "Level");
    let mut structures = take_compound(&mut level, "Structures");
    let mut starts = take_compound(&mut structures, "Starts");
    for (id, start) in found.starts {
        set(&mut starts, &id, start);
    }
    let mut references = take_compound(&mut structures, "References");
    for (id, chunks) in found.references {
        set(&mut references, &id, Nbt::LongArray(chunks));
    }
    set(&mut structures, "Starts", starts);
    set(&mut structures, "References", references);
    set(&mut level, "Structures", structures);
    set(&mut chunk, "Level", level);
    Ok(nbtio::zlib(&nbtio::encode_root(&chunk)))
}

/// A field, left empty in its holder until it is put back; an empty compound when it is not one.
fn take_compound(holder: &mut Nbt, key: &str) -> Nbt {
    let empty = Nbt::Compound(Vec::new());
    match nbtio::get_mut(holder, key) {
        Some(field @ Nbt::Compound(_)) => std::mem::replace(field, empty),
        _ => empty,
    }
}

fn stopped_by((cx, cz): At, reason: impl Display) -> UpgradeError {
    UpgradeError::Unexpected(format!("chunk {cx} {cz}: {reason}"))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::super::tests::compound;
    use super::super::tree::Tree;
    use super::*;

    /// Version the rule converts to here: one this crate converts to from [`OLD`], with no rule in
    /// between. The chunks and files of the tests then change only by what this module does.
    const TARGET: i32 = 4950;
    const OLD: i32 = 4903;

    fn text(t: &str) -> Nbt {
        Nbt::String(t.into())
    }

    /// The start of a structure in chunk (`cx`, `cz`), its only piece being a `piece`.
    fn start(id: &str, (cx, cz): At, piece: &str) -> Nbt {
        let piece = compound(&[("id", text(piece)), ("O", Nbt::Int(2))]);
        compound(&[
            ("id", text(id)),
            ("ChunkX", Nbt::Int(cx)),
            ("ChunkZ", Nbt::Int(cz)),
            ("Children", Nbt::List(vec![piece])),
            ("mod", Nbt::Byte(1)),
        ])
    }

    /// A world folder with a `level.dat` and nothing else.
    fn world(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rc-upgrade-structures-{tag}-{}", std::process::id()));
        let world = rc_testdata::scratch(dir);
        std::fs::create_dir_all(world.join("data")).unwrap();
        write_dat(&world.join("level.dat"), &compound(&[("Data", compound(&[("DataVersion", Nbt::Int(OLD))]))]));
        world
    }

    fn write_dat(path: &Path, root: &Nbt) {
        std::fs::write(path, nbtio::gzip(&nbtio::encode_root(root))).unwrap();
    }

    /// Writes `data/<name>.dat`. The keys of the features are not used, so any will do.
    fn write_index(world: &Path, name: &str, starts: &[Nbt]) {
        let starts = starts.iter().enumerate().map(|(i, start)| (format!("key {i}"), start.clone())).collect();
        let data = compound(&[("Features", Nbt::Compound(starts))]);
        let root = compound(&[("DataVersion", Nbt::Int(OLD)), ("data", data)]);
        write_dat(&world.join(format!("data/{name}.dat")), &root);
    }

    fn write_chunk(world: &Path, folder: &str, (cx, cz): At, chunk: &Nbt) {
        let path = world.join(folder).join(region::region_name(cx, cz));
        let mut file = RegionFile::open_or_create(&path).unwrap();
        file.write(region::local_index(cx, cz), cx, cz, &nbtio::encode_root(chunk)).unwrap();
        file.close().unwrap();
    }

    /// A chunk with nothing but its version.
    fn plain(version: i32) -> Nbt {
        compound(&[("DataVersion", Nbt::Int(version))])
    }

    /// The chunk [`plain`] becomes with these starts and these references.
    fn filled(starts: &[(&str, Nbt)], references: &[(&str, &[i64])]) -> Nbt {
        let references: Vec<_> = references.iter().map(|(id, at)| (*id, Nbt::LongArray(at.to_vec()))).collect();
        let structures = compound(&[("Starts", compound(starts)), ("References", compound(&references))]);
        compound(&[("DataVersion", Nbt::Int(TARGET)), ("Level", compound(&[("Structures", structures)]))])
    }

    /// Runs the rule on a world and gives the tree it leaves.
    fn run(world: &Path, progress: &Progress) -> Result<Tree, UpgradeError> {
        let work = world.join("filefix");
        std::fs::create_dir(&work).unwrap();
        let mut upgrade = Upgrade { tree: Tree::of_world(world, &work)?, progress, version: TARGET };
        store_in_chunks(&mut upgrade)?;
        Ok(upgrade.tree)
    }

    fn chunk(tree: &mut Tree, folder: &str, (cx, cz): At) -> Option<Nbt> {
        let mut chunk = None;
        let read = |file: &mut RegionFile| {
            chunk = file.read(region::local_index(cx, cz), cx, cz).unwrap();
            Ok(())
        };
        tree.edit_region(folder, (cx >> 5, cz >> 5), read).unwrap();
        chunk.map(|bytes| nbtio::parse_root(&bytes).unwrap())
    }

    fn counts(progress: &Progress) -> (u32, u32) {
        (progress.work_operations.done(), progress.work_operations.total())
    }

    #[test]
    fn temples_reach_the_chunks_around() {
        let world = world("temples");
        let temples = [("TeDP", (40, -3)), ("TeSH", (100, 100)), ("Iglu", (-1, 2)), ("TeJP", (-40, 2))];
        write_index(&world, "Temple", &temples.map(|(piece, at)| start("Temple", at, piece)));
        // The start, 8 chunks away on both sides (one in another region), 9 chunks away.
        let near = [(40, -3), (48, -11), (40, 5)];
        for at in near.into_iter().chain([(49, -3), (40, 6), (100, 100), (-1, 2), (-40, 2)]) {
            write_chunk(&world, "region", at, &plain(OLD));
        }
        let progress = Progress::default();
        let mut tree = run(&world, &progress).unwrap();

        let pyramid = start("Desert_Pyramid", (40, -3), "TeDP");
        let reference: &[(&str, &[i64])] = &[("Desert_Pyramid", &[-12_884_901_848])];
        assert_eq!(chunk(&mut tree, "region", near[0]), Some(filled(&[("Desert_Pyramid", pyramid)], reference)));
        for at in &near[1..] {
            assert_eq!(chunk(&mut tree, "region", *at), Some(filled(&[], reference)), "{at:?}");
        }
        // Out of reach: not even converted. Missing: not created.
        for at in [(49, -3), (40, 6)] {
            assert_eq!(chunk(&mut tree, "region", at), Some(plain(OLD)), "{at:?}");
        }
        assert_eq!(chunk(&mut tree, "region", (43, -3)), None);
        for (id, piece, at, position) in [
            ("Swamp_Hut", "TeSH", (100, 100), 429_496_729_700),
            ("Igloo", "Iglu", (-1, 2), 12_884_901_887),
            ("Jungle_Pyramid", "TeJP", (-40, 2), 12_884_901_848),
        ] {
            let expected = filled(&[(id, start(id, at, piece))], &[(id, &[position])]);
            assert_eq!(chunk(&mut tree, "region", at), Some(expected), "{id}");
        }
        // The file is left for a later rule to delete, and every chunk counts, missing ones too.
        assert!(tree.exists("data/Temple.dat") && !tree.exists("region/r.3.2.mca"));
        assert_eq!((progress.work(), counts(&progress)), (Work::LegacyStructures, (4 * 289, 4 * 289)));
        // The world itself has not changed.
        let mut before = RegionFile::open(&world.join("region").join(region::region_name(40, -3)), false).unwrap();
        let bytes = before.read(region::local_index(40, -3), 40, -3).unwrap().unwrap();
        assert_eq!(nbtio::parse_root(&bytes).unwrap(), plain(OLD));
    }

    #[test]
    fn each_dimension_has_its_files() {
        let world = world("dimensions");
        // Not in the game's list, or not where it looks: never opened.
        for folder in ["DIM-1/data", "DIM1/data"] {
            std::fs::create_dir_all(world.join(folder)).unwrap();
        }
        for file in ["data/Village.dat", "data/Mineshaft_index.dat", "DIM-1/data/EndCity.dat"] {
            std::fs::write(world.join(file), "not read").unwrap();
        }
        let shaft = |at| start("Mineshaft", at, "MSRoom");
        // One without a position is in chunk 0 0; one without an identifier is nowhere.
        let nowhere = compound(&[("id", text("Mineshaft"))]);
        let nameless = compound(&[("ChunkX", Nbt::Int(500)), ("ChunkZ", Nbt::Int(500))]);
        write_index(&world, "Mineshaft", &[shaft((100, 0)), shaft((105, 0)), nowhere.clone(), nameless, Nbt::Int(1)]);
        write_index(&world, "Stronghold", &[start("Stronghold", (102, 3), "SHStart")]);
        write_index(&world, "Fortress", &[start("Fortress", (0, 0), "NeStart")]);
        write_index(&world, "EndCity", &[start("EndCity", (0, 0), "ECP")]);
        write_chunk(&world, "region", (102, 0), &plain(OLD));
        for folder in ["region", "DIM-1/region", "DIM1/region"] {
            write_chunk(&world, folder, (0, 0), &plain(OLD));
        }
        let progress = Progress::default();
        let mut tree = run(&world, &progress).unwrap();

        let origin = filled(&[("Mineshaft", nowhere)], &[("Mineshaft", &[0])]);
        assert_eq!(chunk(&mut tree, "region", (0, 0)), Some(origin));
        for (folder, id, piece) in [("DIM-1/region", "Fortress", "NeStart"), ("DIM1/region", "EndCity", "ECP")] {
            let expected = filled(&[(id, start(id, (0, 0), piece))], &[(id, &[0])]);
            assert_eq!(chunk(&mut tree, folder, (0, 0)), Some(expected));
        }
        let between = filled(&[], &[("Mineshaft", &[100, 105]), ("Stronghold", &[(3 << 32) | 102])]);
        assert_eq!(chunk(&mut tree, "region", (102, 0)), Some(between));
        // Chunks of several structures count once: the shafts share 12 columns of 17, and the
        // stronghold's square, 3 rows further, leaves 3 rows of its 17 columns out of theirs.
        let overworld = 289 + 289 + 5 * 17 + 3 * 17;
        assert_eq!(counts(&progress), (overworld + 2 * 289, overworld + 2 * 289));
    }

    /// The structures of the Nether and of the End are also read in the folder of their dimension, after
    /// the one of the world: the start of the last one stays, and a chunk is referred to once.
    #[test]
    fn dimensions_have_a_folder_of_their_own() {
        let world = world("own folders");
        for (folder, name, piece) in [("DIM-1", "Fortress", "NeStart"), ("DIM1", "EndCity", "ECP")] {
            std::fs::create_dir_all(world.join(folder).join("data")).unwrap();
            write_index(&world, name, &[start(name, (0, 0), "from the world")]);
            write_index(&world, &format!("../{folder}/data/{name}"), &[start(name, (0, 0), piece), start(name, (2, 0), piece)]);
            write_chunk(&world, &format!("{folder}/region"), (0, 0), &plain(OLD));
        }
        let progress = Progress::default();
        let mut tree = run(&world, &progress).unwrap();
        for (folder, name, piece) in [("DIM-1/region", "Fortress", "NeStart"), ("DIM1/region", "EndCity", "ECP")] {
            let expected = filled(&[(name, start(name, (0, 0), piece))], &[(name, &[0, 2])]);
            assert_eq!(chunk(&mut tree, folder, (0, 0)), Some(expected));
        }
        assert_eq!(counts(&progress), (2 * 19 * 17, 2 * 19 * 17));
    }

    /// A chunk that has been through a newer version keeps that version, and what the files do not
    /// know of; what they know replaces what it had.
    #[test]
    fn newer_chunks_keep_the_rest() {
        let world = world("newer");
        let stronghold = start("Stronghold", (0, 0), "SHStart");
        write_index(&world, "Stronghold", std::slice::from_ref(&stronghold));
        let monument = start("Monument", (0, 0), "OMB");
        let chunk_with = |starts: Nbt, references: Nbt| {
            let structures = compound(&[("Starts", starts), ("mod", Nbt::Int(1)), ("References", references)]);
            let level = compound(&[("xPos", Nbt::Int(0)), ("Structures", structures), ("zPos", Nbt::Int(0))]);
            compound(&[("DataVersion", Nbt::Int(TARGET + 1)), ("Level", level), ("mod", Nbt::Int(2))])
        };
        let old = [("Stronghold", Nbt::Int(3)), ("Monument", monument.clone())];
        let references = [("Monument", Nbt::LongArray(vec![5])), ("Stronghold", Nbt::LongArray(vec![7, 8]))];
        write_chunk(&world, "region", (0, 0), &chunk_with(compound(&old), compound(&references)));
        // Not compounds: replaced.
        write_chunk(&world, "region", (1, 0), &chunk_with(Nbt::Int(1), text("none")));
        write_chunk(&world, "region", (2, 0), &compound(&[("DataVersion", Nbt::Int(OLD)), ("Level", Nbt::Int(1))]));
        let mut tree = run(&world, &Progress::default()).unwrap();

        let new = [("Stronghold", stronghold), ("Monument", monument)];
        let references = [("Monument", Nbt::LongArray(vec![5])), ("Stronghold", Nbt::LongArray(vec![0]))];
        let expected = chunk_with(compound(&new), compound(&references));
        assert_eq!(chunk(&mut tree, "region", (0, 0)), Some(expected));
        let reference = compound(&references[1..]);
        assert_eq!(chunk(&mut tree, "region", (1, 0)), Some(chunk_with(compound(&[]), reference)));
        assert_eq!(chunk(&mut tree, "region", (2, 0)), Some(filled(&[], &[("Stronghold", &[0])])));
    }

    /// What the region file itself says of a chunk can be wrong: such a chunk is not one for the
    /// game, which leaves it alone. Damage further in stops the upgrade.
    #[test]
    fn damaged_chunks() {
        let world = world("damaged");
        write_index(&world, "Monument", &[start("Monument", (0, 0), "OMB")]);
        write_chunk(&world, "region", (0, 0), &plain(OLD));
        let path = world.join("region/r.0.0.mca");
        let good = std::fs::read(&path).unwrap();
        // The chunk's first sector: length, compression, stream.
        let head = region::HEADER;
        let damaged = |at: usize, bytes: &[u8]| {
            let mut file = good.clone();
            file[head + at..][..bytes.len()].copy_from_slice(bytes);
            file
        };
        let rule = |file: &[u8]| {
            let _ = std::fs::remove_dir_all(world.join("filefix"));
            std::fs::write(&path, file).unwrap();
            run(&world, &Progress::default())
        };

        // No chunk, one too long, an unknown compression, an external file that is not there.
        let ignored: [(usize, &[u8]); 4] = [(0, &[0; 4]), (0, &[0, 0, 99, 0]), (4, &[9]), (4, &[0x82])];
        for (at, bytes) in ignored {
            let file = damaged(at, bytes);
            let tree = rule(&file).unwrap();
            assert!(tree.read("region/r.0.0.mca").unwrap() == Some(file), "{bytes:?}");
        }
        let error = |file: &[u8]| rule(file).map(|_| ()).unwrap_err();
        assert!(matches!(error(&damaged(5, b"text")), UpgradeError::Unexpected(_)));
        // Not compressed, and not NBT either; not an LZ4 stream.
        for compression in [3, 4] {
            assert!(matches!(error(&damaged(4, &[compression])), UpgradeError::Unexpected(_)));
        }
        // Out of reach, it is not read.
        write_index(&world, "Monument", &[start("Monument", (9, 0), "OMB")]);
        rule(&damaged(5, b"text")).unwrap();
    }

    #[test]
    fn worlds_with_nothing_to_store() {
        let world = world("nothing");
        write_chunk(&world, "region", (0, 0), &plain(OLD));
        let progress = Progress::default();
        let mut tree = run(&world, &progress).unwrap();
        assert_eq!(chunk(&mut tree, "region", (0, 0)), Some(plain(OLD)));
        assert_eq!((progress.work(), counts(&progress)), (Work::LegacyStructures, (0, 0)));

        // Without `level.dat`, the files are not even opened.
        std::fs::remove_dir_all(world.join("filefix")).unwrap();
        std::fs::remove_file(world.join("level.dat")).unwrap();
        std::fs::write(world.join("data/Temple.dat"), "not read").unwrap();
        run(&world, &progress).unwrap();
    }

    #[test]
    fn the_rule_can_be_canceled() {
        let world = world("canceled");
        write_index(&world, "Mansion", &[start("Mansion", (0, 0), "WMP")]);
        let progress = Progress::default();
        progress.cancel();
        assert!(matches!(run(&world, &progress).map(|_| ()), Err(UpgradeError::Canceled)));
    }

    #[test]
    fn positions_of_other_types() {
        for (value, expected) in [
            (Nbt::Byte(-3), -3),
            (Nbt::Long((5 << 32) | 7), 7),
            (Nbt::Float(-2.5), -2),
            (Nbt::Double(-1.5), -1),
            (Nbt::Double(-0.5), 0),
            (Nbt::Double(1.9), 1),
            (Nbt::Double(1e10), i32::MAX),
            (Nbt::Double(f64::NAN), 0),
            (text("3"), 0),
        ] {
            assert_eq!(coordinate(&compound(&[("ChunkX", value.clone())]), "ChunkX"), expected, "{value:?}");
        }
        assert_eq!(coordinate(&compound(&[]), "ChunkX"), 0);
    }

    #[test]
    fn starts_at_the_end_of_the_integers() {
        let mut regions = Regions::new();
        let mut far = start("Mineshaft", (i32::MAX, 0), "MSRoom");
        set(&mut far, "ChunkZ", Nbt::Double(-1.5));
        read_index(compound(&[("Features", compound(&[("", far.clone())]))]), &mut regions);
        // Its start only: no position is within 8 chunks of it without going past the end.
        assert_eq!(regions.values().map(BTreeMap::len).sum::<usize>(), 1);
        let only = found(&mut regions, (i32::MAX, -1));
        assert_eq!((only.starts.get("Mineshaft"), only.references.len()), (Some(&far), 0));
        read_index(compound(&[("Features", Nbt::Int(1))]), &mut regions);
        read_index(Nbt::Int(1), &mut regions);
        assert_eq!(regions.len(), 1);
    }
}
