//! The carriers of a map from one tick to the next: who loses its marker, who waits a tick, whom a
//! worn item hides from the others.

use super::{InGame, MapData};

const OVERWORLD: &str = "minecraft:overworld";

/// A player in game at (`x`, 0) in the overworld, the map on it.
fn carrier(uuid: u128, name: &str, x: f64) -> InGame {
    InGame {
        uuid,
        name: name.into(),
        world: OVERWORLD.into(),
        pos: [x, 0.0],
        yaw: 0.0,
        carries: true,
        hidden: false,
    }
}

fn markers(m: &MapData) -> Vec<&str> {
    let mut names: Vec<&str> = m.decorations.iter().map(|(key, _)| key.as_str()).collect();
    names.sort_unstable();
    names
}

fn marker_x(m: &MapData, key: &str) -> Option<i8> {
    m.decorations.iter().find(|(k, _)| k == key).map(|(_, d)| d.x)
}

/// A map of the overworld centred on the origin that every one of `players` carried a tick ago.
fn carried_by(players: &[InGame]) -> MapData {
    let mut m = MapData::fresh(0.0, 0.0, 0, true, false, OVERWORLD);
    for p in players {
        m.carriers_tick(p.uuid, players, false, 0);
    }
    assert_eq!(markers(&m).len(), players.len(), "setup: a marker each");
    m
}

/// Whoever drops or stores the map loses its marker at the next tick of another carrier, and no
/// longer counts towards the 256 that cap the banners. Fails on the code before: a marker stayed.
#[test]
fn a_player_without_the_map_loses_its_marker() {
    let mut players = [carrier(1, "Ann", 0.0), carrier(2, "Bob", 20.0)];
    let mut m = carried_by(&players);
    players[1].carries = false;
    m.carriers_tick(1, &players, false, 1);
    assert_eq!(markers(&m), ["Ann"]);
    assert_eq!((m.tracked, m.holding.len()), (1, 1));
}

/// The carrier that follows a dropped one is brought up to date one tick later only.
#[test]
fn the_carrier_after_a_dropped_one_waits_for_the_next_tick() {
    let mut players = vec![carrier(1, "Ann", 0.0), carrier(2, "Bob", 20.0), carrier(3, "Cat", 40.0)];
    let mut m = carried_by(&players);
    let before = marker_x(&m, "Cat");
    players.remove(1);
    players[1].pos = [-40.0, 0.0];
    m.carriers_tick(1, &players, false, 1);
    assert_eq!((marker_x(&m, "Bob"), marker_x(&m, "Cat")), (None, before));
    m.carriers_tick(1, &players, false, 2);
    assert_eq!(marker_x(&m, "Cat"), Some(-79));
}

/// Whoever wears a carved pumpkin sees itself on its map; the others do not see it on theirs.
#[test]
fn a_hidden_player_has_no_marker_for_the_others() {
    let mut players = [carrier(1, "Ann", 0.0), carrier(2, "Bob", 20.0)];
    let mut m = carried_by(&players);
    players[1].hidden = true;
    m.carriers_tick(1, &players, false, 1);
    assert_eq!(markers(&m), ["Ann"], "after Ann's tick");
    m.carriers_tick(2, &players, false, 1);
    assert_eq!(markers(&m), ["Ann", "Bob"], "after Bob's own tick");
}

/// A frame shows the map to everyone: its viewers stay on the list, without a marker of their own
/// unless the map is on them too; one that left the game goes.
#[test]
fn a_frame_keeps_its_viewers_and_places_no_player_marker() {
    let mut players = vec![carrier(1, "Ann", 0.0), carrier(2, "Bob", 20.0)];
    let mut m = carried_by(&players);
    players[0].carries = false;
    players[1].carries = false;
    m.carriers_tick(1, &players, true, 1);
    assert_eq!((markers(&m), m.holding.len()), (vec!["Bob"], 2), "Bob's marker waits for its own tick");
    m.carriers_tick(2, &players, true, 1);
    assert_eq!((markers(&m).len(), m.holding.len()), (0, 2));
    players.remove(1);
    m.carriers_tick(1, &players, true, 2);
    assert_eq!(m.holding.len(), 1, "gone from the game");
}
