//! Chunks of older versions: the entities they hold themselves (worlds of 1.16.5 and older, and the
//! chunks the generation completes) and the blocks their conversion marked. The rules of the marks
//! are tested in `upgrade_data.rs`. Fresh flat world; the 26.3 data cache and the client jar are
//! required (absent: FAILURE).

use std::path::Path;
use std::sync::Arc;

use rc_proto::nbt::Nbt;

use crate::blocks::probe::{Probe, state_string};
use crate::blocks::{P, flag};
use crate::dims::OVERWORLD;
use crate::loader::{Read, Unread};
use crate::nbtio::{self, list, set};
use crate::region::Unreadable;
use crate::server::Server;
use crate::tests_g3f13::{finish, open, reopen};
use crate::upgrade_data::FIELD;
use crate::world::Load;

/// Where a crafted chunk arrives, outside the loaded area (chunks -2..=9 by -2..=2).
const AT: (i32, i32) = (12, 0);
/// Loaded chunk it is a copy of.
const WORKSHOP: (i32, i32) = (8, 0);
/// Loaded chunk whose file is changed between two openings.
const HOME: (i32, i32) = (5, 0);

fn compound(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn text(s: &str) -> Nbt {
    Nbt::String(s.to_owned())
}

/// Entity `id` of UUID `n` on the ground of chunk `ch`, `x` blocks from its corner.
fn entity(id: &str, n: i32, ch: (i32, i32), x: f64, more: Vec<(&str, Nbt)>) -> Nbt {
    let pos = [f64::from(ch.0 * 16) + x, -60.0, f64::from(ch.1 * 16) + 8.5];
    let mut fields = vec![
        ("id", text(id)),
        ("UUID", Nbt::IntArray(vec![7, 7, 7, n])),
        ("Pos", Nbt::List(pos.map(Nbt::Double).into())),
        ("OnGround", Nbt::Byte(1)),
    ];
    fields.extend(more);
    compound(fields)
}

fn item_stack(id: &str) -> Nbt {
    compound(vec![("id", text(id)), ("count", Nbt::Int(1))])
}

/// One entity of each family the server simulates its own way, a rider, and an armor stand.
fn one_of_each(ch: (i32, i32)) -> Vec<Nbt> {
    let still = || ("NoAI", Nbt::Byte(1));
    let rider = entity("minecraft:zombie", 2, ch, 2.5, vec![still()]);
    vec![
        entity("minecraft:pig", 1, ch, 1.5, vec![still()]),
        entity("minecraft:chicken", 3, ch, 2.5, vec![still(), ("Passengers", Nbt::List(vec![rider]))]),
        entity("minecraft:item", 4, ch, 4.5, vec![("Item", item_stack("minecraft:diamond"))]),
        entity("minecraft:experience_orb", 5, ch, 6.5, vec![("Value", Nbt::Short(3))]),
        entity("minecraft:chest_minecart", 6, ch, 8.5, Vec::new()),
        entity("minecraft:arrow", 7, ch, 10.5, vec![("inGround", Nbt::Byte(1))]),
        entity("minecraft:armor_stand", 8, ch, 12.5, Vec::new()),
    ]
}

/// Every UUID of [`one_of_each`] (the last number).
const ALL: [i32; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

fn uuid(n: i32) -> u128 {
    nbtio::uuid(Some(&Nbt::IntArray(vec![7, 7, 7, n]))).expect("UUID")
}

/// Those of our entities that live in the world, each as many times as it is there, by family.
fn alive(s: &Server) -> Vec<i32> {
    let mobs = s.mobs.list.iter().filter(|m| !m.removed).map(|m| m.uuid);
    let items = s.life.drops.iter().map(|d| d.uuid);
    let orbs = s.life.orbs.iter().map(|o| o.uuid);
    let carts = s.carts.list.iter().flatten().map(|c| c.uuid);
    let projectiles = s.proj.list.iter().map(|p| p.uuid);
    let stands = s.deco_living();
    let stands = stands.iter().map(|l| l.uuid);
    let all: Vec<u128> = mobs.chain(items).chain(orbs).chain(carts).chain(projectiles).chain(stands).collect();
    ALL.into_iter().flat_map(|n| all.iter().filter(move |u| **u == uuid(n)).map(move |_| n)).collect()
}

/// UUID numbers of the entities the next save writes in the entity file of `ch`, riders apart;
/// `None` when it does not write that chunk.
fn saved_in_folder(s: &mut Server, ch: (i32, i32)) -> Option<Vec<i32>> {
    let mut jobs = Vec::new();
    s.drops_save_jobs(&mut jobs);
    let bytes = jobs.into_iter().find_map(|j| match j {
        crate::save::Job::Chunk { cx, cz, nbt, .. } if (cx, cz) == ch => Some(nbt),
        _ => None,
    })?;
    let root = nbtio::parse_root(&bytes).expect("entity chunk");
    let numbers = |e: &Nbt| match e.get("UUID") {
        Some(Nbt::IntArray(u)) => u[3],
        other => panic!("UUID {other:?}"),
    };
    let mut found: Vec<i32> = list(root.get("Entities")).iter().map(numbers).collect();
    found.sort_unstable();
    Some(found)
}

fn chunk(s: &Server, ch: (i32, i32)) -> &crate::chunk::Chunk {
    s.chunks.get(&ch).and_then(Option::as_ref).expect("loaded chunk")
}

/// Chunk `AT` as the disk gives it: a copy of the workshop holding `entities`, and `in_folder` what
/// the entity file has for it.
fn read_at(s: &Server, entities: Vec<Nbt>, in_folder: Option<Vec<Nbt>>) -> Read {
    let mut c = chunk(s, WORKSHOP).clone();
    (c.x, c.z) = AT;
    set(&mut c.root, "entities", Nbt::List(entities));
    let folder = in_folder.map(|l| compound(vec![("Entities", Nbt::List(l))]));
    Read {
        chunks: vec![(AT, Load::Loaded(Box::new(c)))],
        entities: vec![(AT, folder)],
        poi: Vec::new(),
        too_old_entities: Vec::new(),
        too_old_poi: Vec::new(),
        unread: Vec::new(),
    }
}

// ---------- Entities held by a chunk ----------

/// Changes the saved chunk `c` of the Overworld of `dir`.
fn rewrite(dir: &Path, c: (i32, i32), change: impl FnOnce(&mut Nbt)) {
    let path = crate::world::dimension_dir(dir, OVERWORLD).join("region").join(crate::region::region_name(c.0, c.1));
    let bytes = crate::old_world_tests::read_raw(&path, c).expect("saved chunk");
    let mut root = nbtio::parse_root(&bytes).expect("chunk");
    change(&mut root);
    crate::old_world_tests::write_raw(&path, c, &root);
}

fn saved_and_closed(mut p: Probe) -> Arc<rc_data::VersionData> {
    p.s.stop_gen();
    p.s.stop_parked();
    p.s.save(true);
    p.s.data.clone()
}

/// The animals, items, minecarts, arrows and armor stands of a world of 1.16.5 or older are in its
/// chunks: they live as soon as the chunk is read, riders on their mounts, then belong to the
/// entity file: neither lost nor doubled at the next openings. Before: none of them ever appeared.
#[test]
fn entities_of_an_old_chunk_live_and_move_to_the_entity_file() {
    let (mut p, dir) = open("am6-disk");
    // Saved, so that there is a chunk in the file.
    p.s.chunks.get_mut(&HOME).and_then(Option::as_mut).expect("chunk").dirty = true;
    let data = saved_and_closed(p);
    rewrite(&dir, HOME, |root| set(root, "entities", Nbt::List(one_of_each(HOME))));
    for opening in 1..=3 {
        let p = reopen(&dir, data.clone());
        assert_eq!(alive(&p.s), ALL, "opening {opening}");
        let mob = |n: i32| p.s.mobs.list.iter().find(|m| m.uuid == uuid(n)).expect("mob");
        assert_eq!(mob(2).mount.vehicle, Some(mob(3).id), "opening {opening}: the rider");
        assert!(chunk(&p.s, HOME).root.get("entities").is_none(), "opening {opening}: still in the chunk");
        saved_and_closed(p);
    }
    let p = reopen(&dir, data);
    finish(p, dir);
}

/// An entity saved both in the chunk and in the entity file (the save of a world being converted
/// was cut short) is there once, the one of the chunk, which the game reads first; the others of
/// the file stay.
#[test]
fn an_entity_in_both_places_is_the_one_of_the_chunk() {
    let (mut p, dir) = open("am6-both");
    let folder = vec![
        entity("minecraft:item", 4, AT, 14.5, vec![("Item", item_stack("minecraft:stone"))]),
        entity("minecraft:pig", 1, AT, 14.5, Vec::new()),
        entity("minecraft:cow", 2, AT, 3.5, Vec::new()),
    ];
    let own =
        one_of_each(AT).into_iter().filter(|e| [Some(uuid(1)), Some(uuid(4))].contains(&nbtio::uuid(e.get("UUID"))));
    let read = read_at(&p.s, own.collect(), Some(folder));
    p.s.adopt_read(&[AT], read);
    assert_eq!(alive(&p.s), [1, 2, 4]);
    let item = p.s.life.drops.iter().find(|d| d.uuid == uuid(4)).expect("item");
    assert_eq!(item.stack.id, "minecraft:diamond");
    let pig = p.s.mobs.list.iter().find(|m| m.uuid == uuid(1)).expect("pig");
    assert_eq!(pig.pos()[0], f64::from(AT.0 * 16) + 1.5);
    assert_eq!(saved_in_folder(&mut p.s, AT), Some(vec![1, 2, 4]));
    finish(p, dir);
}

/// The disk fails to give the entity file for a moment: the entities of the chunk, which could not
/// be saved in it, wait in the chunk, and live once the file is read.
#[test]
fn entities_of_the_chunk_wait_for_their_unread_file() {
    let (mut p, dir) = open("am6-unread");
    let mut read = read_at(&p.s, one_of_each(AT), None);
    read.unread.push(Unread { folder: "entities", chunk: AT, why: Unreadable::Io("busy".into()) });
    p.s.adopt_read(&[AT], read);
    assert_eq!(alive(&p.s), [0; 0]);
    assert_eq!(list(chunk(&p.s, AT).root.get("entities")).len(), one_of_each(AT).len(), "saved with them");

    let mut late = read_at(&p.s, Vec::new(), None);
    late.chunks.clear();
    p.s.adopt_read(&[AT], late);
    assert_eq!(alive(&p.s), ALL);
    assert!(chunk(&p.s, AT).root.get("entities").is_none() && chunk(&p.s, AT).dirty);
    assert_eq!(saved_in_folder(&mut p.s, AT), Some(vec![1, 3, 4, 5, 6, 7, 8]), "the rider is in its mount");
    finish(p, dir);
}

/// The blocks of the chunk are read after a failure, its entity file was read in time: the entities
/// of the chunk join those that live already.
#[test]
fn entities_of_a_chunk_read_late_join_the_others() {
    let (mut p, dir) = open("am6-late");
    let cow = entity("minecraft:cow", 1, AT, 14.5, Vec::new());
    let mut read = read_at(&p.s, Vec::new(), Some(vec![cow]));
    read.chunks = vec![(AT, Load::Unreadable(Unreadable::Io("busy".into())))];
    p.s.adopt_read(&[AT], read);
    assert_eq!(alive(&p.s), [1], "setup");
    let others = one_of_each(AT).split_off(1);
    let mut late = read_at(&p.s, others, None);
    late.entities.clear();
    p.s.adopt_read(&[], late);
    assert_eq!(alive(&p.s), ALL);
    finish(p, dir);
}

/// A chunk with blocks this version does not know is never written back: its entities live, and
/// once they are in the entity file those it still holds no longer count.
#[test]
fn a_chunk_never_rewritten_gives_its_entities_once() {
    let (mut p, dir) = open("am6-lossy");
    let lossy = |s: &Server, in_folder| {
        let mut read = read_at(s, one_of_each(AT), in_folder);
        let Load::Loaded(c) = &mut read.chunks[0].1 else { panic!("chunk") };
        c.lossy = true;
        read
    };
    // The whole of it died: the entity file holds an empty chunk.
    let read = lossy(&p.s, Some(Vec::new()));
    p.s.adopt_read(&[AT], read);
    assert_eq!(alive(&p.s), [0; 0], "back at each opening");
    p.s.chunks.remove(&AT);
    p.s.entities.remove(&AT);
    for adopted in [&mut p.s.mobs.adopted, &mut p.s.proj.adopted, &mut p.s.carts.adopted, &mut p.s.deco.adopted] {
        adopted.remove(&AT);
    }
    let read = lossy(&p.s, None);
    p.s.adopt_read(&[AT], read);
    assert_eq!(alive(&p.s), ALL);
    assert_eq!(saved_in_folder(&mut p.s, AT), Some(vec![1, 3, 4, 5, 6, 7, 8]));
    finish(p, dir);
}

/// What a chunk brings out of the generation (an old chunk it completed, the chest minecart of a new
/// mineshaft) lives at once, once. Before: only the mobs and the decorations did; items, orbs,
/// arrows and minecarts did not move and could not be used before the next opening.
#[test]
fn entities_out_of_the_generation_live_at_once() {
    let (mut p, dir) = open("am6-generated");
    p.s.gen_arrived(vec![(HOME, one_of_each(HOME))], Vec::new(), Vec::new());
    assert_eq!(alive(&p.s), ALL);
    p.s.gen_arrived(vec![(HOME, one_of_each(HOME))], Vec::new(), Vec::new());
    assert_eq!(alive(&p.s), ALL, "already in the world");
    assert_eq!(saved_in_folder(&mut p.s, HOME), Some(vec![1, 3, 4, 5, 6, 7, 8]));
    finish(p, dir);
}

/// The surface of a world of before 1.18 is completed by the generation, which hands its entities and
/// its marked blocks over: both are taken up in the same opening, and once.
#[test]
fn an_old_chunk_completed_by_the_generation_keeps_its_entities_and_marks() {
    let (mut p, dir) = open("am6-completed");
    let fence = [HOME.0 * 16 + 12, -60, 4];
    for (x, name) in [(fence[0], "minecraft:oak_fence"), (fence[0] + 1, "minecraft:stone")] {
        let state = p.s.default_state(name);
        p.s.set_block([x, -60, 4], state, flag::CLIENTS | flag::KNOWN_SHAPE | flag::SKIP_ON_PLACE);
    }
    let data = saved_and_closed(p);
    rewrite(&dir, HOME, |root| {
        set(root, "Status", text("minecraft:empty"));
        set(root, "below_zero_retrogen", compound(vec![("target_status", text("minecraft:spawn"))]));
        set(root, "entities", Nbt::List(one_of_each(HOME)));
        set(root, FIELD, upgrade_data(fence));
    });
    for opening in 1..=2 {
        let mut p = reopen(&dir, data.clone());
        p.s.wake_chunks();
        assert_eq!(alive(&p.s), ALL, "opening {opening}");
        assert!(state_string(&p.s, p.s.get(fence)).contains("east=true"), "opening {opening}: fence not joined");
        assert!(chunk(&p.s, HOME).root.get(FIELD).is_none(), "opening {opening}");
        saved_and_closed(p);
    }
    let p = reopen(&dir, data);
    finish(p, dir);
}

// ---------- Marked blocks ----------

/// `UpgradeData` with the cell `at` marked, the lists of a section outside the world and an empty one.
fn upgrade_data(at: P) -> Nbt {
    let cell = |[x, y, z]: P| (y & 15) << 8 | (z & 15) << 4 | (x & 15);
    let lists = vec![("0", vec![cell(at)]), ("3", Vec::new()), ("40", vec![5])];
    let lists = lists.into_iter().map(|(k, cells)| (k, Nbt::IntArray(cells))).collect();
    compound(vec![("Sides", Nbt::Byte(0)), ("Indices", compound(lists))])
}

/// A fence marked by the conversion, stone to its east, in chunk `AT` just read.
fn marked_fence_arrives(s: &mut Server) -> P {
    let place = |s: &mut Server, x: i32, name: &str| {
        let state = s.default_state(name);
        s.set_block([WORKSHOP.0 * 16 + x, -60, 4], state, flag::CLIENTS | flag::KNOWN_SHAPE | flag::SKIP_ON_PLACE);
    };
    place(s, 12, "minecraft:oak_fence");
    place(s, 13, "minecraft:stone");
    let fence = [AT.0 * 16 + 12, -60, 4];
    let mut read = read_at(s, Vec::new(), None);
    let Load::Loaded(c) = &mut read.chunks[0].1 else { panic!("chunk") };
    set(&mut c.root, FIELD, upgrade_data(fence));
    s.adopt_read(&[AT], read);
    fence
}

fn neighbours_arrive(s: &mut Server) {
    let around: Vec<(i32, i32)> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| (AT.0 + x, AT.1 + z))).collect();
    s.load_now(&around);
    s.wake_chunks();
}

