//! Goals, anger and attachment of creatures: the enderman's lasting anger and its teleport's
//! sounds, the careful step of a crouching cat, the wild cat won over by a player, players too high
//! to flee from, leads, camels, the panics of every species, the rider of a strider, night in a data
//! pack dimension.
//! Fresh flat world: the 26.3 cache and the client jar are required (the tests FAIL without them).

use std::path::PathBuf;

use rc_client::Event;
use rc_proto_v777::play::SoundRef;

use super::goals::surface_goals::SGoal;
use super::goals::{Food, Goal, Who, max_head_y};
use super::jrand::JRand;
use super::leash::{Anchor, Holder, Leash};
use super::mob::{Ent, Mob, MoveOp};
use super::species::Kind;
use crate::blocks::probe::{Probe, state_string};
use crate::player::Stack;
use crate::server::Server;

/// Height of a creature's feet on the floor of the flat world.
const Y: f64 = -60.0;

/// Flat world at time of day `time`, stone floor east of the player (survival, on the ground).
fn world(tag: &str, time: i64) -> (Probe, PathBuf) {
    let (mut p, dir) = crate::tests_g3f13::open(&format!("m28-{tag}"));
    p.run("fill -4 -61 -12 36 -61 12 minecraft:stone\nfill -4 -60 -12 36 -50 12 minecraft:air\n");
    p.s.on_ground = true;
    p.s.mobs.rng = JRand::new(0x5EED_0028);
    set_time(&mut p, time);
    let _ = p.take_events();
    (p, dir)
}

fn set_time(p: &mut Probe, time: i64) {
    match p.s.clocks.iter_mut().find(|(n, _)| n == "minecraft:overworld") {
        Some(c) => c.1 = time,
        None => p.s.clocks.push(("minecraft:overworld".into(), time)),
    }
}

/// A creature on the ground, its own random source seeded, out of the list.
fn creature(p: &mut Probe, kind: Kind, pos: [f64; 3], seed: i64) -> Mob {
    let mut m = p.s.new_mob(kind, pos, 0.0);
    m.rng = JRand::new(seed);
    m.on_ground = true;
    m
}

/// The same, added to the world.
fn spawn(p: &mut Probe, kind: Kind, pos: [f64; 3], seed: i64) -> i32 {
    let m = creature(p, kind, pos, seed);
    let id = m.id;
    p.s.add_mob(m);
    id
}

fn mob(p: &Probe, id: i32) -> &Mob {
    p.s.mob_ref(id).expect("creature")
}

fn mob_mut(p: &mut Probe, id: i32) -> &mut Mob {
    let i = p.s.mob_index(id).expect("creature");
    p.s.mobs.list.get_mut(i).expect("creature")
}

