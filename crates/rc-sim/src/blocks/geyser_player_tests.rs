//! Fall of the players standing in the column of an erupting geyser (each client lifts its own
//! player, the server only caps the fall it counts). Fresh flat world of the click-block tests.

use super::g6f01_tests::{W, Y, world};

const AT: [i32; 3] = [8, Y, 8];

/// Continuous geyser at [`AT`] under one block of water: column of 6 blocks.
fn geyser(name: &str) -> W {
    let mut w = world(name);
    w.set([AT[0], Y - 1, AT[2]], "minecraft:lava");
    w.set(AT, "minecraft:potent_sulfur");
    w.set([AT[0], Y + 1, AT[2]], "minecraft:water");
    w
}

/// Fall counted by the host after one tick of the geyser, from 8 blocks at `pos`, its last movement
/// received going down by `down`.
fn host_fall(w: &mut W, pos: [f64; 3], down: f64) -> f64 {
    w.p.s.pos = pos;
    w.p.s.life.vit.fall = 8.0;
    w.p.s.proj_player.known_move = [0.0, -down, 0.0];
    w.p.s.potent_sulfur_tick(AT);
    w.p.s.life.vit.fall
}

/// In the column and falling slower than half a block a tick, the fall comes down to 1; falling
/// faster, or beside the column, or above it, it is kept.
#[test]
fn geyser_caps_the_fall_of_the_host() {
    let mut w = geyser("geyser-host-fall");
    let y = f64::from(Y);
    assert_eq!(host_fall(&mut w, [8.5, y + 3.0, 8.5], 0.0), 1.0);
    assert_eq!(host_fall(&mut w, [8.5, y + 3.0, 8.5], 1.0), 8.0, "falling too fast");
    assert_eq!(host_fall(&mut w, [11.5, y + 3.0, 8.5], 0.0), 8.0, "beside the column");
    assert_eq!(host_fall(&mut w, [8.5, y + 7.5, 8.5], 0.0), 8.0, "above the column");
    w.p.s.game_mode = 3;
    assert_eq!(host_fall(&mut w, [8.5, y + 3.0, 8.5], 0.0), 8.0, "spectator");
}

/// An empty boat in the column is lifted by the server; one a player steers is lifted by that player's
/// client only, the server just caps its fall.
#[test]
fn geyser_leaves_a_steered_boat_to_its_pilot() {
    use crate::mobs::mob::Passenger;
    let mut w = geyser("geyser-steered-boat");
    w.cmd(&format!("summon minecraft:oak_boat 8.5 {} 8.5", Y + 3));
    let id = w.p.s.carts.list.iter().flatten().find(|c| c.kind.is_boat()).expect("boat").id;
    let mut after = |riders: Vec<Passenger>| {
        let c = w.p.s.cart_mut(id).expect("boat");
        (c.vel, c.fall_distance, c.passengers) = ([0.0; 3], 8.0, riders);
        w.p.s.potent_sulfur_tick(AT);
        let c = w.p.s.cart_ref(id).expect("boat");
        (c.vel[1], c.fall_distance)
    };
    let pilot = Passenger::Player(7);
    assert_eq!(after(vec![pilot]), (0.0, 1.0), "steered");
    assert_eq!(after(vec![]), (f64::from(0.2f32), 1.0), "empty");
}

/// A guest in the column gets the same cap, the host outside it keeps its own fall.
#[test]
fn geyser_caps_the_fall_of_a_guest() {
    let mut w = geyser("geyser-guest-fall");
    let _ends = crate::mobs::tests_spawn_paths::add_guest(&mut w.p.s, "Guest", [8.5, f64::from(Y + 3), 8.5]);
    w.p.s.as_player(Some(0), |s| {
        s.life.vit.fall = 8.0;
        s.proj_player.known_move = [0.0; 3];
    });
    assert_eq!(host_fall(&mut w, [30.5, f64::from(Y), 8.5], 0.0), 8.0);
    assert_eq!(w.p.s.as_player(Some(0), |s| s.life.vit.fall), 1.0);
    w.p.s.lan_close();
}
