//! Old data the conversion does not bring to this version, being older than it covers or stopping
//! it: never read as current data, never written over. And what the conversion of a block chunk is
//! told of the world's generator.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rc_client::Event;
use rc_proto::nbt::Nbt;
use rc_text::Content;

use crate::chunk::{DATA_VERSION, Skip};
use crate::dims::{NETHER, OVERWORLD};
use crate::nbtio::{self, CONVERTS_FOR};
use crate::old_world_tests::{read_raw, snbt, write_raw};
use crate::region::region_name;
use crate::storage;
use crate::world::{Dimension, Load};

/// A version that is not converted, and one that is.
pub(crate) const TOO_OLD: i32 = nbtio::UNCONVERTED;
pub(crate) const OLD: i32 = 4950;

pub(crate) fn scratch(tag: &str) -> PathBuf {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-am1-{tag}-{}", std::process::id())));
    std::fs::create_dir_all(&dir).expect("folder");
    dir
}

pub(crate) fn with_version(mut root: Nbt, version: i32) -> Nbt {
    nbtio::set(&mut root, "DataVersion", Nbt::Int(version));
    root
}

/// `root`, whose conversion succeeds only for a generator of this type.
fn converting_for(mut root: Nbt, generator: &str) -> Nbt {
    nbtio::set(&mut root, CONVERTS_FOR, Nbt::String(generator.into()));
    root
}

/// `root`, whose conversion fails.
pub(crate) fn failing(root: Nbt) -> Nbt {
    converting_for(root, "no generator at all")
}

pub(crate) fn dat(root: &Nbt) -> Vec<u8> {
    nbtio::gzip(&nbtio::encode_root(root))
}

/// The files of a folder and what they hold.
pub(crate) fn files_of(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let entries = std::fs::read_dir(dir).expect("folder").map(|e| e.expect("entry"));
    entries.map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).expect("file"))).collect()
}

/// The player files that are not converted, with what the refused player is told: the game's own
/// message when the conversion fails (made to, or by itself, on a block predicate the game does not
/// read either), which version is at fault when it cannot be converted here.
fn unconverted_players() -> [(&'static str, Nbt, &'static str); 3] {
    let player = snbt("{XpLevel: 30, Inventory: [{Slot: 0b, id: \"minecraft:elytra\", count: 1}]}");
    let unreadable = snbt(
        r#"{XpLevel: 30, Inventory: [{Slot: 0b, id: "stick", Count: 1b, tag: {CanPlaceOn: ["stone}a{"]}}]}"#,
    );
    [
        ("failing", failing(with_version(player.clone(), OLD)), "multiplayer.disconnect.configuration_error"),
        ("unreadable", with_version(unreadable, 3463), "multiplayer.disconnect.configuration_error"),
        ("too-old", with_version(player, TOO_OLD), "data version 7"),
    ]
}

/// Writes the file of player `uuid` and an older copy; returns their folder.
fn write_player(world: &Path, uuid: u128, root: &Nbt) -> PathBuf {
    let dir = world.join("players").join("data");
    std::fs::create_dir_all(&dir).expect("folder");
    let name = nbtio::uuid_text(uuid);
    std::fs::write(dir.join(format!("{name}.dat")), dat(root)).expect("player file");
    let older = with_version(snbt("{XpLevel: 1}"), DATA_VERSION);
    std::fs::write(dir.join(format!("{name}.dat_old")), dat(&older)).expect("older copy");
    dir
}

/// What the host is told instead of entering the world `dir`.
pub(crate) fn host_turned_away(dir: &Path, data: &Arc<rc_data::VersionData>) -> rc_text::Component {
    crate::tests::solo_slot();
    let opts = crate::Options {
        world: dir.to_owned(),
        name: "Host".into(),
        uuid: rc_client::offline_uuid("Host"),
        info: rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() },
        sim_distance: 5,
        packs: Default::default(),
    };
    let (session, handle) = crate::start(opts, data.clone()).expect("server thread");
    let why = loop {
        match session.events.recv_timeout(crate::tests::STALL_GUARD).expect("an answer") {
            Event::Kicked(why) => break why,
            Event::Joined { .. } | Event::Teleport(_) => panic!("{}: the host entered the world", dir.display()),
            _ => {}
        }
    };
    handle.wait();
    *why
}

