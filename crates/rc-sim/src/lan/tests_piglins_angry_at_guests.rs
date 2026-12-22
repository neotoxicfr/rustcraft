//! The anger of piglins names a player by profile: angry at a guest (a guarded block broken, a
//! fellow hit), a piglin fights that guest although it lives with the host installed, and goes
//! back to noticing the host once calm.

use super::tests_g3f05::{FLOOR, G, T, feet, guest_ready, host_ready, join, open, publish, server_tick};
use crate::mobs::mob::{Ent, Mob};
use crate::mobs::species::Kind;
use crate::player::Stack;

/// Slot of the chestplate.
const CHEST: usize = 6;

fn gold() -> Option<Stack> {
    Some(Stack { id: "minecraft:golden_chestplate".into(), count: 1, components: None })
}

/// A world open to one guest, both players ready and in gold: a calm piglin leaves them alone.
fn host_and_guest_in_gold(tag: &str, host: [f64; 3], guest_at: [f64; 3]) -> (T, G) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, host);
    guest_ready(&mut t, guest_at);
    t.s.slots[CHEST] = gold();
    guest_mut(&mut t).slots[CHEST] = gold();
    (t, g)
}

fn guest(t: &T) -> &super::ctx::PlayerCtx {
    t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap()
}

fn guest_mut(t: &mut T) -> &mut super::ctx::PlayerCtx {
    t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap()
}

/// An adult piglin that stays a piglin in the Overworld.
fn piglin(t: &mut T, pos: [f64; 3]) -> i32 {
    let mut m = t.s.new_mob(Kind::Piglin, pos, 0.0);
    m.pig.immune = true;
    let id = m.id;
    t.s.add_mob(m);
    id
}

fn mob(t: &T, id: i32) -> &Mob {
    t.s.mob_ref(id).expect("mob")
}

fn mob_mut(t: &mut T, id: i32) -> &mut Mob {
    let i = t.s.mob_index(id).expect("mob");
    t.s.mobs.list.get_mut(i).expect("mob")
}

/// Profile the piglin is angry at.
fn angry_at(t: &T, id: i32) -> Option<u128> {
    mob(t, id).bm.brain.as_ref().expect("brain").mem.pig.angry_at.get()
}

/// Ticks the server until `done` holds, `limit` ticks at most.
fn ticks_until(t: &mut T, limit: u32, mut done: impl FnMut(&T) -> bool) -> bool {
    (0..limit).any(|_| {
        server_tick(t);
        done(t)
    })
}

