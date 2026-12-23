//! Where a portal leads: the chunks a Nether portal search read from disk are not read again, the
//! portal chosen is the one the whole read chose, ties go to the game's first; an End gateway's exit
//! is looked for several chunks at a time, on whole chunks, and a known exit is loaded before the
//! arrival is worked out.

use std::path::{Path, PathBuf};

use rc_proto::nbt::Nbt;

use crate::blocks::{P, flag};
use crate::dims::{END, NETHER, OVERWORLD, TicketSpot, Transition};
use crate::newworld::{NewWorld, Preset};
use crate::portal_tests::open_world;
use crate::server::Server;

/// A new world in a folder of its own, flat for the searches (nothing to generate but layers).
fn new_world(tag: &str, seed: i64, preset: Preset) -> Option<(Server, PathBuf)> {
    new_world_with(tag, seed, preset, |_| ())
}

/// `new_world`, its settings changed by `settings` before it opens.
fn new_world_with(tag: &str, seed: i64, preset: Preset, settings: impl FnOnce(&Path)) -> Option<(Server, PathBuf)> {
    let data = std::sync::Arc::new(rc_testdata::version_data()?);
    crate::registries::client_jar(&data)?;
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-portals-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = seed;
    w.preset = preset;
    crate::newworld::create_world(&dir, &data, &w).expect("creation");
    settings(&dir);
    Some((open_world(&dir, data), dir))
}

fn reopen(mut s: Server, dir: &Path) -> Server {
    s.stop_gen();
    s.stop_parked();
    s.save(true);
    let data = s.data.clone();
    drop(s);
    open_world(dir, data)
}

/// The six blocks of a portal, two wide from its low corner along x, without a frame.
fn portal_blocks(at: P) -> impl Iterator<Item = P> {
    (0..2).flat_map(move |w| (0..3).map(move |h| [at[0] + w, at[1] + h, at[2]]))
}

fn write_portal(s: &mut Server, at: P, block: &str) {
    let chunks: Vec<_> = [at[0] >> 4, (at[0] + 1) >> 4].map(|x| (x, at[2] >> 4)).to_vec();
    s.load_now(&chunks[..if chunks[0] == chunks[1] { 1 } else { 2 }]);
    let state = s.default_state(block);
    for p in portal_blocks(at) {
        s.set_block(p, state, flag::CLIENTS | flag::KNOWN_SHAPE);
        assert_eq!(s.get(p), state, "{block} at {p:?}");
    }
}

/// Exit point the searches start from, far from the world spawn: nothing around it is in memory.
const EXIT: P = [1000, 70, 1000];

/// An item farm through a portal: the first item reads the chunks around the exit, the following
/// ones read nothing any more, one arriving a few blocks aside included.
#[test]
fn the_following_entities_read_nothing_to_find_the_portal() {
    let Some((mut s, dir)) = new_world("memory", 5, Preset::Flat) else { return };
    let near = [1040, 70, 980];
    write_portal(&mut s, near, "minecraft:nether_portal");
    write_portal(&mut s, [900, 70, 1100], "minecraft:nether_portal");
    let mut s = reopen(s, &dir);
    let _ = s.dim.region_files.take_threads();
    assert_eq!(s.find_closest_portal(EXIT, false), Some(near));
    assert!(!s.dim.region_files.take_threads().is_empty(), "the first search reads the saved chunks");
    for aside in 0..4 {
        assert_eq!(s.find_closest_portal([EXIT[0] + aside, 71, EXIT[2] - aside], false), Some([near[0], 71, near[2]]));
    }
    let threads = s.dim.region_files.take_threads();
    assert!(threads.is_empty(), "chunks read again for the following entities by {threads:?}");
}