/// The guest `name` does not enter the open world: `told` why, and nothing else.
pub(crate) fn guest_turned_away(p: &mut crate::blocks::probe::Probe, name: &str, told: &str) {
    let (out, from) = crossbeam_channel::unbounded();
    let (_to, inp) = crossbeam_channel::unbounded();
    let info = rc_packets::play::ClientInformation { view_distance: 2, ..Default::default() };
    let uuid = rc_client::offline_uuid(name);
    p.s.lan_join(crate::lan::conn::Joined { name: name.to_owned(), uuid, properties: Vec::new(), latency: 0, info, out, inp });
    assert!(p.s.lan.as_ref().expect("open world").guests.is_empty(), "{name}: the guest entered the world");
    let packets: Vec<Vec<u8>> = from.try_iter().collect();
    let ids: Vec<i32> = packets
        .iter()
        .map(|b| rc_proto::varint::read_varint(&mut rc_proto::Reader::new(b)).expect("packet"))
        .collect();
    assert_eq!(ids, [p.s.peer.ids().disconnect], "{name}: told to leave, and nothing else");
    assert!(packets[0].windows(told.len()).any(|w| w == told.as_bytes()), "{name}: not told why");
}

/// `why` is the translation `told`, or a text that holds it.
pub(crate) fn assert_told(why: &rc_text::Component, told: &str, tag: &str) {
    match &why.content {
        Content::Translate { key, .. } => assert_eq!(key, told, "{tag}"),
        other => assert!(format!("{other:?}").contains(told), "{tag}: {other:?}"),
    }
}

