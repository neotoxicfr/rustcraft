//! Sound of the frames that hold an item, read with their chunk, for a guest who arrives; what a dead
//! player still stands in the way of.

use rc_proto::nbt::Nbt;

use super::tests_g3f05::{
    FLOOR, G, T, guest_packets, guest_ready, host_ready, join, open, publish, server_tick, sound_id, sounds_in,
};
use crate::mobs::mob::Ent;
use crate::mobs::species::Kind;
use crate::mobs::wild::hive;

const Y: i32 = 200;

/// A frame of the save holding a stick, at block `p`.
fn saved_frame(p: [i32; 3]) -> Nbt {
    let stick = vec![("id".into(), Nbt::String("minecraft:stick".into())), ("count".into(), Nbt::Int(1))];
    let pos = [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.031_25];
    Nbt::Compound(vec![
        ("id".into(), Nbt::String("minecraft:item_frame".into())),
        ("Pos".into(), Nbt::List(pos.map(Nbt::Double).to_vec())),
        ("block_pos".into(), Nbt::IntArray(p.to_vec())),
        ("Facing".into(), Nbt::Byte(3)),
        ("Fixed".into(), Nbt::Byte(1)),
        ("Item".into(), Nbt::Compound(stick)),
    ])
}

/// Ticks until chunk `p` is read, the guest acknowledging its chunks: the frame sounds it was sent.
fn heard_until_read(t: &mut T, g: &G, p: (i32, i32)) -> usize {
    let added = sound_id(t, "minecraft:entity.item_frame.add_item");
    let mut heard = 0;
    for _ in 0..40 {
        t.s.lan.as_mut().expect("open world").guests[0].chunks.unacked = 0;
        server_tick(t);
        heard += sounds_in(t, &guest_packets(g)).into_iter().filter(|s| *s == added).count();
        if t.s.deco.adopted.contains(&p) {
            return heard;
        }
    }
    panic!("chunk {p:?} never read");
}

/// The game reads the chunks around a guest before it is in the world: it arrives eight blocks from
/// a frame without a sound. Teleported near another frame not read yet, it hears it. Fails on the
/// code before: the arrival made the sound.
/// Supposes chunks read in the server's own tick, the default (`RUSTCRAFT_OPT_ASYNC_LOAD` off).
#[test]
fn a_guest_arrives_without_the_sound_of_the_frames() {
    let mut t = open("m23-arrival");
    let (near_arrival, elsewhere) = ([648, Y, 640], [968, Y, 640]);
    let chunk = |p: [i32; 3]| (p[0] >> 4, p[2] >> 4);
    let saved = [near_arrival, elsewhere].map(|p| (chunk(p), vec![saved_frame(p)]));
    crate::newworld::write_entities(&t.dir, "minecraft:overworld", &saved).expect("frames saved");
    publish(&mut t, false);
    host_ready(&mut t, [0.5, f64::from(Y), 0.5]);
    t.s.level.spawn_pos = [648, Y, 648];
    let g = join(&mut t, "Guest", 2);
    assert!(!t.s.deco.adopted.contains(&chunk(near_arrival)), "read before the guest is there: nothing tested");
    let arrival = sounds_in(&t, &guest_packets(&g));
    assert_eq!((arrival, heard_until_read(&mut t, &g, chunk(near_arrival))), (vec![], 0), "arrival");
    assert!(t.s.entities[&chunk(near_arrival)].len() == 1, "frame read");
    t.s.as_guest(0, |sv| sv.teleport_to([968.5, f64::from(Y), 648.5]));
    assert_eq!(heard_until_read(&mut t, &g, chunk(elsewhere)), 1, "teleported near another frame");
}

/// What a player standing on the floor's cell (0, 0) is in the way of, tried by a host two blocks
/// above it: brushing the floor, a boat, a block, and, for the block fires, whether a player is near.
fn in_the_way(t: &mut T) -> [bool; 4] {
    host_ready(t, [0.5, f64::from(FLOOR + 3), 0.5]);
    t.s.pitch = 90.0;
    let brush = t.s.brush_aim() != Some(([0, FLOOR, 0], 1));
    let stone = t.s.default_state("minecraft:stone");
    let block = t.s.placement_obstructed(stone, [0, FLOOR + 1, 0]);
    // The host's eyes inside the guest's box, the host itself far from the fire.
    host_ready(t, [0.5, f64::from(FLOOR + 1), 0.5]);
    let boat = t.s.eyes_inside_aimable_entity();
    host_ready(t, [400.5, f64::from(FLOOR + 3), 0.5]);
    [brush, boat, block, t.s.can_spread_fire_around([0, FLOOR + 1, 0])]
}

