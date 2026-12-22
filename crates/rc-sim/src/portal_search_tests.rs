//! Where a portal leads: the chunks a Nether portal search read from disk are not read again, the
//! portal chosen is the one the whole read chose, ties go to the game's first.

use std::path::{Path, PathBuf};

use crate::blocks::{P, flag};
use crate::dims::{NETHER, OVERWORLD};
use crate::newworld::{NewWorld, Preset};
use crate::portal_tests::open_world;
use crate::server::Server;

/// A new world in a folder of its own, flat for the searches (nothing to generate but layers).
fn new_world(tag: &str, seed: i64, preset: Preset) -> Option<(Server, PathBuf)> {
    let data = std::sync::Arc::new(rc_testdata::version_data()?);
    crate::registries::client_jar(&data)?;
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-portals-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = seed;
    w.preset = preset;
    crate::newworld::create_world(&dir, &data, &w).expect("creation");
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
