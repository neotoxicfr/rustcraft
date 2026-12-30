//! Worlds of older versions (`rc-datafix`): data converted as it is read, like the game, and
//! data older than the conversion covers never read as empty, regenerated nor written over.

use std::path::Path;

use rc_proto::nbt::Nbt;

use crate::chunk::Skip;
use crate::nbtio::{self, UNCONVERTED};
use crate::region::{RegionFile, local_index, region_name};

const OVERWORLD: &str = "minecraft:overworld";

/// A chunk of before 1.18, everything under `Level`, too old to be converted.
fn chunk_too_old() -> Nbt {
    Nbt::Compound(vec![
        ("DataVersion".into(), Nbt::Int(UNCONVERTED)),
        ("Level".into(), Nbt::Compound(vec![("Status".into(), Nbt::String("full".into()))])),
    ])
}

/// A chunk older than the conversion covers is refused on its version before its status: never
/// "unfinished" (which has it generated over the player's terrain). The old code read the status
/// first: a 1.16 chunk, whose status sits under `Level`, was unfinished and generated again.
#[test]
fn old_chunks_are_refused_before_their_status() {
    let mut old = chunk_too_old();
    assert_eq!(crate::chunk::upgrade(&mut old, OVERWORLD, None), Err(Skip::OldVersion(i64::from(UNCONVERTED))));
    assert_eq!(old, chunk_too_old(), "an old chunk is left as it is");
    let Some(data) = rc_testdata::version_data() else { return };
    let states = crate::states::States::new(&data, Vec::new());
    let h = crate::dimension_height(&data, OVERWORLD);
    assert_eq!(crate::chunk::parse(chunk_too_old(), &data, &states, h).err(), Some(Skip::OldVersion(i64::from(UNCONVERTED))));
}

/// The `retrogen` the conversion gives a chunk of before 1.18 which had come to the step `target`.
pub(crate) fn below_zero_retrogen(target: &str) -> Nbt {
    let steps = (1..=crate::generation_nbt::status_rank(target).expect("a step"))
        .map(|rank| Nbt::String(crate::generation_nbt::status_name(rank)))
        .collect();
    Nbt::Compound(vec![
        ("has_below_zero_retrogen".into(), Nbt::Byte(1)),
        ("statuses_to_rerun".into(), Nbt::List(steps)),
        ("target_status".into(), Nbt::String(target.into())),
    ])
}

pub(crate) fn write_raw(path: &Path, (x, z): (i32, i32), root: &Nbt) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = RegionFile::open_or_create(path).unwrap();
    f.write(local_index(x, z), x, z, &nbtio::encode_root(root)).unwrap();
    f.close().unwrap();
}

pub(crate) fn read_raw(path: &Path, (x, z): (i32, i32)) -> Option<Vec<u8>> {
    RegionFile::open(path, false).ok()?.read(local_index(x, z), x, z).ok().flatten()
}

