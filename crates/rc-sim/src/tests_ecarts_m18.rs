//! End crystals pushed by pistons, blocks met by a pushed armor stand. Fresh flat world, grass top
//! at −60 (26.3 version data mandatory).

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;

use crate::blocks::probe::Probe;
use crate::decoration::{DKind, kind_of};
use crate::mobs::species::Kind;
use crate::tests_g3f13::{finish, open};

type P = [i32; 3];

fn cmd(p: &mut Probe, c: &str) {
    let src = p.s.server_source();
    let (ok, _) = p.s.perform(src, c);
    assert!(ok, "command refused: {c}");
}

fn game_ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1.0e-5, "{what}: {got} instead of {want}");
}

fn powered(p: &Probe, at: P) -> bool {
    p.s.view().get_bool(p.s.get(at), PropKey::Powered)
}

fn stand(p: &Probe, z: f64) -> (i32, [f64; 3]) {
    p.s.entities
        .values()
        .flat_map(|l| l.iter())
        .filter(|(_, e)| kind_of(e) == Some(DKind::Stand))
        .filter_map(|(id, e)| Some((*id, crate::nbtio::f64s::<3>(e.get("Pos"))?)))
        .find(|(_, pos)| (pos[2] - z).abs() < 0.01)
        .expect("armor stand")
}

/// A piston facing east at (60, -60, z), powered: its head sweeps the cell (61, -60, z).
fn powered_piston(p: &mut Probe, z: i32) {
    cmd(p, &format!("setblock 60 -60 {z} minecraft:piston[facing=east]"));
    cmd(p, &format!("setblock 59 -60 {z} minecraft:redstone_block"));
}

/// Packets that tell the crystal's position, and those that tell its velocity.
fn crystal_packets(p: &Probe, id: i32) -> (usize, usize) {
    p.take_events().iter().fold((0, 0), |(place, speed), e| match e {
        Event::Entity(EntityEvent::Move(m)) if m.id == id => (place + 1, speed),
        Event::Entity(EntityEvent::Sync(s)) if s.id == id => (place + 1, speed),
        Event::Entity(EntityEvent::Motion { id: i, .. }) if *i == id => (place, speed + 1),
        _ => (place, speed),
    })
}

/// A piston pushes an End crystal out of its head's way, without a packet (the client replays the
/// push); its next send, a burst here, carries the position along with the velocity. A wall stops
/// it. Before: pistons ignored crystals.
#[test]
fn a_piston_pushes_an_end_crystal() {
    let (mut p, dir) = open("m18-crystal");
    p.s.sent.insert((3, 0));
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 0.5");
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 8.5");
    cmd(&mut p, "setblock 63 -60 8 minecraft:stone");
    // Two blocks tall and wide, it presses the plate it is pushed onto, and holds it.
    cmd(&mut p, "setblock 63 -60 0 minecraft:oak_pressure_plate");
    game_ticks(&mut p, 2);
    let id = p.s.mobs.end.crystals[0].id;
    let _ = p.take_events();
    powered_piston(&mut p, 0);
    powered_piston(&mut p, 8);
    game_ticks(&mut p, 5);
    close(p.s.mobs.end.crystals[0].pos[0], 63.01, "crystal out of the extended head");
    close(p.s.mobs.end.crystals[1].pos[0], 62.0, "crystal against the wall");
    assert_eq!(crystal_packets(&p, id), (0, 0), "the push itself sends nothing");
    game_ticks(&mut p, 40);
    assert!(powered(&p, [63, -60, 0]), "plate held by the crystal");
    let _ = p.take_events();
    let c = &mut p.s.mobs.end.crystals[0];
    c.vel = [0.25, 0.0, 0.0];
    c.track.needs_sync = true;
    game_ticks(&mut p, 1);
    assert_eq!(crystal_packets(&p, id), (1, 1), "position and velocity together");
    game_ticks(&mut p, 5);
    assert_eq!(crystal_packets(&p, id), (0, 0), "then nothing more");
    close(p.s.mobs.end.crystals[0].pos[0], 63.01, "its velocity never moves it");
    finish(p, dir);
}

/// A crystal pushed against a cactus is hurt by it, so it explodes, like the one it touches at
/// rest.
#[test]
fn a_crystal_pushed_into_a_cactus_explodes() {
    let (mut p, dir) = open("m18-cactus");
    cmd(&mut p, "summon minecraft:end_crystal 62.0 -60 0.5");
    cmd(&mut p, "setblock 63 -61 0 minecraft:sand");
    cmd(&mut p, "setblock 63 -60 0 minecraft:cactus");
    game_ticks(&mut p, 5);
    assert_eq!(p.s.mobs.end.crystals.iter().filter(|c| !c.removed).count(), 1, "beside the cactus");
    powered_piston(&mut p, 0);
    game_ticks(&mut p, 5);
    assert_eq!(p.s.mobs.end.crystals.iter().filter(|c| !c.removed).count(), 0, "pushed into it");
    finish(p, dir);
}

/// The blocks a push crosses act on an armor stand at the push itself, not at its next tick: the
/// plate goes down, the cobweb catches it; the next push is not slowed by the web but clears it.
/// Before: nothing until the stand's own tick.
#[test]
fn a_stand_pushed_onto_a_plate_presses_it_at_the_push() {
    let (mut p, dir) = open("m18-stand-plate");
    cmd(&mut p, "setblock 42 -60 0 minecraft:oak_pressure_plate");
    cmd(&mut p, "setblock 42 -60 4 minecraft:cobweb");
    cmd(&mut p, "summon minecraft:armor_stand 41.5 -60 0.5");
    cmd(&mut p, "summon minecraft:armor_stand 41.5 -60 4.5");
    game_ticks(&mut p, 2);
    let (on_plate, in_web) = (stand(&p, 0.5).0, stand(&p, 4.5).0);
    p.s.deco_piston_move(on_plate, [0.4, 0.0, 0.0]);
    assert!(powered(&p, [42, -60, 0]), "plate pressed by the push");
    p.s.deco_piston_move(in_web, [0.4, 0.0, 0.0]);
    p.s.deco_launch(in_web, 0, 0.3);
    p.s.time += 1;
    p.s.deco_piston_move(in_web, [0.4, 0.0, 0.0]);
    close(stand(&p, 4.5).1[0], 42.3, "a cobweb does not slow a push");
    let speed = p.s.deco_nbt(in_web).and_then(|e| crate::nbtio::motion(e.get("Motion"))).unwrap_or_default();
    assert_eq!(speed[0], 0.0, "caught in the cobweb, the pushed stand loses its speed");
    finish(p, dir);
}

/// A vex only passes through blocks during its own tick: the wall in front of the piston stops it.
/// Before: it was pushed into the wall.
#[test]
fn a_wall_stops_a_vex_pushed_by_a_piston() {
    let (mut p, dir) = open("m18-vex");
    cmd(&mut p, "summon minecraft:vex 61.5 -60 0.5 {NoAI:1b,PersistenceRequired:1b}");
    for y in [-60, -59] {
        cmd(&mut p, &format!("setblock 62 {y} 0 minecraft:stone"));
    }
    powered_piston(&mut p, 0);
    game_ticks(&mut p, 5);
    close(p.s.mobs.of_kind(Kind::Vex).next().expect("vex").pos()[0], 61.8, "vex stopped by the wall");
    finish(p, dir);
}
