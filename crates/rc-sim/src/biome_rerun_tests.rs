use rc_proto::nbt::Nbt;

use super::*;
use crate::nbtio;
use crate::old_world_tests::{below_zero_retrogen, snbt, write_raw};

const OVERWORLD: &str = "minecraft:overworld";
const SEED: i64 = 0x1234_5678_9abc_def0;
const AT: (i32, i32) = (-1, 7);
const H: Height = Height { min_y: -64, sections: 24 };
const NAMES: [&str; 2] = ["minecraft:plains", "minecraft:desert"];

/// Which of [`NAMES`] the cell (4 x 4 x 4 blocks, `y` clamped to the world) has: a mix, but around
/// y = 100 a single one.
fn cell(x: i32, y: i32, z: i32) -> usize {
    let y = y.clamp(-16, 79);
    if (20..30).contains(&y) { 1 } else { ((x * 31 + y * 17 + z * 7 + ((x * z) >> 1)) >> 1 & 1) as usize }
}

/// Section `y` of the chunk `at` as 26.3 wrote it.
fn old_section((cx, cz): (i32, i32), y: i32) -> Nbt {
    let of = |i: i32| cell(cx * 4 + (i & 3), y * 4 + (i >> 4), cz * 4 + (i >> 2 & 3));
    let bits = (0..64).fold(0u64, |bits, i| bits | (of(i) as u64) << i);
    snbt(&format!(
        r#"{{Y: {y}b, block_states: {{palette: ["minecraft:stone"]}}, SkyLight: [B; {}],
            biomes: {{palette: ["{}", "{}"], data: [L; {}L]}}}}"#,
        ["5b"; 2048].join(", "),
        NAMES[0],
        NAMES[1],
        bits as i64
    ))
}

/// The chunk `at` as 26.3 wrote it, at the step `status`.
fn old_chunk(at: (i32, i32), status: &str) -> Nbt {
    let mut root = snbt(&format!(
        r#"{{DataVersion: 5023, xPos: {}, zPos: {}, Status: "{status}", LastUpdate: 5L, InhabitedTime: 7L, isLightOn: 1b,
            block_entities: [{{id: "minecraft:chest", x: -9, y: 3, z: 120, Items: [{{Slot: 0b, id: "minecraft:apple", count: 3}}]}}],
            block_ticks: [{{i: "minecraft:sand", x: -9, y: 5, z: 120, t: 2, p: 0}}], fluid_ticks: [],
            PostProcessing: [], structures: {{starts: {{}}, References: {{}}}},
            Heightmaps: {{WORLD_SURFACE: [L; {}]}}}}"#,
        at.0,
        at.1,
        ["1L"; 37].join(", ")
    ));
    nbtio::set(&mut root, "sections", Nbt::List((-4..20).map(|y| old_section(at, y)).collect()));
    root
}

fn world(tag: &str) -> Dimension {
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-rerun-{tag}-{}", std::process::id())));
    Dimension::new(&dir, OVERWORLD, H).with_generator(Some("minecraft:noise")).with_seed(SEED)
}

fn write(dim: &Dimension, at: (i32, i32), root: &Nbt) {
    write_raw(&dim.region_path("region", at), at, root);
}

fn around(at: (i32, i32)) -> impl Iterator<Item = (i32, i32)> {
    (0..9).map(move |i| (at.0 + i % 3 - 1, at.1 + i / 3 - 1))
}

/// The biome of every block of a chunk that has them.
fn biomes(root: &Nbt) -> Vec<String> {
    let mut all = Vec::new();
    for s in list(root.get("sections")) {
        let mut container = s.get("biomes").expect("biomes").clone();
        let names = list(container.get("palette")).to_vec();
        let number = |e: &Nbt| names.iter().position(|n| n == e).map(|i| i as u32);
        let read = chunk::read_disk_container(
            Some(&mut container),
            SECTION_BIOMES,
            false,
            0,
            number,
            &mut false,
            Words::Copied,
        );
        let read = read.expect("one for each block");
        all.extend((0..SECTION_BIOMES).map(|i| names[read.get(i) as usize].as_str().expect("name").to_owned()));
    }
    all
}

/// What [`biomes`] must be: each block takes the cell the zoom of the game gives it among `cells`.
fn zoomed((cx, cz): (i32, i32), cells: impl Fn(i32, i32, i32) -> usize) -> Vec<String> {
    let seed = rc_worldgen::rng::biome_zoom_seed(SEED);
    let block = |i: i32| {
        let (x, y, z) = rc_worldgen::biome::zoom(seed, cx * 16 + (i & 15), (i >> 8) - 64, cz * 16 + (i >> 4 & 15));
        NAMES[cells(x, y, z)].to_owned()
    };
    (0..24 * 4096).map(block).collect()
}