/// Entity chunks are read converted when older; one older than the conversion covers is not
/// read and listed apart (the server never writes it over). The old code read both as they were.
#[test]
fn entity_chunks_are_read_converted() {
    let Some(data) = rc_testdata::version_data() else { return };
    let world = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-old-entities-{}", std::process::id())));
    let dim = crate::world::Dimension::new(&world, OVERWORLD, crate::dimension_height(&data, OVERWORLD));
    let path = dim.dir.join("entities").join(region_name(0, 0));
    let cart = snbt(
        r#"{DataVersion: 4950, Position: [I; 0, 0], Entities: [{id: "minecraft:chest_minecart",
            DisplayState: {Name: "minecraft:chest"}, Items: [{Slot: 0b, id: "minecraft:woodland_explorer_map", count: 1}]}]}"#,
    );
    write_raw(&path, (0, 0), &cart);
    write_raw(&path, (1, 0), &snbt(r#"{DataVersion: 7, Position: [I; 1, 0], Entities: [{id: "minecraft:pig"}]}"#));
    let states = crate::states::States::new(&data, Vec::new());
    let read = crate::loader::Read::of(&dim, &[(0, 0), (1, 0)], &data, &states, usize::MAX);
    assert_eq!(read.too_old_entities, [(1, 0)]);
    let entities = |p| read.entities.iter().find(|(q, _)| *q == p).and_then(|(_, n)| n.clone());
    assert!(entities((1, 0)).is_none(), "an entity chunk too old to convert is not read");
    let converted = entities((0, 0)).expect("converted entity chunk");
    let cart = &nbtio::list(converted.get("Entities"))[0];
    assert_eq!(cart.get("DisplayState").and_then(|s| s.get("id")).and_then(Nbt::as_str), Some("minecraft:chest"));
    let item = &nbtio::list(cart.get("Items"))[0];
    assert_eq!(item.get("id").and_then(Nbt::as_str), Some("minecraft:woodland_mansion_map"));
    assert_eq!(converted.get("DataVersion"), Some(&Nbt::Int(crate::chunk::DATA_VERSION)));
}

/// An entity file too old to convert is never written over, even when an entity of this session
/// ends in its chunk (its old entities were not read: writing would lose them). The old code read
/// the old entities as they were and wrote them back as current data.
#[test]
fn too_old_entity_file_is_never_written_over() {
    let (Some(world), Some(data)) = (crate::tests::test_world(), rc_testdata::version_data()) else { return };
    let dir = crate::tests::fresh_copy(&world, "old-entity-file");
    let mut p = crate::blocks::probe::Probe::open(&dir, std::sync::Arc::new(data));
    p.s.add_orb([105.5, -59.0, 105.5], 17);
    p.s.add_orb([140.5, -59.0, 105.5], 3);
    p.s.too_old_entity_chunks.insert((6, 6));
    let mut jobs = Vec::new();
    p.s.drops_save_jobs(&mut jobs);
    let written: Vec<(i32, i32)> =
        jobs.iter().filter_map(|j| if let crate::save::Job::Chunk { cx, cz, .. } = j { Some((*cx, *cz)) } else { None }).collect();
    assert!(!written.contains(&(6, 6)), "the old entity file was written over");
    assert!(written.contains(&(8, 6)), "the other chunk's orb is still saved: {written:?}");
    drop(p);
    let _ = std::fs::remove_dir_all(dir);
}

/// A player saved by 26.2 is read converted: the explorer map in their inventory is the item of
/// 26.3. The old code read the old item identifier.
#[test]
fn players_are_read_converted() {
    let world = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-old-player-{}", std::process::id())));
    let uuid = rc_client::offline_uuid("OldTimer");
    let dir = world.join("players").join("data");
    std::fs::create_dir_all(&dir).unwrap();
    let player = snbt(
        r#"{DataVersion: 4950, Inventory: [{Slot: 0b, id: "minecraft:filled_map", count: 1,
            components: {"minecraft:map_decorations": {"+": {type: "minecraft:monument", x: 0.0d, z: 0.0d, rotation: 0.0f}}}}]}"#,
    );
    std::fs::write(dir.join(format!("{}.dat", nbtio::uuid_text(uuid))), nbtio::gzip(&nbtio::encode_root(&player))).unwrap();
    let read = crate::player::PlayerData::read(&world, uuid).expect("player read");
    let first = read.slots.iter().flatten().next().expect("the map");
    assert_eq!(first.id, "minecraft:ocean_monument_map");
}

