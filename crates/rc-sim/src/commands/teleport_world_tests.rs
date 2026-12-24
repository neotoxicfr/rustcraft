//! `tp` towards an entity of another world and the bounds of a spawn point, like the game's.
//! Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).

use rc_client::Event;

use crate::blocks::probe::Probe;
use crate::commands::ents::E;
use crate::dims::NETHER;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};

fn done(p: &mut Probe, text: &str) -> bool {
    let src = p.s.server_source();
    p.s.perform(src, text).0
}

/// `tp <player> <entity>` takes a player standing in the overworld to the Nether entity's world,
/// at its place (the pig found by a selector limited to the source's world under `execute in`).
/// Before: the player got the Nether's coordinates in the overworld.
#[test]
fn tp_to_an_entity_of_another_world_takes_the_player_there() {
    let (mut p, _dir) = new_world("tp-entity-world");
    run(&mut p, "execute in minecraft:the_nether run forceload add 0 0");
    p.s.in_world(NETHER, |s| s.load_now(&[(0, 0)]));
    run(&mut p, "execute in minecraft:the_nether run summon minecraft:pig 2 70 0 {NoAI:1b,NoGravity:1b,Tags:[\"nether\"]}");
    assert_ne!(p.s.dim.name, NETHER, "setup: the player in the overworld");
    run(&mut p, "execute in minecraft:the_nether positioned 2.5 70 0.5 run tp @a @e[tag=nether,distance=..1,limit=1]");
    assert_eq!((p.s.dim.name.as_str(), p.s.client_world.as_str()), (NETHER, NETHER), "the player in the Nether");
    let off: f64 = (0..3).map(|k| (p.s.pos[k] - [2.5, 70.0, 0.5][k]).abs()).sum();
    assert!(off < 1e-9, "at the pig: {:?}", p.s.pos);
}

/// A spectator watching an overworld pig is sent to the Nether, towards an entity or a position:
/// their camera comes back to their own eyes before the change of world, and they stay where the
/// command put them. Before: the camera stayed on the pig when the command ended.
#[test]
fn tp_to_another_world_gives_the_camera_back_first() {
    for (tag, tp) in [
        ("tp-camera-entity", "tp @a @e[tag=nether,distance=..1,limit=1]"),
        ("tp-camera-position", "tp @a 2.5 70 0.5"),
    ] {
        let (mut p, _dir) = new_world(tag);
        run(&mut p, "execute in minecraft:the_nether run forceload add 0 0");
        p.s.in_world(NETHER, |s| s.load_now(&[(0, 0)]));
        run(&mut p, "execute in minecraft:the_nether run summon minecraft:pig 2 70 0 {NoAI:1b,NoGravity:1b,Tags:[\"nether\"]}");
        p.s.game_mode = 3;
        let mut pig = p.s.new_mob(Kind::Pig, [4.5, -60.0, 0.5], 0.0);
        pig.no_ai = true;
        let id = pig.id;
        p.s.add_mob(pig);
        p.s.on_spectator_action(Some(id));
        assert_eq!(p.s.spectated_entity(), Some(E::Mob(id)), "setup: camera on the overworld pig");
        p.take_events();

        let events = run(&mut p, &format!("execute in minecraft:the_nether positioned 2.5 70 0.5 run {tp}"));
        assert_eq!(p.s.spectated_entity(), None, "{tp}: camera left on the pig");
        let cameras: Vec<i32> =
            events.iter().filter_map(|e| if let Event::SetCamera(id) = e { Some(*id) } else { None }).collect();
        assert_eq!(cameras, [p.s.player_id], "{tp}: camera packets");
        let camera_at = events.iter().position(|e| matches!(e, Event::SetCamera(_)));
        let respawn_at = events.iter().position(|e| matches!(e, Event::Respawn { .. }));
        assert!(respawn_at.is_some() && camera_at < respawn_at, "{tp}: camera given back after the change of world");
        p.s.spectator_camera_tick();
        assert_eq!((p.s.client_world.as_str(), p.s.pos), (NETHER, [2.5, 70.0, 0.5]), "{tp}: pulled away");
    }
}

/// The spawn point commands take the game's spawnable bounds: x and z in [-30,000,000,
/// 30,000,000), y in [-20,000,000, 20,000,000). Before: `i32::MIN` passed (its `abs` overflows),
/// x or z at -30,000,000 was refused and y at 20,000,000 accepted.
#[test]
fn spawn_points_take_the_games_bounds() {
    let (mut p, _dir) = new_world("spawn-bounds");
    for text in [
        "setworldspawn -2147483648 64 0",
        "setworldspawn 0 64 -2147483648",
        "setworldspawn 0 -2147483648 0",
        "setworldspawn 30000000 64 0",
        "setworldspawn 0 20000000 0",
        "spawnpoint @a -2147483648 64 0",
    ] {
        assert!(!done(&mut p, text), "accepted: {text}");
    }
    for text in ["setworldspawn -30000000 64 -30000000", "setworldspawn 29999999 -20000000 29999999", "spawnpoint @a -30000000 64 0"] {
        assert!(done(&mut p, text), "refused: {text}");
    }
}