/// The marks wait for the neighbours of their chunk, saved meanwhile in the game's form, then run
/// once: the fence joins the stone and the chunk is saved without them. Before: they stayed in the
/// chunk for ever, the fences, panes and chests of a world from before 1.13 never joined.
#[test]
fn marks_of_the_conversion_run_when_the_neighbours_are_there() {
    let (mut p, dir) = open("am6-marks");
    let fence = marked_fence_arrives(&mut p.s);
    p.s.wake_chunks();
    assert!(state_string(&p.s, p.s.get(fence)).contains("east=false"), "a neighbour is missing");

    let (data, states, height) = (p.s.data.clone(), p.s.states.clone(), p.s.dim.height);
    let c = p.s.chunks.get_mut(&AT).and_then(Option::as_mut).expect("chunk");
    let kept = c.root.get(FIELD).cloned();
    let written = c.encode_for_save(&data, &states, height, 0, |root| root.get(FIELD).cloned()).expect("written");
    let indices =
        compound(vec![("0", upgrade_data(fence).get("Indices").and_then(|i| i.get("0")).cloned().expect("list"))]);
    assert_eq!(written, Some(compound(vec![("Indices", indices), ("Sides", Nbt::Byte(0))])));
    assert_eq!(c.root.get(FIELD), kept.as_ref(), "those in memory still wait");
    c.dirty = false;

    neighbours_arrive(&mut p.s);
    assert!(state_string(&p.s, p.s.get(fence)).contains("east=true"), "the marked fence is not joined");
    assert!(chunk(&p.s, AT).root.get(FIELD).is_none() && chunk(&p.s, AT).dirty, "done again at each opening");
    finish(p, dir);
}

