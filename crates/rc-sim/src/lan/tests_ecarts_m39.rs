//! Respawn of a player of an open world, host or guest, before the end of its death: its client
//! alone is told that what it was shown is gone, the others keep it. World generated: the 26.3 data
//! cache and the client jar are required (absent: FAILURE).

use super::tests_g3f05::{G, T, body, drain, feet, guest_packets, guest_ready, host_ready, id_of, ids, join, open, publish, server_tick};
use rc_client::{EntityEvent, Event};

const Y: i32 = 200;

fn run(t: &mut T, c: &str) {
    let mut src = t.s.player_source();
    src.level = 4;
    assert!(t.s.perform(src, c).0, "command refused: {c}");
}

/// Open world with a guest, a cow and a minecart beside both players, on both clients; the spawn
/// point far away. The ids of the two entities.
fn both_see_a_cow_and_a_minecart(tag: &str) -> (T, G, [i32; 2]) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([0, Y, 0]));
    guest_ready(&mut t, feet([2, Y, 2]));
    run(&mut t, "gamerule respawn_radius 0");
    run(&mut t, "setworldspawn 400 200 0");
    run(&mut t, "summon minecraft:cow 3.5 200 3.5 {NoAI:1b,PersistenceRequired:1b}");
    run(&mut t, "summon minecraft:minecart 5.5 200 0.5 {NoGravity:1b}");
    for _ in 0..3 {
        server_tick(&mut t);
    }
    let cow = t.s.mobs.list.iter().find(|m| m.kind == crate::mobs::species::Kind::Cow).expect("cow");
    let cart = t.s.carts.list.iter().flatten().next().expect("minecart");
    assert!(cow.track.seen() && cow.track.has_guest(0) && cart.track.seen, "setup: not on both clients");
    let entities = [cow.id, cart.id];
    let _ = (drain(&t), guest_packets(&g));
    (t, g, entities)
}

/// Ids removed from the guest's client before its respawn packet, if any, or in all.
fn removed_from_guest(t: &T, g: &G) -> (Vec<i32>, bool) {
    let ids = ids(t);
    let mut removed = Vec::new();
    for p in guest_packets(g) {
        if id_of(&p) == ids.respawn {
            return (removed, true);
        }
        if id_of(&p) == ids.remove_entities {
            let list = rc_proto_v777::entity::read_remove_entities(&mut rc_proto::Reader::new(body(&p)));
            removed.extend(list.expect("removal read back"));
        }
    }
    (removed, false)
}

/// The same for the host's client.
fn removed_from_host(t: &T) -> (Vec<i32>, bool) {
    let mut removed = Vec::new();
    for e in drain(t) {
        match e {
            Event::Respawn { .. } => return (removed, true),
            Event::Entity(EntityEvent::Remove(ids)) => removed.extend(ids),
            _ => {}
        }
    }
    (removed, false)
}

/// Fails on the code before: neither was told, and both stayed on the guest's client, which keeps
/// its entities through a respawn in the same world.
#[test]
fn a_guest_respawning_at_once_is_told_what_it_no_longer_sees() {
    let (mut t, g, entities) = both_see_a_cow_and_a_minecart("m39-guest-at-once");
    t.s.as_guest(0, |sv| {
        assert!(sv.hurt("minecraft:generic_kill", 1000.0) && sv.life.vit.dead, "setup: the guest survived");
        sv.perform_respawn();
    });
    let (removed, respawned) = removed_from_guest(&t, &g);
    assert!(respawned);
    for id in entities {
        assert!(removed.contains(&id), "{id} in {removed:?}");
    }
    let (from_host, _) = removed_from_host(&t);
    assert!(!entities.iter().any(|id| from_host.contains(id)), "the host still sees them: {from_host:?}");
}

/// A host dead for more than 20 ticks still gets what the guests see (its view is theirs): a cow
/// come since its removal goes too before its respawn. Fails on the code before (nothing told).
#[test]
fn a_removed_host_is_told_at_its_respawn_what_came_since() {
    let (mut t, g, entities) = both_see_a_cow_and_a_minecart("m39-host-late");
    assert!(t.s.hurt("minecraft:generic_kill", 1000.0) && t.s.life.vit.dead, "setup: the host survived");
    for _ in 0..25 {
        server_tick(&mut t);
    }
    let (removed, _) = removed_from_host(&t);
    for id in entities {
        assert!(removed.contains(&id), "{id} in {removed:?}");
    }
    run(&mut t, "summon minecraft:pig 1.5 200 5.5 {NoAI:1b,PersistenceRequired:1b}");
    server_tick(&mut t);
    let pig = t.s.mobs.list.iter().find(|m| m.kind == crate::mobs::species::Kind::Pig).expect("pig").id;
    let shown = |e: &Event| matches!(e, Event::Entity(EntityEvent::Add(a)) if a.id == pig);
    assert!(drain(&t).iter().any(shown), "setup: the host's client was not shown the pig");
    let _ = guest_packets(&g);
    t.s.perform_respawn();
    let (removed, respawned) = removed_from_host(&t);
    assert!(respawned && removed.contains(&pig), "{pig} in {removed:?}");
    let (from_guest, _) = removed_from_guest(&t, &g);
    assert!(!from_guest.contains(&pig), "the guest still sees it: {from_guest:?}");
}