fn status(root: &Nbt) -> &str {
    root.get("status").and_then(Nbt::as_str).expect("status")
}

/// A finished chunk of 26.3 is a finished chunk again: each block has the biome the game gives it,
/// those of the neighbours counted, and all the rest is as it was: blocks, light, contents, what waits.
/// Before, it was no longer finished, and terrain was made over it.
#[test]
fn a_finished_chunk_of_26_3_is_finished_again() {
    let dim = world("full");
    for at in around(AT) {
        write(&dim, at, &old_chunk(at, "minecraft:full"));
    }
    let before = old_chunk(AT, "minecraft:full");
    // The second time, the cells of the neighbours are known.
    for _ in 0..2 {
        let mut root = before.clone();
        assert_eq!(dim.upgrade_chunk(AT, &mut root), Ok(true), "to be saved");
        assert_eq!((status(&root), root.get("retrogen")), ("minecraft:full", None));
        assert!(biomes(&root) == zoomed(AT, cell), "biomes");
        for field in ["block_ticks", "structures", "LastUpdate", "InhabitedTime", "isLightOn"] {
            assert_eq!(root.get(field), before.get(field), "{field}");
        }
        assert_eq!(list(root.get("block_entities")).len(), 1);
        for (now, old) in list(root.get("sections")).iter().zip(list(before.get("sections"))) {
            assert!(now.get("noise_biomes").is_none());
            for field in ["Y", "block_states", "SkyLight"] {
                assert_eq!(now.get(field), old.get(field), "{field}");
            }
        }
    }
    let mut current = before;
    dim.upgrade_chunk(AT, &mut current).expect("converted");
    let once = current.clone();
    assert_eq!(dim.upgrade_chunk(AT, &mut current), Ok(false), "nothing more to do");
    assert_eq!(current, once);
}

/// A neighbour this version has already saved no longer has its cells: each is the biome of its lowest
/// corner. Those still as 26.3 left them count whatever their step.
#[test]
fn neighbours_already_saved_give_the_cells_of_their_blocks() {
    let dim = world("mixed");
    for (i, at) in around(AT).enumerate() {
        write(&dim, at, &old_chunk(at, ["minecraft:full", "minecraft:biomes", "minecraft:terrain"][i % 3]));
    }
    let east = (AT.0 + 1, AT.1);
    let mut saved = old_chunk(east, "minecraft:full");
    dim.upgrade_chunk(east, &mut saved).expect("converted");
    write(&dim, east, &saved);
    let of_blocks = biomes(&saved);
    let cells = |x: i32, y: i32, z: i32| {
        if (x >> 2, z >> 2) != east {
            return cell(x, y, z);
        }
        let (y, z, x) = (y.clamp(-16, 79) * 4 + 64, (z & 3) * 4, (x & 3) * 4);
        NAMES.iter().position(|n| *n == of_blocks[((y * 16 + z) * 16 + x) as usize]).expect("biome")
    };
    let mut root = old_chunk(AT, "minecraft:full");
    // At another opening nothing is known of the neighbours.
    let dim = dim.with_seed(SEED);
    dim.upgrade_chunk(AT, &mut root).expect("converted");
    let got = biomes(&root);
    assert!(got == zoomed(AT, cells));
    assert!(got != zoomed(AT, cell), "the case proves nothing");
}

/// Next to a chunk the world does not have, the cells of the edge go on.
#[test]
fn the_edge_goes_on_where_there_is_no_neighbour() {
    let dim = world("alone");
    let mut root = old_chunk(AT, "minecraft:full");
    dim.upgrade_chunk(AT, &mut root).expect("converted");
    let (x0, z0) = (AT.0 * 4, AT.1 * 4);
    let edge = |x: i32, y: i32, z: i32| cell(x.clamp(x0, x0 + 3), y, z.clamp(z0, z0 + 3));
    assert!(biomes(&root) == zoomed(AT, edge));
}

