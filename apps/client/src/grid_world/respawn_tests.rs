//! Respawn in the world the player is already in, or in another one.

use super::*;
use rc_world::Column;

fn world(radius: i32) -> crate::World {
    crate::World {
        grid: level_grid(radius),
        min_y: -64,
        height: 384,
        state_bits: 15,
        versions: Default::default(),
        dirty: Default::default(),
        meshes: Default::default(),
        counter: 0,
        hm_rules: Vec::new(),
        held_over: Vec::new(),
    }
}

fn receive(w: &mut crate::World, x: i32, z: i32) {
    let empty = || Vec::new().into_boxed_slice();
    let sections = Vec::new().into_boxed_slice();
    w.grid.insert(Column { x, z, sections, sky_light: empty(), block_light: empty(), heightmaps: Vec::new() });
    w.versions.insert((x, z), 1);
}

fn columns(w: &crate::World) -> Vec<(i32, i32)> {
    let mut all: Vec<_> = w.grid.iter().map(|c| (c.x, c.z)).collect();
    all.sort_unstable();
    all
}

/// Respawn in the same world near the place of death: the columns stay on screen until the server
/// sends them again (the old code emptied the world, and the loading screen came back over the sky).
/// Far away, those the view centre leaves out of the grid's reach are to be forgotten, once: the
/// server never says so, it dropped them with the old player.
#[test]
fn a_respawn_in_the_same_world_keeps_the_columns_in_reach() {
    let mut w = world(2);
    w.grid.set_center(0, 0);
    receive(&mut w, 0, 0);
    receive(&mut w, 2, 0);
    w.hold_over();
    assert_eq!(columns(&w), [(0, 0), (2, 0)]);
    assert_eq!(w.versions.len(), 2);
    assert!(w.set_center(1, 0).is_empty(), "both still in view");
    let mut out = w.set_center(400, 0);
    out.sort_unstable();
    assert_eq!(out, [(0, 0), (2, 0)]);
    assert!(w.set_center(800, 0).is_empty(), "already forgotten");
}

/// Outside a respawn the server itself says which columns leave: the view centre removes none.
#[test]
fn moving_the_view_centre_forgets_nothing_by_itself() {
    let mut w = world(2);
    receive(&mut w, 0, 0);
    assert!(w.set_center(400, 0).is_empty());
}

/// Another world: nothing stays of the one left, and the grid has the server's radius.
#[test]
fn a_respawn_in_another_world_starts_empty() {
    let mut w = world(2);
    receive(&mut w, 0, 0);
    w.hold_over();
    w.replace(12, 0, 256);
    assert!(columns(&w).is_empty() && w.versions.is_empty());
    assert_eq!((w.min_y, w.height), (0, 256));
    assert!(w.grid.reaches(12, -12));
    assert!(w.set_center(400, 0).is_empty(), "no column held over");
}