/// The debug world refuses every block placed: it takes the marks away and changes nothing.
#[test]
fn the_debug_world_drops_the_marks_of_the_conversion() {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-am6-debug-{}", std::process::id())));
    let data = Arc::new(rc_testdata::version_data().expect("game data"));
    let mut w = crate::newworld::NewWorld::new("am6-debug");
    w.preset = crate::newworld::Preset::Debug;
    crate::newworld::create_world(&dir, &data, &w).expect("creation");
    let mut p = crate::other_dimension_send_tests::open_world(&dir);
    p.s.load_now(&[WORKSHOP]);
    // The blocks are laid as in an ordinary world: this one refuses them.
    p.s.debug_world = false;
    let fence = marked_fence_arrives(&mut p.s);
    p.s.debug_world = true;
    neighbours_arrive(&mut p.s);
    assert!(chunk(&p.s, AT).root.get(FIELD).is_none());
    assert!(state_string(&p.s, p.s.get(fence)).contains("east=false"));
    finish(p, dir);
}

/// An unfinished chunk is written with the marks in the game's form too.
#[test]
fn an_unfinished_chunk_writes_its_marks_like_the_game() {
    let (p, dir) = open("am6-proto");
    let (data, states) = (&p.s.data, &p.s.states);
    let jar = crate::registries::client_jar(data).expect("client jar");
    let decor = rc_worldgen::decor_data::DecorData::from_jar(&jar).expect("decoration data");
    let blocks = rc_worldgen::decor_blocks::Blocks::new(data, &decor).expect("decoration blocks");
    let conv = crate::generation_nbt::Conv::new(data, states, &blocks, p.s.dim.height, &states.biome_names);
    let status = crate::generation_nbt::TERRAIN;
    let mut root = compound(vec![
        ("DataVersion", Nbt::Int(crate::chunk::DATA_VERSION)),
        ("Status", text(status)),
        ("xPos", Nbt::Int(AT.0)),
        ("zPos", Nbt::Int(AT.1)),
        (
            FIELD,
            compound(vec![("Sides", Nbt::Byte(-128)), ("Indices", compound(vec![("40", Nbt::IntArray(vec![5]))]))]),
        ),
    ]);
    let written = |root: &Nbt| {
        let (dc, _, _) = conv.from_nbt(root).expect("unfinished chunk");
        conv.proto_nbt(&dc, status, 0, &[]).get(FIELD).cloned()
    };
    assert_eq!(written(&root), Some(compound(vec![("Sides", Nbt::Byte(-128))])));
    set(&mut root, FIELD, compound(vec![("Sides", Nbt::Byte(0))]));
    assert_eq!(written(&root), None);
    finish(p, dir);
}

/// A chest read with its loot still sealed is empty, whatever its chunk holds beside the table; one
/// whose table has a name no identifier allows keeps its stacks.
#[test]
fn a_sealed_chest_is_read_empty() {
    let chest = |table: &str| {
        let mut stack = item_stack("minecraft:diamond");
        set(&mut stack, "Slot", Nbt::Byte(4));
        compound(vec![("id", text("minecraft:chest")), ("LootTable", text(table)), ("Items", Nbt::List(vec![stack]))])
    };
    let read = |mut be: Nbt| {
        crate::loot::be::settle_read(&mut be);
        list(be.get("Items")).len()
    };
    assert_eq!(read(chest("minecraft:chests/simple_dungeon")), 0);
    assert_eq!(read(chest("Not A Table")), 1);
}