/// A dead guest is in the way until the game removes it from the world, 20 ticks after its death:
/// its death screen left open no longer hides a block from the brush, refuses a boat or a block, nor
/// keeps fire spreading. Fails on the code before: it counted until it respawned.
#[test]
fn a_dead_guest_is_in_the_way_until_it_is_removed() {
    let mut t = open("m23-dead-guest");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    guest_ready(&mut t, [0.5, f64::from(FLOOR + 1), 0.5]);
    assert_eq!(in_the_way(&mut t), [true; 4], "alive");
    let died = |t: &mut T, ticks: i32| {
        let c = t.s.lan.as_mut().expect("open world").guests[0].ctx.as_mut().expect("guest");
        (c.vit.dead, c.vit.death_time) = (true, ticks);
    };
    died(&mut t, 19);
    assert_eq!(in_the_way(&mut t), [true; 4], "dead for 19 ticks");
    died(&mut t, 20);
    assert_eq!(in_the_way(&mut t), [false; 4], "removed");
}

/// The same for the host on its death screen, in the way of what a dispenser or a spawn places.
/// Fails on the code before: it counted until it respawned.
#[test]
fn a_dead_host_is_in_the_way_until_it_is_removed() {
    let mut t = open("m23-dead-host");
    host_ready(&mut t, [0.5, f64::from(FLOOR + 1), 0.5]);
    let stone = t.s.default_state("minecraft:stone");
    for (ticks, counted) in [(19, true), (20, false)] {
        (t.s.life.vit.dead, t.s.life.vit.death_time) = (true, ticks);
        let found = (t.s.placement_obstructed(stone, [0, FLOOR + 1, 0]), t.s.can_spread_fire_around([0, FLOOR + 1, 0]));
        assert_eq!(found, (counted, counted), "dead for {ticks} ticks");
    }
}

/// Bee of entity `id`: its target, and the player it is bound to.
fn bee_target(t: &T, id: i32) -> (Option<Ent>, Option<i32>) {
    let b = t.s.mobs.list.get(t.s.mob_index(id).expect("bee")).expect("bee");
    (b.target, b.bound_player())
}

fn add_bee(t: &mut T, pos: [f64; 3]) -> i32 {
    let bee = t.s.new_mob(Kind::Bee, pos, 0.0);
    let id = bee.id;
    t.s.add_mob(bee);
    id
}

/// Bees angered by a broken hive never go for a player they may not attack: dead (from its very
/// death, not only once the game removed it), in creative mode, in Peaceful. Fails on the code
/// before: they were given it as a target.
#[test]
fn bees_leave_alone_a_player_they_may_not_attack() {
    let mut t = open("m23-bees-host");
    let above = f64::from(FLOOR + 1);
    host_ready(&mut t, [0.5, above, 0.5]);
    let id = add_bee(&mut t, [2.5, above, 0.5]);
    let mut angered = |case: &str, dead: Option<i32>, game_mode: i32, difficulty: &str| {
        (t.s.life.vit.dead, t.s.life.vit.death_time) = (dead.is_some(), dead.unwrap_or(0));
        t.s.game_mode = game_mode;
        t.s.level.difficulty = difficulty.into();
        hive::anger_nearby(&mut t.s, [2, FLOOR + 1, 2]);
        let target = bee_target(&t, id).0;
        t.s.mobs.list.get_mut(t.s.mob_index(id).expect("bee")).expect("bee").target = None;
        assert!(target.is_none_or(|e| e == Ent::Player), "{case}");
        target.is_some()
    };
    for ticks in [0, 19, 20] {
        assert!(!angered("dead", Some(ticks), 0, "normal"), "dead for {ticks} ticks");
    }
    assert!(!angered("creative", None, 1, "normal"), "creative");
    assert!(!angered("spectator", None, 3, "normal"), "spectator");
    assert!(!angered("peaceful", None, 0, "peaceful"), "peaceful");
    assert!(angered("alive", None, 0, "normal"), "alive");
}