/// The same searches, with and without what the previous ones left, choose the same portals while
/// the world changes under them: portal broken once loaded, built where none was remembered, another
/// dimension visited in between.
#[test]
fn remembered_chunks_choose_the_same_portal_as_the_whole_read() {
    let portals = [[1040, 70, 980], [900, 70, 1100], [1100, -20, 1090], [1010, 100, 890]];
    let searches = |remember: bool| -> Option<Vec<Option<P>>> {
        let (mut s, dir) = new_world(&format!("same-{remember}"), 6, Preset::Flat)?;
        for at in portals {
            write_portal(&mut s, at, "minecraft:nether_portal");
        }
        let mut s = reopen(s, &dir);
        let mut chosen = Vec::new();
        let around = |s: &mut Server, chosen: &mut Vec<Option<P>>| {
            // Steps of 37 blocks: the square searched moves over chunks already read and new ones.
            for (dx, dz) in [(0, 0), (37, 0), (0, -74), (-111, 37), (74, 111), (400, 400)] {
                let from = [EXIT[0] + dx, EXIT[1], EXIT[2] + dz];
                for to_nether in [false, true] {
                    chosen.push(s.find_closest_portal_with(from, to_nether, remember));
                }
            }
        };
        chosen.push(s.find_closest_portal_with(EXIT, false, remember));
        write_portal(&mut s, portals[0], "minecraft:air");
        chosen.push(s.find_closest_portal_with(EXIT, false, remember));
        around(&mut s, &mut chosen);
        // A chunk read and found without a portal gets one.
        write_portal(&mut s, [1003, 70, 1010], "minecraft:nether_portal");
        chosen.push(s.find_closest_portal_with(EXIT, false, remember));
        // The Nether at the same coordinates has none; back, nothing changed.
        chosen.push(s.in_world(NETHER, |s| s.find_closest_portal_with(EXIT, false, remember)));
        s.in_world(NETHER, |s| write_portal(s, [990, 70, 990], "minecraft:nether_portal"));
        chosen.push(s.in_world(NETHER, |s| s.find_closest_portal_with(EXIT, false, remember)));
        around(&mut s, &mut chosen);
        write_portal(&mut s, [1003, 70, 1010], "minecraft:air");
        around(&mut s, &mut chosen);
        assert_eq!(s.dim.name, OVERWORLD);
        Some(chosen)
    };
    let (Some(whole), Some(remembered)) = (searches(false), searches(true)) else { return };
    assert_eq!(remembered, whole);
    assert_eq!(whole[0], Some(portals[0]));
    assert_eq!(whole[1], Some([1010, 100, 890]), "the broken portal is forgotten");
    let after = 2 + 12;
    let built = [Some([1003, 70, 1010]), None, Some([991, 70, 990])];
    assert_eq!(whole[after..after + 3], built, "portal built, then the Nether without and with one");
}

/// Two portals at the same distance and height: the game keeps the first in its walk of the
/// chunks, whose rows go along x. Read from disk or in memory.
#[test]
fn portals_at_the_same_distance_go_to_the_first_row_of_chunks() {
    let Some((mut s, dir)) = new_world("tie", 7, Preset::Flat) else { return };
    // Nearest blocks [980, 70, 1000], in chunk (61, 62), and [1000, 70, 980], in chunk (62, 61).
    write_portal(&mut s, [979, 70, 1000], "minecraft:nether_portal");
    write_portal(&mut s, [1000, 70, 980], "minecraft:nether_portal");
    assert_eq!(s.find_closest_portal(EXIT, false), Some([1000, 70, 980]), "in memory");
    let mut s = reopen(s, &dir);
    assert_eq!(s.find_closest_portal(EXIT, false), Some([1000, 70, 980]), "from disk");
}

/// A world whose End is made of flat `layers` alone.
fn flat_end(tag: &str, seed: i64, layers: &str) -> Option<(Server, PathBuf)> {
    let generator = format!(
        r#"{{"type":"minecraft:flat","settings":{{"biome":"minecraft:the_end","layers":[{layers}],"structure_overrides":[]}}}}"#
    );
    let generator = crate::recipes::json_to_nbt(&serde_json::from_str(&generator).expect("generator"));
    new_world_with(tag, seed, Preset::Flat, |dir| {
        let settings = dir.join("data").join("minecraft").join("world_gen_settings.dat");
        crate::dimension_height_tests::edit_dat(&settings, |root| {
            let end = ["data", "dimensions", END]
                .iter()
                .try_fold(root, |at, key| crate::nbtio::get_mut(at, key))
                .expect("End of the settings");
            crate::nbtio::set(end, "generator", generator);
        });
    })
}

/// A gateway at `at` without a known exit, or towards `exit`.
fn write_gateway(s: &mut Server, at: P, exit: Option<P>) {
    s.load_now(&[(at[0] >> 4, at[2] >> 4)]);
    let gateway = s.default_state("minecraft:end_gateway");
    s.set_block(at, gateway, flag::ALL);
    if let Some(e) = exit {
        let be = s.be_get_mut(at).expect("gateway block entity");
        crate::nbtio::set(be, "exit_portal", Nbt::IntArray(e.to_vec()));
    }
}

fn exit_of(s: &Server, at: P) -> P {
    match s.be_get(at).and_then(|be| be.get("exit_portal")) {
        Some(Nbt::IntArray(e)) => [e[0], e[1], e[2]],
        other => panic!("exit of the gateway at {at:?}: {other:?}"),
    }
}

fn batches(s: &mut Server) -> u64 {
    s.poll_gen();
    s.generator.as_ref().expect("generator").seen
}

const GATEWAY: P = [96, 75, 0];