fn run_ticks(p: &mut Probe, n: u32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

/// Ticks the server until `done` holds, at most `limit` ticks.
fn ticks_until(p: &mut Probe, limit: u32, mut done: impl FnMut(&Probe) -> bool) -> bool {
    (0..limit).any(|_| {
        run_ticks(p, 1);
        done(p)
    })
}

/// Positions of the sounds `name` among `events`.
fn sounds_at(p: &Probe, events: &[Event], name: &str) -> Vec<[f64; 3]> {
    let id = p.s.sound_id(name).expect("known sound");
    let is_it = |s: &SoundRef| matches!(s, SoundRef::Id(i) if *i == id);
    events
        .iter()
        .filter_map(|e| match e {
            Event::Sound(s) if is_it(&s.sound) => s.pos,
            _ => None,
        })
        .collect()
}

// ---------- Enderman ----------

/// An enderman at night, 12 blocks from the player who looks the other way.
fn enderman_behind_the_player(p: &mut Probe) -> i32 {
    p.s.yaw = 90.0;
    p.s.pitch = 0.0;
    spawn(p, Kind::Enderman, [12.5, Y, 0.5], 0x0E4D_E2A9)
}

fn after_the_player(p: &mut Probe, id: i32) {
    let m = mob_mut(p, id);
    m.target = Some(Ent::Player);
    Server::enderman_target_changed(m, None);
}

/// An enderman that lost its target takes the player again without another stare as long as its
/// anger lasts. Fails on the code before (its anger was never started: once its target lost, it
/// forgot the player).
#[test]
fn an_enderman_stays_angry_after_losing_its_target() {
    let (mut p, _dir) = world("enderman-anger", 18_000);
    let id = enderman_behind_the_player(&mut p);
    after_the_player(&mut p, id);
    run_ticks(&mut p, 1);
    let m = mob(&p, id);
    assert_eq!(m.anger_uuid, Some(p.s.uuid), "angry at the player");
    assert!(m.anger_end > p.s.time, "anger running: until {} at {}", m.anger_end, p.s.time);
    let m = mob_mut(&mut p, id);
    m.target = None;
    Server::enderman_target_changed(m, Some(Ent::Player));
    assert!(!mob(&p, id).creepy, "setup: calm");
    let again = ticks_until(&mut p, 40, |p| mob(p, id).target == Some(Ent::Player));
    assert!(again, "the enderman forgot the player it was angry at");
    assert!(mob(&p, id).creepy, "not menacing again");
}

/// Hit by a player who does not look at it, an enderman ends up menacing them as if stared at: its
/// anger makes its stare objective take over from its retaliation, and the stare it notes outlives
/// the target dropped in between. Fails on the code before (retaliation alone).
#[test]
fn a_hit_enderman_becomes_menacing() {
    let (mut p, _dir) = world("enderman-hit", 18_000);
    let id = enderman_behind_the_player(&mut p);
    run_ticks(&mut p, 3);
    let i = p.s.mob_index(id).expect("enderman");
    let mut m = p.s.mobs.list.take(i).expect("enderman");
    let from = p.s.pos;
    assert!(p.s.mob_hurt(&mut m, "minecraft:player_attack", 1.0, Some(Ent::Player), Some(from)), "hit refused");
    m.set_pos([12.5, Y, 0.5]);
    p.s.mobs.list.put(i, m);
    let menacing = ticks_until(&mut p, 60, |p| mob(p, id).target == Some(Ent::Player) && mob(p, id).stared_at);
    assert!(menacing, "never menacing: target {:?}, stared {}", mob(&p, id).target, mob(&p, id).stared_at);
}

/// The anger is saved and read back, its end and whom it is at, and finds its target again. One
/// that was never angry saves 0. Fails on the code before (neither was written nor read).
#[test]
fn the_enderman_s_anger_is_saved() {
    let (mut p, _dir) = world("enderman-save", 18_000);
    let id = enderman_behind_the_player(&mut p);
    let never = [Kind::Enderman, Kind::PolarBear, Kind::IronGolem, Kind::Wolf];
    let never = never.map(|k| creature(&mut p, k, [12.5, Y, 0.5], 1).save().get("anger_end_time").cloned());
    assert_eq!(never, [0, 0, 0, -1].map(|end| Some(rc_proto::nbt::Nbt::Long(end))), "never angry");
    after_the_player(&mut p, id);
    run_ticks(&mut p, 1);
    let end = mob(&p, id).anger_end;
    let saved = mob(&p, id).save();
    assert_eq!(saved.get("anger_end_time"), Some(&rc_proto::nbt::Nbt::Long(end)));
    assert_eq!(crate::nbtio::uuid(saved.get("angry_at")), Some(p.s.uuid));
    mob_mut(&mut p, id).removed = true;
    let mut back = creature(&mut p, Kind::Enderman, [12.5, Y, 0.5], 3);
    back.load(&saved);
    back.uuid = 0x28;
    assert_eq!((back.anger_end, back.anger_uuid), (end, Some(p.s.uuid)), "read back");
    let id = back.id;
    p.s.add_mob(back);
    run_ticks(&mut p, 1);
    let m = mob(&p, id);
    assert!(m.target == Some(Ent::Player) && m.creepy, "after its player again: {:?}, creepy {}", m.target, m.creepy);
}

/// A dead player is forgiven: the enderman loses its anger, its open mouth and its speed. With the
/// rule off, it stays angry at them. Fails on the code before (forgiven, it kept its speed and its
/// open mouth, having lost its target behind their back).
#[test]
fn a_forgiven_player_calms_the_enderman() {
    let (mut p, _dir) = world("enderman-forgives", 18_000);
    let id = enderman_behind_the_player(&mut p);
    let calm = mob(&p, id).attrs.speed.value();
    after_the_player(&mut p, id);
    run_ticks(&mut p, 1);
    assert!(mob(&p, id).attrs.speed.value() > calm, "setup: faster after its player");
    p.s.life.vit.dead = true;
    run_ticks(&mut p, 2);
    assert_eq!(mob(&p, id).anger_uuid, Some(p.s.uuid), "not forgiven: still angry");
    p.s.life.vit.dead = false;
    after_the_player(&mut p, id);
    p.s.forgive_dead_player();
    let m = mob(&p, id);
    assert_eq!((m.target, m.anger_uuid, m.creepy, m.stared_at), (None, None, false, false), "forgiven");
    assert_eq!(m.attrs.speed.value(), calm, "speed bonus kept");
}

/// The two sounds of an enderman's teleport both come from where it arrives; a silent one makes
/// neither, nor the trail of particles. Fails on the code before (one stayed at the start, and a
/// silent enderman still made it, with the trail).
#[test]
fn an_enderman_is_heard_where_it_arrives() {
    let (mut p, _dir) = world("enderman-sounds", 18_000);
    let mut m = creature(&mut p, Kind::Enderman, [12.5, Y, 0.5], 1);
    let teleport = "minecraft:entity.enderman.teleport";
    let trail = |evs: &[Event]| evs.iter().filter(|e| matches!(e, Event::LevelEvent { kind: 2018, .. })).count();
    assert!(p.s.enderman_teleport(&mut m, [20.5, Y, 4.5]), "teleport refused");
    let evs = p.take_events();
    assert_eq!(sounds_at(&p, &evs, teleport), vec![m.pos(); 2]);
    assert_eq!(trail(&evs), 1);
    m.x.silent = true;
    assert!(p.s.enderman_teleport(&mut m, [12.5, Y, 0.5]), "teleport refused");
    let evs = p.take_events();
    assert_eq!((sounds_at(&p, &evs, teleport).len(), trail(&evs)), (0, 0), "silent enderman");
}

/// An enderman after a creature of the world takes it again at each pass of its objective: daylight
/// does not send it away while it fights. Fails on the code before (dated once, when first taken).
#[test]
fn an_enderman_s_fight_is_dated_at_each_pass() {
    let (mut p, _dir) = world("enderman-fight", 18_000);
    let cow = spawn(&mut p, Kind::Cow, [14.5, Y, 0.5], 2);
    let mut m = creature(&mut p, Kind::Enderman, [12.5, Y, 0.5], 1);
    m.target = Some(Ent::Mob(cow));
    m.tick_count = 700;
    let mut base = super::goals::TBase::new(false, false);
    assert!(p.s.target_continue(&mut base, &mut m), "the chase goes on");
    assert_eq!(m.target_change_time, 700);
}