/// The same for a guest, the host away; and a bee after a player who just died takes the living
/// one the game draws instead. Fails on the code before: it kept the dead one.
#[test]
fn bees_judge_a_guest_by_its_own_state() {
    let mut t = open("m23-bees-guest");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    let above = f64::from(FLOOR + 1);
    guest_ready(&mut t, [0.5, above, 0.5]);
    host_ready(&mut t, [400.5, above, 0.5]);
    let id = add_bee(&mut t, [2.5, above, 0.5]);
    let guest = |t: &mut T, dead: bool, game_mode: i32| {
        let c = t.s.lan.as_mut().expect("open world").guests[0].ctx.as_mut().expect("guest");
        (c.vit.dead, c.vit.death_time, c.game_mode) = (dead, 0, game_mode);
        c.player_id
    };
    for (case, dead, game_mode) in [("dead", true, 0), ("creative", false, 1), ("spectator", false, 3)] {
        guest(&mut t, dead, game_mode);
        hive::anger_nearby(&mut t.s, [2, FLOOR + 1, 2]);
        assert_eq!(bee_target(&t, id), (None, None), "{case}");
    }
    let guest_id = guest(&mut t, false, 0);
    hive::anger_nearby(&mut t.s, [2, FLOOR + 1, 2]);
    assert_eq!(bee_target(&t, id), (Some(Ent::Player), Some(guest_id)), "alive");
    // The guest dies, the host comes: one draw in two gives the host, the others nobody.
    guest(&mut t, true, 0);
    host_ready(&mut t, [0.5, above, 0.5]);
    let host_id = t.s.player_id;
    let mut drawn = [0, 0];
    for _ in 0..64 {
        t.s.mobs.list.get_mut(t.s.mob_index(id).expect("bee")).expect("bee").bind_to_player(guest_id);
        hive::anger_nearby(&mut t.s, [2, FLOOR + 1, 2]);
        match bee_target(&t, id) {
            (Some(Ent::Player), Some(bound)) if bound == host_id => drawn[0] += 1,
            (None, _) => drawn[1] += 1,
            other => panic!("{other:?}"),
        }
    }
    assert!(drawn[0] > 0 && drawn[1] > 0, "the dead guest still counts in the draw: {drawn:?}");
}

/// One explosion kills the player and breaks the hive beside it: the entities are hurt before the
/// blocks break, so the bees around have nobody to be angry at, and stay calm once it is back.
/// Fails on the code before: they were angry at it for 20 to 39 seconds.
#[test]
fn an_explosion_that_kills_the_player_and_breaks_the_hive_angers_no_bee() {
    let mut t = open("m23-bees-blast");
    let above = f64::from(FLOOR + 1);
    let hive_at = [1, FLOOR + 1, 0];
    let nest = t.s.default_state("minecraft:bee_nest");
    for (survives, angry) in [(false, false), (true, true)] {
        host_ready(&mut t, [-1.5, above, 0.5]);
        t.s.life.vit.health = if survives { 1000.0 } else { 1.0 };
        t.s.set_block(hive_at, nest, 2);
        let id = add_bee(&mut t, [9.2, above + 1.0, 0.5]);
        t.s.tnt_explode(-1, [-0.5, above + 0.5, 0.5], 4.0, None, false, false);
        assert_eq!((t.s.life.vit.dead, t.s.is_air(hive_at)), (!survives, true), "scene");
        let i = t.s.mob_index(id).expect("bee");
        let mut bee = t.s.mobs.list.get(i).expect("bee").clone();
        crate::mobs::wild::bee::update_anger(&mut t.s, &mut bee, false);
        assert_eq!((bee.target.is_some(), bee.is_angry(t.s.time)), (angry, angry), "player alive: {survives}");
        t.s.mobs.list.get_mut(i).expect("bee").removed = true;
        (t.s.life.vit.dead, t.s.life.vit.death_time) = (false, 0);
    }
}

/// Bees let out by a player in creative mode do not go for it. Fails on the code before.
#[test]
fn bees_let_out_in_creative_mode_stay_calm() {
    let mut t = open("m23-bees-creative");
    let above = f64::from(FLOOR + 1);
    let hive_at = [2, FLOOR + 1, 0];
    let nest = t.s.default_state("minecraft:bee_nest");
    host_ready(&mut t, [0.5, above, 0.5]);
    for (game_mode, angry) in [(1, false), (0, true)] {
        t.s.game_mode = game_mode;
        t.s.set_block(hive_at, nest, 2);
        let mut bee = t.s.new_mob(Kind::Bee, [2.5, above, 0.5], 0.0);
        hive::add_occupant(&mut t.s, hive_at, &mut bee);
        let before: Vec<i32> = t.s.mobs.of_kind(Kind::Bee).map(|b| b.id).collect();
        hive::empty_all(&mut t.s, hive_at, true, hive::Release::Emergency);
        let out: Vec<i32> = t.s.mobs.of_kind(Kind::Bee).map(|b| b.id).filter(|id| !before.contains(id)).collect();
        assert_eq!(out.len(), 1, "one bee out");
        assert_eq!(bee_target(&t, out[0]).0.is_some(), angry, "game mode {game_mode}");
    }
}