/// Without any island on its line, a gateway makes its own: whole, over the four chunks that meet
/// at its centre, two of which the search never visited. The exit is the first of its highest
/// blocks, found in all of them, ten blocks up. The seventeen chunks of the line come in a few
/// batches instead of one each.
#[test]
fn a_gateway_over_the_void_makes_a_whole_island_in_a_few_batches() {
    let Some((mut s, _dir)) = flat_end("island", 8, "") else { return };
    s.in_world(END, |s| {
        write_gateway(s, GATEWAY, None);
        let before = batches(s);
        let t = s.gateway_destination(GATEWAY, false).expect("destination");
        let made = batches(s) - before;
        // Five for the line (seventeen one by one), then one around the island. A batch's end mark
        // follows its chunks: read before it, either count lacks one batch, hence the wide bound.
        assert!(made < 10, "{made} batches");
        let centre = [1280, 75, 0];
        let stone = s.default_state("minecraft:end_stone");
        for x in -4i32..=4 {
            for z in -4i32..=4 {
                if x * x + z * z <= 25 {
                    let p = [centre[0] + x, 75, centre[2] + z];
                    assert_eq!(s.get(p), stone, "island cut at {p:?}");
                }
            }
        }
        let exit = exit_of(s, GATEWAY);
        assert_eq!((exit[1], exit[2]), (85, -3), "first of the highest blocks: {exit:?}");
        assert!((1274..=1276).contains(&exit[0]), "{exit:?}");
        assert_eq!(exit_of(s, exit), GATEWAY, "way back");
        assert_eq!(t.pos[1], 76.0, "on the island: {:?}", t.pos);
    });
}

/// An exit written outside the bounds of the world is no exit, as when the game reads the gateway: in
/// the End another one is looked for, elsewhere the gateway leads nowhere. The last positions inside
/// are kept, and a list of numbers is read like an array.
#[test]
fn an_exit_outside_the_world_is_unknown() {
    let Some((mut s, _dir)) = flat_end("outside", 11, "") else { return };
    let here = [100, 75, 0];
    for out in [
        [30_000_000, 75, 0],
        [-30_000_001, 75, 0],
        [0, 75, 30_000_000],
        [0, 75, -30_000_001],
        [0, 20_000_000, 0],
        [0, -20_000_001, 0],
    ] {
        write_gateway(&mut s, here, Some(out));
        assert!(s.gateway_destination(here, false).is_none(), "exit {out:?}");
    }
    // Exact arrival: nothing is loaded around the exit.
    for inside in [[29_999_999, 19_999_999, 29_999_999], [-30_000_000, -20_000_000, -30_000_000]] {
        write_gateway(&mut s, here, Some(inside));
        let be = s.be_get_mut(here).expect("gateway block entity");
        crate::nbtio::set(be, "ExactTeleport", Nbt::Byte(1));
        crate::nbtio::set(be, "exit_portal", Nbt::List(inside.map(Nbt::Int).to_vec()));
        let t = s.gateway_destination(here, false).expect("destination");
        assert_eq!(t.pos, [f64::from(inside[0]) + 0.5, f64::from(inside[1]), f64::from(inside[2]) + 0.5]);
    }
    s.in_world(END, |s| {
        write_gateway(s, GATEWAY, Some([30_000_000, 75, 0]));
        let t = s.gateway_destination(GATEWAY, false).expect("destination");
        let exit = exit_of(s, GATEWAY);
        assert!((1274..=1276).contains(&exit[0]), "{exit:?}");
        assert!((1024.0..1300.0).contains(&t.pos[0]), "{:?}", t.pos);
    });
}

/// World reopened: the exit a gateway already knows is not in memory. The traveller lands on the
/// highest block around it, not on the roof of the gateway there.
#[test]
fn a_known_exit_out_of_memory_leads_to_the_ground() {
    let layers = r#"{"block":"minecraft:end_stone","height":60}"#;
    let Some((mut s, _dir)) = flat_end("known", 9, layers) else { return };
    let exit = [-400, 75, 300];
    s.in_world(END, |s| {
        write_gateway(s, GATEWAY, Some(exit));
        assert!(!s.chunks.contains_key(&(exit[0] >> 4, exit[2] >> 4)));
        let first = s.gateway_destination(GATEWAY, false).expect("destination");
        assert_eq!(first.pos, [-404.5, 60.0, 295.5]);
        assert_eq!(first.ticket, Some(TicketSpot::AtArrival));
        let again = s.gateway_destination(GATEWAY, false).expect("destination");
        assert_eq!(again.pos, first.pos);
    });
}

/// On the End's own terrain, in several directions: the exit and the arrival are the same whether
/// the chunks of the line come four by four or one by one.
#[test]
fn chunks_loaded_together_lead_to_the_same_exit() {
    // Three of the twenty places of the ring of gateways.
    let gateways: [P; 3] = [[96, 75, 0], [-78, 75, 56], [29, 75, -92]];
    let exits = |together: Option<usize>| -> Option<Vec<(P, [f64; 3])>> {
        let (mut s, _dir) = new_world(&format!("line-{}", together.is_some()), 10, Preset::Normal)?;
        Some(s.in_world(END, |s| {
            gateways
                .map(|at| {
                    write_gateway(s, at, None);
                    let t: Option<Transition> = match together {
                        Some(n) => s.gateway_destination_with(at, false, n),
                        None => s.gateway_destination(at, false),
                    };
                    (exit_of(s, at), t.expect("destination").pos)
                })
                .to_vec()
        }))
    };
    let (Some(one_by_one), Some(by_default)) = (exits(Some(1)), exits(None)) else { return };
    assert_eq!(by_default, one_by_one);
}