/// The host's file is not converted: the world closes on the message, and the file stays as it was,
/// its older copy unused. The old code read it as current data (an empty inventory at the worst) and
/// wrote that over it at the first save.
#[test]
fn a_host_whose_file_is_not_converted_does_not_enter() {
    let data = Arc::new(rc_testdata::version_data().expect("version data missing"));
    for (tag, file, told) in unconverted_players() {
        let dir = scratch(&format!("host-{tag}"));
        let mut w = crate::newworld::NewWorld::new(tag);
        (w.seed, w.preset) = (1, crate::newworld::Preset::Flat);
        crate::newworld::create_world(&dir, &data, &w).expect("world creation");
        let uuid = rc_client::offline_uuid("Host");
        let players = write_player(&dir, uuid, &file);
        let before = files_of(&players);
        assert_told(&host_turned_away(&dir, &data), told, tag);
        assert_eq!(files_of(&players), before, "{tag}: the player's files changed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The same for a guest: told to leave, nothing else; the world goes on, and its saves do not touch
/// the file. The old code let the guest in without what they had.
#[test]
fn a_guest_whose_file_is_not_converted_does_not_enter() {
    let (mut p, dir) = crate::tests_g3f13::open("am1-guest");
    crate::lan::announce::LOCAL_ONLY.store(true, Ordering::Relaxed);
    p.s.lan_publish(0).expect("opening");
    for (tag, file, told) in unconverted_players() {
        let uuid = rc_client::offline_uuid(tag);
        let players = write_player(&dir, uuid, &file);
        let file_of = |end| std::fs::read(players.join(format!("{}.{end}", nbtio::uuid_text(uuid)))).expect("file");
        let read = || ["dat", "dat_old"].map(file_of);
        let before = read();
        guest_turned_away(&mut p, tag, told);
        p.s.save(true);
        assert_eq!(read(), before, "{tag}: the player's files changed");
    }
    p.s.lan_close();
    crate::tests_g3f13::finish(p, dir);
}

/// A `level.dat` whose conversion fails is not read, its older copy neither: the world does not
/// open, is not optimised, and both files stay as they were. The old code went on with the old data
/// and saved them as current ones.
#[test]
fn a_level_file_whose_conversion_fails_is_refused() {
    let world = scratch("level");
    let level = |data: Nbt| dat(&Nbt::Compound(vec![("Data".into(), data)]));
    let named = |version| with_version(snbt("{LevelName: \"Mine\"}"), version);
    std::fs::write(world.join("level.dat"), level(failing(named(OLD)))).expect("level.dat");
    std::fs::write(world.join("level.dat_old"), level(named(DATA_VERSION))).expect("older copy");
    let before = files_of(&world);
    let error = crate::level::Level::read(&world).expect_err("a level.dat not converted was read").to_string();
    assert!(error.starts_with("level.dat: data of version 4950 not converted"), "{error}");
    assert!(storage::refresh_level(&world, None, Default::default()).is_err(), "optimised all the same");
    assert_eq!(files_of(&world), before);
}

/// A chunk of 26.2 with nothing in it.
fn chunk((x, z): (i32, i32)) -> Nbt {
    with_version(snbt(&format!("{{xPos: {x}, zPos: {z}, Status: \"minecraft:full\", sections: []}}")), OLD)
}

fn version_on_disk(path: &Path, p: (i32, i32)) -> Option<i64> {
    let root = nbtio::parse_root(&read_raw(path, p)?).expect("compound");
    nbtio::int(&root, "DataVersion")
}

/// "Optimize World" stops at the first chunk whose conversion fails, like the game: the chunks
/// before it are written, that one and all the others stay as they were, the status says "failed".
/// The old code counted it as skipped and went on with the other files.
#[test]
fn a_failed_conversion_stops_the_optimisation() {
    let world = scratch("optimize-failure");
    let region = |dimension| crate::world::dimension_dir(&world, dimension).join("region").join(region_name(0, 0));
    let (overworld, nether) = (region(OVERWORLD), region(NETHER));
    write_raw(&overworld, (0, 0), &chunk((0, 0)));
    write_raw(&overworld, (0, 1), &failing(chunk((0, 1))));
    write_raw(&overworld, (0, 2), &chunk((0, 2)));
    write_raw(&nether, (0, 0), &chunk((0, 0)));
    let refused = read_raw(&overworld, (0, 1));
    let p = storage::Optimize::default();
    storage::optimize(&world, false, &p);
    let count = |c: &std::sync::atomic::AtomicU32| c.load(Ordering::Relaxed);
    assert_eq!((count(&p.converted), count(&p.skipped), count(&p.total)), (1, 0, 4));
    assert_eq!((p.stage.load(Ordering::Relaxed), p.pass.load(Ordering::Relaxed)), (3, 3), "failed, among the chunks");
    assert_eq!(version_on_disk(&overworld, (0, 0)), Some(i64::from(DATA_VERSION)), "converted before the failure");
    assert_eq!(read_raw(&overworld, (0, 1)), refused, "the chunk that stopped it was written over");
    assert_eq!(version_on_disk(&overworld, (0, 2)), Some(i64::from(OLD)), "went on in the same file");
    assert_eq!(version_on_disk(&nether, (0, 0)), Some(i64::from(OLD)), "went on with the next dimension");
}

/// What a damaged chunk is to "Optimize World".
#[derive(Clone, Copy, Debug, PartialEq)]
enum Damage {
    /// Everything stops there.
    Stops,
    /// Nothing to read from the start: "skipped", which ends its file only.
    Skipped,
    /// Past what the game reads: converted.
    Unseen,
}

/// A chunk whose data are damaged past their first bytes stops everything too, like the game, which
/// decompresses as it reads: 512 compressed bytes at a time, the piece that fails giving nothing. The
/// old code counted every damaged chunk as skipped and went on.
#[test]
fn a_chunk_damaged_midway_stops_the_optimisation() {
    // A chunk of more than 512 compressed bytes: noise, from a fixed seed.
    let mut state = 1u32;
    let mut noise = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    };
    let mut large = chunk((0, 1));
    nbtio::set(&mut large, "noise", Nbt::ByteArray((0..2000).map(|_| noise()).collect()));
    let (large, small) = (nbtio::encode_root(&large), nbtio::encode_root(&chunk((0, 1))));
    let wrong_sum = |root: &[u8]| {
        let mut stream = nbtio::zlib(root);
        *stream.last_mut().expect("checksum") ^= 1;
        stream
    };
    let cut = |stream: Vec<u8>, left: usize| stream[..stream.len() - left].to_vec();
    let mut unknown_tag = small.clone();
    unknown_tag[3] = 99;
    let blocks = crate::tests_ecarts_m24::lz4_two_blocks();
    let damaged_at = |at: usize| {
        let mut stream = blocks.clone();
        stream[at] ^= 1;
        stream
    };
    let cases = [
        ("NBT cut", 2, nbtio::zlib(&small[..small.len() / 2]), Damage::Stops),
        ("NBT cut right after its name", 3, small[..3].to_vec(), Damage::Stops),
        ("unknown tag", 3, unknown_tag, Damage::Stops),
        ("stream cut", 2, cut(nbtio::zlib(&large), 1000), Damage::Stops),
        ("wrong sum, large", 2, wrong_sum(&large), Damage::Stops),
        ("second LZ4 block", 4, damaged_at(blocks.len() - 30), Damage::Stops),
        ("nothing", 2, nbtio::zlib(&[]), Damage::Skipped),
        ("name cut", 3, small[..2].to_vec(), Damage::Skipped),
        ("end mark", 3, vec![0, 0, 0], Damage::Skipped),
        ("a number", 3, vec![3, 0, 0, 0, 0, 0, 7], Damage::Skipped),
        ("wrong sum, small", 2, wrong_sum(&small), Damage::Skipped),
        ("not of its compression", 1, nbtio::zlib(&small), Damage::Skipped),
        ("first LZ4 block", 4, damaged_at(0), Damage::Skipped),
        ("sum cut", 2, cut(nbtio::zlib(&small), 4), Damage::Unseen),
    ];
    let good = |at| nbtio::zlib(&nbtio::encode_root(&chunk(at)));
    let (first, last) = (good((0, 0)), good((0, 2)));
    let index = |z| crate::region::local_index(0, z);
    for (what, kind, stream, damage) in cases {
        let world = scratch("optimize-damage");
        let region = |dimension| crate::world::dimension_dir(&world, dimension).join("region").join(region_name(0, 0));
        let (overworld, nether) = (region(OVERWORLD), region(NETHER));
        crate::tests_ecarts_m24::raw_region(
            &overworld,
            &[(index(0), 2, &first, None), (index(1), kind, &stream, None), (index(2), 2, &last, None)],
        );
        write_raw(&nether, (0, 0), &chunk((0, 0)));
        let p = storage::Optimize::default();
        storage::optimize(&world, false, &p);
        let counts = [&p.converted, &p.skipped, &p.total].map(|c| c.load(Ordering::Relaxed));
        let (stage, progress) = (p.stage.load(Ordering::Relaxed), f32::from_bits(p.progress.load(Ordering::Relaxed)));
        let converted = [(&overworld, (0, 0)), (&overworld, (0, 2)), (&nether, (0, 0))]
            .map(|(path, at)| version_on_disk(path, at) == Some(i64::from(DATA_VERSION)));
        let got = (counts, stage, progress, converted);
        // The file that stops the work is not counted as done.
        let want = match damage {
            Damage::Stops => ([1, 0, 4], 3, 0.0, [true, false, false]),
            Damage::Skipped => ([2, 1, 4], 2, 1.0, [true, false, true]),
            Damage::Unseen => ([4, 0, 4], 2, 1.0, [true, true, true]),
        };
        assert_eq!(got, want, "{what}: {damage:?}");
        let _ = std::fs::remove_dir_all(&world);
    }
}

/// The optimisation tells the conversion of a block chunk the type of its dimension's generator, as
/// the world's settings have it. The old code told none.
#[test]
fn the_optimisation_tells_the_generator_of_each_dimension() {
    let world = scratch("optimize-generator");
    let level = Nbt::Compound(vec![("Data".into(), with_version(snbt("{LevelName: \"Mine\"}"), DATA_VERSION))]);
    std::fs::write(world.join("level.dat"), dat(&level)).expect("level.dat");
    let settings = snbt(
        r#"{data: {seed: 1L, dimensions: {
            "minecraft:overworld": {type: "minecraft:overworld", generator: {type: "minecraft:flat", settings: {}}},
            "minecraft:the_nether": {type: "minecraft:the_nether", generator: {type: "minecraft:noise",
                settings: "minecraft:nether", biome_source: {type: "minecraft:multi_noise"}}}}}}"#,
    );
    std::fs::create_dir_all(world.join("data").join("minecraft")).expect("folder");
    std::fs::write(world.join("data").join("minecraft").join("world_gen_settings.dat"), dat(&with_version(settings, DATA_VERSION)))
        .expect("settings");
    for (dimension, generator) in [(OVERWORLD, "minecraft:flat"), (NETHER, "minecraft:noise")] {
        let path = crate::world::dimension_dir(&world, dimension).join("region").join(region_name(0, 0));
        write_raw(&path, (0, 0), &converting_for(chunk((0, 0)), generator));
    }
    let (_, p) = storage::refresh_level(&world, None, Default::default()).expect("brought up to date");
    storage::optimize(&world, false, &p);
    assert_eq!((p.converted.load(Ordering::Relaxed), p.stage.load(Ordering::Relaxed)), (2, 2));
}