/// The guest breaks a gold block near a calm piglin, the host as near: the piglin fights the
/// guest and hurts it, the host is left alone. Fails on the code before (the anger named the
/// guest, but the piglin ticked with the host and found nobody of that profile).
#[test]
fn a_piglin_fights_the_guest_who_broke_a_gold_block() {
    let (mut t, _g) = host_and_guest_in_gold("piglin-gold", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let block = [3, FLOOR + 1, 2];
    let gold_block = t.s.default_state("minecraft:gold_block");
    t.s.set_block(block, gold_block, 2);
    let p = piglin(&mut t, feet([0, FLOOR + 1, 0]));
    assert!(!ticks_until(&mut t, 5, |t| mob(t, p).target.is_some()), "calm, both players in gold");
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    t.s.as_guest(0, |sv| sv.try_break(block));
    assert_eq!(angry_at(&t, p), Some(guest_uuid), "angry at the guest");
    assert!(ticks_until(&mut t, 2, |t| mob(t, p).target == Some(Ent::Player)), "no target taken");
    assert_eq!(mob(&t, p).bound_player(), Some(guest_id), "the piglin deals with the guest");
    assert!(ticks_until(&mut t, 300, |t| guest(t).vit.health < 20.0), "the piglin never hurt the guest");
    assert_eq!(t.s.life.vit.health, 20.0, "the host was left alone");
}

/// The guest hits a piglin near another one: both fight the guest. Fails on the code before for
/// the second one (told of the guest, it ticked with the host).
#[test]
fn a_fellow_told_of_the_guests_hit_fights_the_guest_too() {
    let (mut t, _g) = host_and_guest_in_gold("piglin-fellow", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let hit = piglin(&mut t, feet([1, FLOOR + 1, 0]));
    let fellow = piglin(&mut t, feet([0, FLOOR + 1, 2]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    // The piglins' sensors first list each other (every 20 ticks).
    let _ = ticks_until(&mut t, 25, |_| false);
    let at = mob(&t, hit).pos();
    guest_mut(&mut t).pos = [at[0] + 2.0, at[1], at[2]];
    t.s.as_guest(0, |sv| {
        sv.mobs.attack_ticker = 100;
        sv.player_attack(hit);
    });
    assert_eq!(angry_at(&t, fellow), Some(guest_uuid), "the fellow was told");
    assert!(ticks_until(&mut t, 2, |t| mob(t, fellow).target == Some(Ent::Player)), "no target taken");
    assert_eq!(mob(&t, fellow).bound_player(), Some(guest_id), "the fellow deals with the guest");
}

/// Told of a guest farther than the host it is angry at, a piglin keeps the host.
#[test]
fn a_piglin_keeps_the_nearer_host_it_is_angry_at() {
    let (mut t, _g) = host_and_guest_in_gold("piglin-nearer", feet([-3, FLOOR + 1, 0]), feet([5, FLOOR + 1, 0]));
    let hit = piglin(&mut t, feet([2, FLOOR + 1, 0]));
    let fellow = piglin(&mut t, feet([-2, FLOOR + 1, 2]));
    let _ = ticks_until(&mut t, 25, |_| false);
    let (host_uuid, host_at) = (t.s.uuid, mob(&t, fellow).pos());
    t.s.pos = [host_at[0] - 1.0, host_at[1], host_at[2]];
    let brain = mob_mut(&mut t, fellow).bm.brain.as_mut().expect("brain");
    brain.mem.pig.angry_at.set_exp(host_uuid, 600);
    let at = mob(&t, hit).pos();
    guest_mut(&mut t).pos = [at[0] + 2.0, at[1], at[2]];
    t.s.as_guest(0, |sv| {
        sv.mobs.attack_ticker = 100;
        sv.player_attack(hit);
    });
    assert_eq!(angry_at(&t, hit), Some(guest(&t).uuid), "the piglin hit is angry at the guest");
    assert_eq!(angry_at(&t, fellow), Some(host_uuid), "the fellow stays angry at the nearer host");
}

/// Its anger at a guest over and the guest gone, a piglin notices the host again: without gold,
/// the host is attacked. Sabotage verified (failure): the piglin left bound to the guest.
#[test]
fn calm_again_a_piglin_notices_the_host() {
    let (mut t, _g) = host_and_guest_in_gold("piglin-calm", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let p = piglin(&mut t, feet([0, FLOOR + 1, 0]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    let _ = ticks_until(&mut t, 2, |_| false);
    let brain = mob_mut(&mut t, p).bm.brain.as_mut().expect("brain");
    // Over before it runs off the floor after the guest.
    brain.mem.pig.angry_at.set_exp(guest_uuid, 3);
    assert!(ticks_until(&mut t, 2, |t| mob(t, p).bound_player() == Some(guest_id)), "never dealt with the guest");
    guest_mut(&mut t).pos = feet([60, FLOOR + 1, 0]);
    assert!(ticks_until(&mut t, 5, |t| angry_at(t, p).is_none()), "the anger never ended");
    t.s.slots[CHEST] = None;
    let noticed = |t: &T| mob(t, p).target == Some(Ent::Player) && mob(t, p).bound_player() != Some(guest_id);
    let found = ticks_until(&mut t, 100, noticed);
    let m = mob(&t, p);
    assert!(
        found,
        "the host without gold is ignored: target {:?}, bound to {:?}, at {:?}",
        m.target,
        m.bound_player(),
        m.pos()
    );
    assert!(ticks_until(&mut t, 300, |t| t.s.life.vit.health < 20.0), "the piglin never hurt the host");
}

/// Whether the piglin fights the host: its target is a player, and not the guest.
fn fights_the_host(t: &T, id: i32) -> bool {
    mob(t, id).target == Some(Ent::Player) && mob(t, id).bound_player() != Some(guest(t).player_id)
}

/// Angry at a guest who ran out of its range, a piglin turns on the host without gold beside it,
/// its anger still running, then on the guest again once back. Fails on a piglin that stays bound
/// to the guest as long as its anger lasts.
#[test]
fn angry_at_a_guest_out_of_range_a_piglin_fights_the_host() {
    let (mut t, _g) = host_and_guest_in_gold("piglin-far", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let p = piglin(&mut t, feet([0, FLOOR + 1, 0]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    let _ = ticks_until(&mut t, 2, |_| false);
    let brain = mob_mut(&mut t, p).bm.brain.as_mut().expect("brain");
    brain.mem.pig.angry_at.set_exp(guest_uuid, 600);
    assert!(ticks_until(&mut t, 2, |t| mob(t, p).bound_player() == Some(guest_id)), "never dealt with the guest");
    guest_mut(&mut t).pos = feet([60, FLOOR + 1, 0]);
    let _ = ticks_until(&mut t, 30, |_| false);
    assert_eq!(mob(&t, p).target, None, "the host in gold is not taken for the guest");
    t.s.slots[CHEST] = None;
    assert!(ticks_until(&mut t, 60, |t| fights_the_host(t, p)), "the host without gold is ignored");
    assert!(ticks_until(&mut t, 200, |t| t.s.life.vit.health < 20.0), "the piglin never hurt the host");
    assert_eq!(angry_at(&t, p), Some(guest_uuid), "still angry at the guest");
    let at = mob(&t, p).pos();
    guest_mut(&mut t).pos = [at[0], at[1], at[2] + 3.0];
    let back = |t: &T| mob(t, p).target == Some(Ent::Player) && mob(t, p).bound_player() == Some(guest_id);
    assert!(ticks_until(&mut t, 3, back), "the guest back in range is ignored");
}

/// Its anger at a guest over, a piglin attacks the host without gold although the guest, in gold,
/// stayed beside it. Fails on a piglin that stays bound to the guest as long as it senses them.
#[test]
fn calm_again_a_piglin_fights_the_host_beside_a_guest_in_gold() {
    let (mut t, _g) = host_and_guest_in_gold("piglin-beside", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let p = piglin(&mut t, feet([0, FLOOR + 1, 0]));
    let (guest_id, guest_uuid) = (guest(&t).player_id, guest(&t).uuid);
    let _ = ticks_until(&mut t, 2, |_| false);
    let brain = mob_mut(&mut t, p).bm.brain.as_mut().expect("brain");
    // Long enough for its sensors (every 20 ticks) to have noticed the guest beside it.
    brain.mem.pig.angry_at.set_exp(guest_uuid, 30);
    assert!(ticks_until(&mut t, 2, |t| mob(t, p).bound_player() == Some(guest_id)), "never dealt with the guest");
    assert!(ticks_until(&mut t, 40, |t| angry_at(t, p).is_none()), "the anger never ended");
    let guest_health = guest(&t).vit.health;
    t.s.slots[CHEST] = None;
    assert!(ticks_until(&mut t, 60, |t| fights_the_host(t, p)), "the host without gold is ignored");
    assert!(ticks_until(&mut t, 200, |t| t.s.life.vit.health < 20.0), "the piglin never hurt the host");
    // Hit while the anger lasted, the guest only heals since.
    let now = guest(&t).vit.health;
    assert!(now >= guest_health, "the guest in gold is left alone: {guest_health} then {now}");
}

/// A guest the piglin is angry at dies: forgiven, as the host would be. Fails on the code before
/// (the anger waited for the guest's return).
#[test]
fn a_dead_guest_is_forgiven() {
    let (mut t, _g) = host_and_guest_in_gold("piglin-forgives", feet([-3, FLOOR + 1, 0]), feet([3, FLOOR + 1, 0]));
    let p = piglin(&mut t, feet([0, FLOOR + 1, 0]));
    let guest_uuid = guest(&t).uuid;
    let _ = ticks_until(&mut t, 2, |_| false);
    let brain = mob_mut(&mut t, p).bm.brain.as_mut().expect("brain");
    brain.mem.pig.angry_at.set_exp(guest_uuid, 600);
    assert!(ticks_until(&mut t, 2, |t| mob(t, p).target == Some(Ent::Player)), "no target taken");
    guest_mut(&mut t).vit.dead = true;
    let _ = ticks_until(&mut t, 2, |_| false);
    assert_eq!((angry_at(&t, p), mob(&t, p).target), (None, None), "the dead guest is forgiven");
}