/// The text form of NBT the conversion tests write cases in.
pub(crate) fn snbt(text: &str) -> Nbt {
    crate::commands::snbt::parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// The biomes of a chunk written as before 5116: one for 4 x 4 x 4 blocks, that of the lowest corner.
pub(crate) fn age_biomes(root: &mut Nbt) {
    for section in nbtio::get_mut(root, "sections").into_iter().flat_map(list_mut) {
        let Some(biomes) = nbtio::get_mut(section, "biomes") else { continue };
        let names = nbtio::list(biomes.get("palette")).to_vec();
        let number = |e: &Nbt| names.iter().position(|n| n == e).map(|i| i as u32);
        let (entries, words) = (rc_world::SECTION_BIOMES, crate::chunk::Words::Copied);
        let blocks = crate::chunk::read_disk_container(Some(biomes), entries, false, 0, number, &mut false, words).unwrap();
        let corner = |cell: usize| (cell & 3) << 2 | (cell >> 2 & 3) << 6 | (cell >> 4) << 10;
        let cells: Vec<u32> = (0..64).map(|cell| blocks.get(corner(cell))).collect();
        let cells = rc_world::Container::pack(&cells, 1, 8, 16);
        *biomes = crate::chunk::encode_container(&cells, 64, false, |i| names[i as usize].clone());
    }
}

/// Every chunk of the region file holding `p`, written back as 26.2 wrote them (data version
/// 4950, block states with `Name` and `Properties`, one biome for 4 x 4 x 4 blocks,
/// their step under `Status`).
fn age_region_to_26_2(path: &Path) {
    let mut f = RegionFile::open(path, true).unwrap();
    let present: Vec<usize> = f.present().collect();
    let (rx, rz) = region_of(path);
    for i in present {
        let (x, z) = (rx * 32 + (i % 32) as i32, rz * 32 + (i / 32) as i32);
        let Ok(Some(bytes)) = f.read(i, x, z) else { continue };
        let mut root = nbtio::parse_root(&bytes).unwrap();
        nbtio::set(&mut root, "DataVersion", Nbt::Int(4950));
        age_biomes(&mut root);
        rename_key(&mut root, "status", "Status");
        for section in nbtio::get_mut(&mut root, "sections").into_iter().flat_map(list_mut) {
            let palette = nbtio::get_mut(section, "block_states").and_then(|b| nbtio::get_mut(b, "palette"));
            for entry in palette.into_iter().flat_map(list_mut) {
                rename_key(entry, "id", "Name");
                rename_key(entry, "properties", "Properties");
            }
        }
        f.write(i, x, z, &nbtio::encode_root(&root)).unwrap();
    }
    f.close().unwrap();
}

fn region_of(path: &Path) -> (i32, i32) {
    let name = path.file_name().unwrap().to_str().unwrap();
    let mut parts = name.strip_prefix("r.").unwrap().strip_suffix(".mca").unwrap().split('.');
    (parts.next().unwrap().parse().unwrap(), parts.next().unwrap().parse().unwrap())
}

fn list_mut(v: &mut Nbt) -> &mut [Nbt] {
    match v {
        Nbt::List(items) => items,
        _ => &mut [],
    }
}

pub(crate) fn rename_key(v: &mut Nbt, from: &str, to: &str) {
    if let Nbt::Compound(fields) = v
        && let Some((k, _)) = fields.iter_mut().find(|(k, _)| k == from)
    {
        *k = to.to_owned();
    }
}

/// A world last played in 26.2 opens (its `level.dat` and the chunks around the player converted
/// as they load, then saved converted); a chunk there older than the conversion covers, and its
/// entities, are left exactly as they are on the disk. The old code refused the world ("open it
/// first with the official game").
#[test]
fn world_of_26_2_opens_converted_and_keeps_what_is_too_old() {
    let (Some(world), Some(data)) = (crate::tests::test_world(), rc_testdata::version_data()) else { return };
    let dir = crate::tests::fresh_copy(&world, "old-world");
    let level_path = dir.join("level.dat");
    let mut level = nbtio::read_dat(&level_path).unwrap();
    let data_compound = nbtio::get_mut(&mut level, "Data").unwrap();
    nbtio::set(data_compound, "DataVersion", Nbt::Int(4950));
    let spawn = crate::level::Level::from_root(level.clone()).unwrap().spawn_pos;
    std::fs::write(&level_path, nbtio::gzip(&nbtio::encode_root(&level))).unwrap();
    let home = ((spawn[0] >> 4), (spawn[2] >> 4));
    let region = crate::world::dimension_dir(&dir, OVERWORLD).join("region").join(region_name(home.0, home.1));
    age_region_to_26_2(&region);
    // A state with properties, as 26.2 wrote it, in the player's chunk.
    let mut home_old = nbtio::parse_root(&read_raw(&region, home).expect("home chunk")).unwrap();
    let first_palette = nbtio::get_mut(&mut home_old, "sections")
        .and_then(|s| list_mut(s).first_mut())
        .and_then(|s| nbtio::get_mut(s, "block_states"))
        .and_then(|b| nbtio::get_mut(b, "palette"))
        .and_then(|p| list_mut(p).first_mut())
        .expect("a palette");
    *first_palette = snbt(r#"{Name: "minecraft:oak_log", Properties: {axis: "x"}}"#);
    write_raw(&region, home, &home_old);
    // A chunk two away from the player's, and its entities, too old to convert.
    let old = (home.0 + 2, home.1);
    let entities = crate::world::dimension_dir(&dir, OVERWORLD).join("entities").join(region_name(old.0, old.1));
    let mut old_chunk = nbtio::parse_root(&read_raw(&region_for(&dir, old), old).expect("chunk")).unwrap();
    nbtio::set(&mut old_chunk, "DataVersion", Nbt::Int(UNCONVERTED));
    write_raw(&region_for(&dir, old), old, &old_chunk);
    let old_entities = Nbt::Compound(vec![
        ("DataVersion".into(), Nbt::Int(UNCONVERTED)),
        ("Position".into(), Nbt::IntArray(vec![old.0, old.1])),
        ("Entities".into(), Nbt::List(Vec::new())),
    ]);
    write_raw(&entities, old, &old_entities);
    let before = (read_raw(&region_for(&dir, old), old), read_raw(&entities, old));
    let (session, handle, _) = crate::tests::start_test(&dir, std::sync::Arc::new(data));
    crate::tests::wait_ticks(&session, 40);
    session.link.disconnect();
    handle.wait();
    let home_chunk = nbtio::parse_root(&read_raw(&region, home).expect("home chunk")).unwrap();
    assert_eq!(home_chunk.get("DataVersion"), Some(&Nbt::Int(crate::chunk::DATA_VERSION)), "converted and saved");
    // States without properties are plain text in 26.3 palettes; the others name their block `id`.
    let saved: Vec<Nbt> = saved_chunks(&region).into_iter().filter(|c| c.get("DataVersion") == Some(&Nbt::Int(crate::chunk::DATA_VERSION))).collect();
    let entries: Vec<&Nbt> = saved
        .iter()
        .flat_map(|c| nbtio::list(c.get("sections")))
        .flat_map(|s| nbtio::list(s.get("block_states").and_then(|b| b.get("palette"))))
        .collect();
    assert!(entries.iter().all(|e| e.get("Name").is_none() && e.get("Properties").is_none()), "block states not converted");
    let log = snbt(r#"{id: "minecraft:oak_log", properties: {axis: "x"}}"#);
    let home_entries = nbtio::list(home_chunk.get("sections"))
        .iter()
        .flat_map(|s| nbtio::list(s.get("block_states").and_then(|b| b.get("palette"))))
        .any(|e| *e == log);
    assert!(home_entries, "the player's state with properties not kept converted");
    assert_eq!((read_raw(&region_for(&dir, old), old), read_raw(&entities, old)), before, "too old: left as it was");
    let level = nbtio::read_dat(&level_path).unwrap();
    assert_eq!(level.get("Data").and_then(|d| d.get("DataVersion")), Some(&Nbt::Int(crate::chunk::DATA_VERSION)));
}

/// Every chunk of a region file.
fn saved_chunks(path: &Path) -> Vec<Nbt> {
    let mut f = RegionFile::open(path, false).unwrap();
    let (rx, rz) = region_of(path);
    let present: Vec<usize> = f.present().collect();
    present
        .into_iter()
        .filter_map(|i| f.read(i, rx * 32 + (i % 32) as i32, rz * 32 + (i / 32) as i32).ok().flatten())
        .map(|bytes| nbtio::parse_root(&bytes).unwrap())
        .collect()
}

fn region_for(world: &Path, (x, z): (i32, i32)) -> std::path::PathBuf {
    crate::world::dimension_dir(world, OVERWORLD).join("region").join(region_name(x, z))
}

/// A chunk, an entity chunk or a chunk of points of interest of this version, as 26.3 wrote it.
fn age_to_26_3(root: &mut Nbt) {
    nbtio::set(root, "DataVersion", Nbt::Int(OF_26_3));
    age_biomes(root);
    nbtio::remove(root, "blending_data");
    rename_key(root, "status", "Status");
}

/// Data version of 26.3.
const OF_26_3: i32 = 5023;

/// The game writes `level.dat` back at each save, and the other files only when they change: a world
/// of 26.3 it has opened once is of 26.4 by its `level.dat`, and all the rest is still of 26.3. Each
/// file is converted for its own version: rules, clocks, weather, border, scores, players, chunks,
/// entities and points of interest are all there, at this opening and at the next one.
#[test]
fn a_world_whose_level_file_alone_is_current_keeps_everything() {
    use crate::blocks::probe::Probe;
    const CHUNKS: [(i32, i32); 2] = [(0, 0), (12, 0)];
    let (mut p, dir) = crate::tests_g3f13::open("mixed-world");
    let data = p.s.data.clone();
    p.s.load_now(&CHUNKS);
    let run = |p: &mut Probe, command: &str| {
        let source = p.s.server_source();
        assert!(p.s.perform(source, command).0, "{command}");
    };
    for command in [
        "gamerule minecraft:keep_inventory true",
        "gamerule minecraft:advance_time false",
        "time set 7777",
        "weather thunder 900s",
        "worldborder set 4321",
        "scoreboard objectives add coins dummy",
        "scoreboard players set Someone coins 17",
        "setblock 5 -60 5 minecraft:composter",
        "setblock 197 -60 5 minecraft:composter",
        "setblock 6 -60 5 minecraft:chest{Items:[{Slot:3b,id:\"minecraft:diamond\",count:9}]}",
        "setblock 7 -60 5 minecraft:oak_log[axis=x]",
        "setblock 198 -60 5 minecraft:gold_block",
        "summon minecraft:armor_stand 8.5 -60 8.5 {CustomName:\"near\",NoGravity:1b}",
        "summon minecraft:armor_stand 200.5 -60 8.5 {CustomName:\"far\",NoGravity:1b}",
    ] {
        run(&mut p, command);
    }
    p.s.save(true);
    drop(p);
    // Everything but `level.dat` goes back to 26.3.
    let overworld = crate::world::dimension_dir(&dir, OVERWORLD);
    let mut files = 0;
    for folder in [dir.join("data"), overworld.join("data"), dir.join("players").join("data")] {
        for path in dat_files(&folder) {
            let mut root = nbtio::read_dat(&path).expect("saved data");
            nbtio::set(&mut root, "DataVersion", Nbt::Int(OF_26_3));
            std::fs::write(&path, nbtio::gzip(&nbtio::encode_root(&root))).expect("saved data");
            files += 1;
        }
    }
    assert!(files >= 6, "{files} files: the case proves nothing");
    for sub in ["region", "entities", "poi"] {
        for entry in std::fs::read_dir(overworld.join(sub)).expect("regions") {
            let path = entry.expect("region").path();
            for mut root in saved_chunks(&path) {
                age_to_26_3(&mut root);
                let at = chunk_of(&root);
                if let Some(at) = at {
                    write_raw(&path, at, &root);
                }
            }
            if sub == "poi" {
                age_poi(&path);
            }
        }
    }
    let level = nbtio::read_dat(&dir.join("level.dat")).expect("level.dat");
    let version = level.get("Data").and_then(|d| nbtio::int(d, "DataVersion"));
    assert_eq!(version, Some(i64::from(crate::chunk::DATA_VERSION)));

    for opening in 1..=2 {
        let mut p = Probe::open(&dir, data.clone());
        let rule = |p: &Probe, name: &str| p.s.rule(&format!("minecraft:{name}"), name == "advance_time");
        assert!(rule(&p, "keep_inventory") && !rule(&p, "advance_time"), "opening {opening}: rules");
        assert_eq!(p.s.day_time(), 7777, "opening {opening}: clock");
        assert!(p.s.life.weather.thundering, "opening {opening}: weather");
        assert_eq!(p.s.cmd.border.size, 4321.0, "opening {opening}: border");
        assert_eq!(p.s.cmd.scores.objectives.len(), 1, "opening {opening}: scores");
        run(&mut p, "execute if score Someone coins matches 17");
        // Searched before their chunk is loaded.
        let farmer = Some(crate::poi::PoiType::Farmer);
        p.s.poi_read_unloaded([197, -60, 5], 1);
        assert_eq!(p.s.poi_type([197, -60, 5]), farmer, "opening {opening}: points of interest");
        p.s.load_now(&CHUNKS);
        assert_eq!(p.s.poi_type([5, -60, 5]), farmer);
        for ([x, z], block) in [([7, 5], "minecraft:oak_log[axis=x]"), ([198, 5], "minecraft:gold_block")] {
            assert_eq!(crate::blocks::probe::state_string(&p.s, p.s.get([x, -60, z])), block, "opening {opening}");
        }
        let chest = p.s.block_entity([6, -60, 5]).expect("chest");
        assert_eq!(nbtio::int(&nbtio::list(chest.get("Items"))[0], "count"), Some(9), "opening {opening}: contents");
        for name in ["near", "far"] {
            run(&mut p, &format!("execute if entity @e[type=minecraft:armor_stand,name={name}]"));
        }
        for at in CHUNKS {
            assert!(p.s.chunks[&at].as_ref().is_some_and(|c| opening == 2 || c.dirty), "chunk {at:?} saved converted");
        }
        p.s.save(true);
        drop(p);
        let region = saved_chunks(&overworld.join("region").join(region_name(0, 0)));
        for at in CHUNKS {
            let chunk = region.iter().find(|c| chunk_of(c) == Some(at)).expect("still there");
            assert_eq!(nbtio::int(chunk, "DataVersion"), Some(i64::from(crate::chunk::DATA_VERSION)), "chunk {at:?}");
            assert_eq!(chunk.get("status").and_then(Nbt::as_str), Some("minecraft:full"), "chunk {at:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the conversion must keep of a chunk as saved: its blocks (names without their states' order),
/// how many block entities and scheduled ticks it has, how long players stayed in it.
#[derive(Debug, PartialEq)]
struct Kept {
    blocks: std::collections::BTreeMap<i64, Vec<String>>,
    block_entities: usize,
    ticks: usize,
    inhabited: Option<i64>,
}

fn kept(root: &Nbt) -> Kept {
    let mut blocks = std::collections::BTreeMap::new();
    for section in nbtio::list(root.get("sections")) {
        let Some(states) = section.get("block_states") else { continue };
        let palette: Vec<String> = nbtio::list(states.get("palette")).iter().map(nbtio::unwrap_hetero).map(block_name).collect();
        let cells = match states.get("data") {
            Some(Nbt::LongArray(longs)) => {
                let bits = (usize::BITS - (palette.len() - 1).leading_zeros()).max(4) as usize;
                let per_long = 64 / bits;
                let cell = |i: usize| (longs[i / per_long] as u64 >> (i % per_long * bits)) as usize & ((1 << bits) - 1);
                (0..4096).map(|i| palette[cell(i)].clone()).collect()
            }
            _ => vec![palette[0].clone(); 4096],
        };
        if cells.iter().any(|name| name != "minecraft:air") {
            blocks.insert(nbtio::int(section, "Y").expect("section"), cells);
        }
    }
    Kept {
        blocks,
        block_entities: nbtio::list(root.get("block_entities")).len(),
        ticks: nbtio::list(root.get("block_ticks")).len() + nbtio::list(root.get("fluid_ticks")).len(),
        inhabited: nbtio::int(root, "InhabitedTime"),
    }
}

/// Name of a palette entry, in the form of either version.
fn block_name(entry: &Nbt) -> String {
    let name = entry.as_str().or_else(|| entry.get("id").or_else(|| entry.get("Name")).and_then(Nbt::as_str));
    name.expect("palette entry").to_owned()
}

/// A real world of an older version (`RUSTCRAFT_OLD_WORLD`, only ever copied): optimised, then on
/// another copy opened, loaded and saved, it keeps every block, block entity and tick.
#[test]
#[ignore = "needs RUSTCRAFT_OLD_WORLD"]
fn a_real_older_world_keeps_its_blocks() {
    use crate::blocks::probe::Probe;
    let world = std::path::PathBuf::from(std::env::var_os("RUSTCRAFT_OLD_WORLD").expect("RUSTCRAFT_OLD_WORLD"));
    let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data"));
    let regions = |dir: &Path| -> Vec<std::path::PathBuf> {
        let folder = crate::world::dimension_dir(dir, OVERWORLD).join("region");
        let mut files: Vec<_> = std::fs::read_dir(folder).expect("regions").map(|e| e.expect("region").path()).collect();
        files.retain(|f| f.extension().is_some_and(|e| e == "mca") && f.metadata().is_ok_and(|m| m.len() > 8192));
        files.sort();
        files
    };
    let copied = crate::tests::plain_copy(&world, "real-older");
    let mut before = std::collections::BTreeMap::new();
    for path in regions(&copied) {
        for root in saved_chunks(&path) {
            let status = root.get("Status").or_else(|| root.get("status")).and_then(Nbt::as_str);
            let finished = status == Some("minecraft:full");
            before.insert(chunk_of(&root).expect("chunk position"), (nbtio::int(&root, "DataVersion"), finished, kept(&root)));
        }
    }
    let older = before.values().filter(|(v, ..)| *v < Some(i64::from(crate::chunk::DATA_VERSION))).count();
    assert!(older > 0, "no chunk of an older version");
    // Optimised, every chunk is converted where it was; opened, those the generation had not finished go on.
    let compare = |dir: &Path, all: bool| {
        let mut seen = 0;
        for path in regions(dir) {
            for root in saved_chunks(&path) {
                let at = chunk_of(&root).expect("chunk position");
                let current = nbtio::int(&root, "DataVersion") == Some(i64::from(crate::chunk::DATA_VERSION));
                assert!(current || !all, "chunk {at:?} not converted");
                if let Some((.., was)) = before.get(&at).filter(|(_, finished, _)| current && (all || *finished)) {
                    let now = kept(&root);
                    let sections = |k: &Kept| k.blocks.keys().copied().collect::<Vec<_>>();
                    assert_eq!(sections(&now), sections(was), "sections of chunk {at:?} ({:?})", root.get("status"));
                    for (y, cells) in &now.blocks {
                        let changed = cells.iter().zip(&was.blocks[y]).enumerate().find(|(_, (a, b))| a != b);
                        assert_eq!(changed, None, "chunk {at:?}, section {y} ({:?})", root.get("status"));
                    }
                    assert_eq!((now.block_entities, now.ticks), (was.block_entities, was.ticks), "chunk {at:?}");
                    assert_eq!(now.inhabited, was.inhabited, "chunk {at:?}");
                    seen += 1;
                }
            }
        }
        seen
    };
    let progress = crate::storage::Optimize::default();
    crate::storage::optimize(&copied, false, &progress);
    assert_eq!(compare(&copied, true), before.len(), "every chunk is still there");

    let opened = crate::tests::plain_copy(&world, "real-older-2");
    let mut p = Probe::open(&opened, data.clone());
    let every: Vec<_> = before.keys().copied().collect();
    for some in every.chunks(64) {
        p.s.load_now(some);
    }
    p.s.save(true);
    drop(p);
    let saved = compare(&opened, false);
    eprintln!("{} chunks, {older} older, {saved} saved converted", before.len());
    assert!(saved > 0);
    // And once more, ticking.
    let mut p = Probe::open(&opened, data);
    for _ in 0..100 {
        p.s.game_tick();
        p.s.tick += 1;
    }
    p.s.save(true);
}

/// Where a chunk or an entity chunk says it is.
fn chunk_of(root: &Nbt) -> Option<(i32, i32)> {
    if let Some(Nbt::IntArray(at)) = root.get("Position") {
        return Some((at[0], at[1]));
    }
    Some((nbtio::int(root, "xPos")? as i32, nbtio::int(root, "zPos")? as i32))
}

/// The points of interest of a region file as 26.3 wrote them.
fn age_poi(path: &Path) {
    let mut f = RegionFile::open(path, true).unwrap();
    let (rx, rz) = region_of(path);
    for i in f.present().collect::<Vec<_>>() {
        let (x, z) = (rx * 32 + (i % 32) as i32, rz * 32 + (i / 32) as i32);
        let mut root = nbtio::parse_root(&f.read(i, x, z).unwrap().unwrap()).unwrap();
        nbtio::set(&mut root, "DataVersion", Nbt::Int(OF_26_3));
        f.write(i, x, z, &nbtio::encode_root(&root)).unwrap();
    }
    f.close().unwrap();
}

/// The `.dat` files of a folder and of those in it.
fn dat_files(folder: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    entries
        .map(|e| e.expect("entry").path())
        .flat_map(|path| if path.is_dir() { dat_files(&path) } else { vec![path] })
        .filter(|path| path.extension().is_some_and(|e| e == "dat"))
        .collect()
}
