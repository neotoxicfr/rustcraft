//! The velocity the server keeps for a player and the packets that carry it to its client.

use rc_client::{EntityEvent, Event};

use crate::blocks::probe::Probe;
use crate::mobs::species::Kind;
use crate::other_dimension_send_tests::{new_world, run};

/// Height of the feet on the ground of the flat world.
const G: f64 = -60.0;

/// The player still on the ground, its server velocity settled, nothing else around.
fn world(tag: &str) -> Probe {
    let (mut p, _dir) = new_world(tag);
    for rule in ["spawn_mobs", "advance_time"] {
        run(&mut p, &format!("gamerule {rule} false"));
    }
    run(&mut p, "time set midnight");
    assert_ne!(p.s.level.difficulty_id(), 0, "setup: monsters need a difficulty");
    p.s.pos = [0.5, G, 0.5];
    p.s.on_move(Some(p.s.pos), None, true, false);
    p.s.life.vit.health = 20.0;
    for _ in 0..3 {
        ticked(&mut p);
    }
    p
}

/// The velocities sent to the player itself since the last call.
fn sent(p: &mut Probe) -> Vec<[f64; 3]> {
    let id = p.s.player_id;
    p.take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Entity(EntityEvent::Motion { id: of, velocity }) if of == id => Some(velocity),
            _ => None,
        })
        .collect()
}

/// One whole game tick: the velocities it sent to the player.
fn ticked(p: &mut Probe) -> Vec<[f64; 3]> {
    p.s.game_tick();
    p.s.tick += 1;
    sent(p)
}

fn near(a: f64, b: f64) -> bool {
    // A packet carries the velocity on 15 bits per axis.
    (a - b).abs() < 1.0e-3
}

/// A zombie hits a player standing still: nothing goes out during the tick of the hit; the next
/// one sends a single velocity, the knockback after one simulated tick (0.4 × 0.6 × 0.91 along the
/// ground, (0.3608 − 0.08) × 0.98 upwards). Before: 0.4 and 0.4, at once.
#[test]
fn mob_hit_velocity_is_sent_after_one_simulated_tick() {
    let mut p = world("m12-velocity-hit");
    assert!(near(p.s.mobs.player_vel[1], -0.0784), "at rest: {:?}", p.s.mobs.player_vel);
    let zombie = p.s.new_mob(Kind::Zombie, [0.5, G, 3.0], 180.0);
    p.s.add_mob(zombie);
    let _ = p.take_events();
    for _ in 0..200 {
        let before = ticked(&mut p);
        assert!(before.is_empty(), "sent during the tick of the hit: {before:?}");
        if p.s.life.vit.health < 20.0 {
            break;
        }
    }
    assert!(p.s.life.vit.health < 20.0, "setup: the zombie hits");
    let after = ticked(&mut p);
    assert_eq!(after.len(), 1, "one velocity: {after:?}");
    let [x, y, z] = after[0];
    assert!(near((x * x + z * z).sqrt(), 0.2184) && z < 0.0, "along the ground: {after:?}");
    assert!(near(y, 0.2752), "upwards: {after:?}");
    assert!(ticked(&mut p).is_empty(), "sent again");
}

/// A player hit while it falls keeps falling: the knockback only pushes it aside. Before, its
/// client was told a vertical speed close to zero, which stopped the fall.
#[test]
fn a_hit_in_the_air_keeps_the_fall() {
    let mut p = world("m12-velocity-air");
    let up = [0.5, G + 30.0, 0.5];
    p.s.on_ground = false; // no jump
    p.s.on_move(Some(up), None, false, false);
    p.s.pos = up;
    for _ in 0..12 {
        ticked(&mut p);
    }
    let falling = p.s.mobs.player_vel[1];
    assert!(falling < -0.7, "the server's own velocity falls: {falling}");
    assert!(p.s.player_hurt_kb("minecraft:mob_attack", 2.0, Some((-1.0, 0.0))));
    assert!(sent(&mut p).is_empty(), "sent at once");
    let after = ticked(&mut p);
    assert_eq!(after.len(), 1, "{after:?}");
    assert!(near(after[0][1], falling) && near(after[0][0], 0.4), "{after:?} (falling at {falling})");
}

/// A burn slows a runner down: every full hurt sends the velocity, knockback or not; drowning does
/// not, nor a hit swallowed by the invulnerability time. Before, only a knockback sent something.
#[test]
fn fire_damage_syncs_the_velocity() {
    let mut p = world("m12-velocity-fire");
    let mut hurt = |ty: &str, cooldown: i32| {
        p.s.life.vit.health = 20.0;
        p.s.life.vit.cooldown = cooldown;
        p.s.hurt(ty, 1.0);
        ticked(&mut p)
    };
    let burnt = hurt("minecraft:on_fire", 0);
    assert_eq!(burnt.len(), 1, "burnt: {burnt:?}");
    assert!(near(burnt[0][0], 0.0) && near(burnt[0][1], -0.0784), "burnt: {burnt:?}");
    assert_eq!(hurt("minecraft:drown", 0), Vec::<[f64; 3]>::new(), "drowning");
    assert_eq!(hurt("minecraft:on_fire", 20), Vec::<[f64; 3]>::new(), "invulnerable");
}

/// The jump a movement packet shows gives the server's velocity its height, and the forward push
/// of a sprint; a passenger has no velocity of its own.
#[test]
fn a_jump_and_a_ride_change_the_server_velocity() {
    let mut p = world("m12-velocity-jump");
    let jump = |p: &mut Probe| {
        p.s.on_move(Some([0.5, G, 0.5]), Some((0.0, 0.0)), true, false);
        p.s.mobs.player_vel = [0.0; 3]; // the jump before is over
        ticked(p);
        let before = p.s.pos;
        p.s.on_move(Some([0.5, G + 0.42, 0.5]), None, false, false);
        p.s.progress_after_move(before, true);
        p.s.mobs.player_vel
    };
    let [x, y, z] = jump(&mut p);
    assert!(near(y, 0.42) && near(x, 0.0) && near(z, 0.0), "jump: {:?}", [x, y, z]);
    p.s.life.vit.sprinting = true;
    let [x, y, z] = jump(&mut p);
    assert!(near(y, 0.42) && near(x, 0.0) && near(z, 0.2), "sprint jump: {:?}", [x, y, z]);
    run(&mut p, "summon minecraft:minecart 0.5 -60 0.5");
    run(&mut p, "ride @p mount @e[type=minecart,limit=1]");
    ticked(&mut p);
    assert_eq!(p.s.mobs.player_vel, [0.0; 3], "riding");
}

/// An adult hoglin's throw, and nothing else of a push, asks for the velocity without any hurt.
#[test]
fn only_a_throw_asks_for_the_velocity_without_a_hurt() {
    let mut p = world("m12-velocity-throw");
    p.s.player_add_velocity([0.3, 0.0, 0.0]);
    p.s.player_knockback(0.4, 1.0, 0.0);
    assert!(ticked(&mut p).is_empty(), "a push alone stays on the server");
    let hoglin = p.s.new_mob(Kind::Hoglin, [0.5, G, 2.0], 180.0);
    p.s.hoglin_throw(&hoglin, crate::mobs::mob::Ent::Player);
    assert!(sent(&mut p).is_empty(), "sent at once");
    assert_eq!(ticked(&mut p).len(), 1, "the throw");
}