/// The open world tells it too, for the chunks read in play, and keeps doing so in the dimensions
/// opened later (the generation thread: `generation_old_chunks_tests.rs`).
#[test]
fn an_open_world_tells_the_type_of_its_generator() {
    let (p, dir) = crate::tests_g3f13::open("am1-generator");
    let (data, path) = (p.s.data.clone(), p.s.dim.region_path("region", (0, 0)));
    drop(p);
    for (at, generator) in [((0, 0), "minecraft:flat"), ((1, 0), "minecraft:noise")] {
        write_raw(&path, at, &converting_for(chunk(at), generator));
    }
    let mut p = crate::blocks::probe::Probe::open(&dir, data);
    let read = crate::loader::Read::of(&p.s.dim, &[(0, 0), (1, 0)], &p.s.data, &p.s.states, usize::MAX);
    let of = |at| read.chunks.iter().find(|(q, _)| *q == at).map(|(_, load)| load).expect("read");
    assert!(matches!(of((0, 0)), Load::Loaded(_)), "the flat generator is not told");
    match of((1, 0)) {
        Load::Skipped(Skip::Corrupt(why)) => assert!(why.starts_with("data of version 4950 not converted"), "{why}"),
        _ => panic!("converted for another generator"),
    }
    let nether = p.s.in_world(NETHER, |s| s.dim.generator.clone());
    assert_eq!(nether.as_deref(), Some("minecraft:noise"));
    crate::tests_g3f13::finish(p, dir);
}