/// A neighbour the disk fails to give for a while is not one the world does not have: nothing is made,
/// and the chunk has its true biomes once the disk is back. Before, the edge went on for good.
#[test]
fn a_neighbour_the_disk_fails_to_give_is_waited_for() {
    let dim = world("beside-unread");
    for at in around(AT) {
        write(&dim, at, &old_chunk(at, "minecraft:full"));
    }
    // The chunks to the east are in another file, which another program holds.
    let east = dim.region_path("region", (AT.0 + 1, AT.1));
    assert_ne!(east, dim.region_path("region", AT), "setup: another file");
    let Some(held) = crate::tests_ecarts_m24::hold(&east) else { return };
    let before = old_chunk(AT, "minecraft:full");
    let got = dim.upgrade_chunk(AT, &mut before.clone());
    assert!(matches!(&got, Err(Skip::BesideUnread(why)) if why.may_pass()), "{got:?}");
    let data = rc_testdata::version_data().expect("version data missing");
    let states = crate::states::States::new(&data, vec!["minecraft:plains".into(), "minecraft:desert".into()]);
    let read = dim.load_split_with(&[AT], &data, &states, 1, crate::world::LoadPlan::from_switches());
    assert!(matches!(&read[..], [(AT, crate::world::Load::Unreadable(why))] if why.may_pass()), "{read:?}");
    drop(held);
    let mut root = before;
    assert_eq!(dim.upgrade_chunk(AT, &mut root), Ok(true));
    assert!(biomes(&root) == zoomed(AT, cell));
}

/// An unfinished chunk comes back to its own step, and keeps its cells while the generation reads
/// them; one that had not come to its biomes is not touched.
#[test]
fn an_unfinished_chunk_comes_back_to_its_step() {
    let dim = world("unfinished");
    for (old, now, cells, blocks) in [
        ("minecraft:terrain", "minecraft:terrain", true, true),
        ("minecraft:features", "minecraft:features", false, true),
        ("minecraft:light", "minecraft:light", false, true),
        ("minecraft:spawn", "minecraft:spawn", false, true),
        ("minecraft:biomes", "minecraft:noise_biomes", true, false),
        ("minecraft:structure_starts", "minecraft:structure_starts", true, false),
    ] {
        let mut root = old_chunk(AT, old);
        dim.upgrade_chunk(AT, &mut root).expect("converted");
        assert_eq!((status(&root), root.get("retrogen")), (now, None), "{old}");
        let kept = list(root.get("sections")).iter().all(|s| s.get("noise_biomes").is_some());
        let given = list(root.get("sections")).iter().all(|s| s.get("biomes").is_some());
        assert_eq!((kept, given), (cells, blocks), "{old}");
    }
}

/// Of the chunks of before 1.18, whose part under y = 0 is still to be made, only those with their
/// terrain have their biomes here; the others go through the generation as they are.
#[test]
fn a_chunk_without_its_lower_part_waits_for_the_generation() {
    let dim = world("below-zero");
    let of_target = |target: &str| {
        let mut root = old_chunk(AT, "minecraft:full");
        dim.upgrade_chunk(AT, &mut root).expect("converted");
        nbtio::set(&mut root, "status", Nbt::String("minecraft:empty".into()));
        nbtio::set(&mut root, "retrogen", below_zero_retrogen(target));
        root
    };
    for target in ["minecraft:full", "minecraft:features", "minecraft:biomes"] {
        let before = of_target(target);
        let mut root = before.clone();
        assert_eq!(dim.upgrade_chunk(AT, &mut root), Ok(false), "{target}");
        assert_eq!(root, before, "{target}");
    }
}

/// Cells that cannot be read make a damaged chunk, for the game too, never one of plains.
#[test]
fn damaged_cells_are_no_plains() {
    let dim = world("damaged");
    let mut root = old_chunk(AT, "minecraft:full");
    let Some(Nbt::List(sections)) = get_mut(&mut root, "sections") else { panic!("sections") };
    let two = snbt(r#"{palette: ["minecraft:plains", "minecraft:desert"], data: [L; 1L, 2L, 3L]}"#);
    set(&mut sections[3], "biomes", two);
    assert!(matches!(dim.upgrade_chunk(AT, &mut root), Err(Skip::Corrupt(_))));
}

/// A height the file says nothing of has biomes too: those of the game where there is none.
#[test]
fn a_missing_section_has_its_biomes() {
    let dim = world("missing");
    let mut root = old_chunk(AT, "minecraft:full");
    let Some(Nbt::List(sections)) = get_mut(&mut root, "sections") else { panic!("sections") };
    sections.truncate(20);
    dim.upgrade_chunk(AT, &mut root).expect("converted");
    let sections = list(root.get("sections"));
    assert_eq!(sections.len(), 24);
    let top = snbt(r#"{Y: 19b, biomes: {palette: ["minecraft:plains"]}}"#);
    assert_eq!(sections.last(), Some(&top));
}