/// Entities and points of interest whose conversion fails or that are too old are read as absent and
/// listed, not to be written over.
#[test]
fn entities_and_points_of_interest_not_converted_are_listed() {
    let Some(data) = rc_testdata::version_data() else { return };
    let world = scratch("listed");
    let dim = Dimension::new(&world, OVERWORLD, crate::dimension_height(&data, OVERWORLD));
    let entities =
        |x: i32| with_version(snbt(&format!("{{Position: [I; {x}, 0], Entities: [{{id: \"minecraft:pig\"}}]}}")), OLD);
    write_raw(&dim.region_path("entities", (0, 0)), (0, 0), &failing(entities(0)));
    write_raw(&dim.region_path("entities", (1, 0)), (1, 0), &entities(1));
    let poi = |version| with_version(snbt("{Sections: {}}"), version);
    write_raw(&dim.region_path("poi", (0, 0)), (0, 0), &poi(OLD));
    write_raw(&dim.region_path("poi", (1, 0)), (1, 0), &poi(TOO_OLD));
    let states = crate::states::States::new(&data, Vec::new());
    let mut read = crate::loader::Read::of(&dim, &[(0, 0), (1, 0)], &data, &states, usize::MAX);
    assert_eq!((&read.too_old_entities[..], &read.too_old_poi[..]), (&[(0, 0)][..], &[(1, 0)][..]));
    let given = |list: &[((i32, i32), Option<Nbt>)]| {
        list.iter().filter(|(_, n)| n.is_some()).map(|(p, _)| *p).collect::<Vec<_>>()
    };
    assert_eq!((given(&read.entities), given(&read.poi)), (vec![(1, 0)], vec![(0, 0)]));
    read.retain(&[(0, 0)].into_iter().collect());
    assert_eq!(read.too_old_poi, [], "a chunk no longer expected stays listed");
}

/// Points of interest too old to convert are found again from the blocks of their chunk, and their
/// file is never written over; those of the chunk next to it are saved as usual. The old code wrote
/// what it had found over the old file, claims lost.
#[test]
fn points_of_interest_too_old_are_never_written_over() {
    const COMPOSTERS: [[i32; 3]; 2] = [[5, -60, 5], [37, -60, 5]];
    let (mut p, dir) = crate::tests_g3f13::open("am1-poi");
    for [x, y, z] in COMPOSTERS {
        let source = p.s.server_source();
        assert!(p.s.perform(source, &format!("setblock {x} {y} {z} minecraft:composter")).0);
    }
    p.s.save(true);
    let (data, path) = (p.s.data.clone(), p.s.dim.region_path("poi", (0, 0)));
    drop(p);
    let old = with_version(snbt("{Sections: {\"-4\": {Valid: 1b, Records: []}}}"), TOO_OLD);
    write_raw(&path, (0, 0), &old);
    write_raw(&path, (2, 0), &with_version(snbt("{Sections: {}}"), DATA_VERSION));
    // Read with their chunk, then by a search before their chunk is loaded.
    for searched in [false, true] {
        let mut p = crate::blocks::probe::Probe::open(&dir, data.clone());
        if searched {
            p.s.poi_read_unloaded(COMPOSTERS[0], 1);
            assert!(p.s.mobs.poi.too_old.contains(&(0, 0)), "read by a search and not known to be kept");
        }
        p.s.load_now(&[(0, 0), (2, 0)]);
        let farmer = Some(crate::poi::PoiType::Farmer);
        assert_eq!(COMPOSTERS.map(|at| p.s.poi_type(at)), [farmer; 2], "found again from the blocks");
        p.s.save(true);
        let on_disk = |at| read_raw(&path, at).map(|bytes| nbtio::parse_root(&bytes).expect("compound"));
        assert_eq!(on_disk((0, 0)).as_ref(), Some(&old), "written over, searched: {searched}");
        let saved = format!("{:?}", on_disk((2, 0)));
        assert!(saved.contains("minecraft:farmer"), "the others are saved: {saved}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
