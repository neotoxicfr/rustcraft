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

/// Open world with a guest and one entity of each kind tracked by distance beside both players, all
/// of them on both clients: their names and ids.
fn both_see_what_is_around(tag: &str) -> (T, G, Vec<(&'static str, i32)>) {
    let mut t = open(tag);
    publish(&mut t, false);
    let g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([0, Y, 0]));
    guest_ready(&mut t, feet([2, Y, 2]));
    let _ = (drain(&t), guest_packets(&g));
    run(&mut t, "gamerule respawn_radius 0");
    run(&mut t, "summon minecraft:cow 3.5 200 3.5 {NoAI:1b,PersistenceRequired:1b}");
    run(&mut t, "summon minecraft:minecart 5.5 200 0.5 {NoGravity:1b}");
    run(&mut t, "summon minecraft:end_crystal 1.5 200 6.5");
    run(&mut t, "summon minecraft:area_effect_cloud 5.5 200 5.5 {Radius:1f,Duration:2000}");
    for _ in 0..3 {
        server_tick(&mut t);
    }
    let entities = vec![
        ("cow", t.s.mobs.list.iter().find(|m| m.kind == crate::mobs::species::Kind::Cow).expect("cow").id),
        ("minecart", t.s.carts.list.iter().flatten().next().expect("minecart").id),
        ("crystal", t.s.mobs.end.crystals[0].id),
        ("cloud", t.s.proj.clouds[0].id),
    ];
    let (host, guest) = (added(&drain(&t)), added_to_guest(&t, &guest_packets(&g)));
    for (what, id) in &entities {
        assert!(host.contains(id) && guest.contains(id), "setup: the {what} is not on both clients");
    }
    (t, g, entities)
}

/// Ids of the entities shown to the host's client by `events`.
fn added(events: &[Event]) -> Vec<i32> {
    events.iter().filter_map(|e| if let Event::Entity(EntityEvent::Add(a)) = e { Some(a.id) } else { None }).collect()
}

/// The same for the guest's client.
fn added_to_guest(t: &T, packets: &[Vec<u8>]) -> Vec<i32> {
    let add = ids(t).add_entity;
    let read = |p: &Vec<u8>| rc_proto_v777::entity::read_add_entity(&mut rc_proto::Reader::new(body(p)));
    packets.iter().filter(|p| id_of(p) == add).map(|p| read(p).expect("entity read back").id).collect()
}

fn kill_and_respawn_guest(t: &mut T) {
    t.s.as_guest(0, |sv| {
        assert!(sv.hurt("minecraft:generic_kill", 1000.0) && sv.life.vit.dead, "setup: the guest survived");
        sv.perform_respawn();
    });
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

/// Fails on the code before: nothing was told, and all of it stayed on the guest's client, which
/// keeps its entities through a respawn in the same world.
#[test]
fn a_guest_respawning_at_once_is_told_what_it_no_longer_sees() {
    let (mut t, g, entities) = both_see_what_is_around("m39-guest-at-once");
    run(&mut t, "setworldspawn 400 200 0");
    kill_and_respawn_guest(&mut t);
    let (removed, respawned) = removed_from_guest(&t, &g);
    assert!(respawned);
    let (from_host, _) = removed_from_host(&t);
    for (what, id) in entities {
        assert!(removed.contains(&id), "the {what} in {removed:?}");
        assert!(!from_host.contains(&id), "the host still sees the {what}: {from_host:?}");
    }
}

/// Dead and back beside them, the guest is shown again everything it was told gone, though the host
/// never stopped seeing it. A mark common to every client left the end crystals out: there, solid
/// and explosive, but no longer on the guest's screen.
#[test]
fn a_guest_respawning_nearby_is_shown_again_what_is_around() {
    let (mut t, g, entities) = both_see_what_is_around("m39-guest-nearby");
    kill_and_respawn_guest(&mut t);
    // Its client acknowledged the chunks of its login: those of the respawn may go.
    t.s.lan.as_mut().expect("open world").guests[0].chunks.acked(64.0);
    for _ in 0..5 {
        server_tick(&mut t);
    }
    let packets = guest_packets(&g);
    let respawn = packets.iter().position(|p| id_of(p) == ids(&t).respawn).expect("the respawn");
    let shown = added_to_guest(&t, &packets[respawn..]);
    let (from_host, _) = removed_from_host(&t);
    for (what, id) in entities {
        assert_eq!(shown.iter().filter(|s| **s == id).count(), 1, "the {what} in {shown:?}");
        assert!(!from_host.contains(&id), "the host still sees the {what}: {from_host:?}");
    }
}

/// A host dead for more than 20 ticks is told once that it sees nothing any more, and is shown
/// nothing new until its respawn; the guest goes on seeing everything.
#[test]
fn a_removed_host_sees_nothing_until_its_respawn() {
    let (mut t, g, entities) = both_see_what_is_around("m39-host-late");
    assert!(t.s.hurt("minecraft:generic_kill", 1000.0) && t.s.life.vit.dead, "setup: the host survived");
    for _ in 0..25 {
        server_tick(&mut t);
    }
    run(&mut t, "summon minecraft:pig 1.5 200 5.5 {NoAI:1b,PersistenceRequired:1b}");
    server_tick(&mut t);
    let pig = t.s.mobs.list.iter().find(|m| m.kind == crate::mobs::species::Kind::Pig).expect("pig").id;
    t.s.perform_respawn();
    let events = drain(&t);
    let respawn = events.iter().position(|e| matches!(e, Event::Respawn { .. })).expect("the respawn");
    assert!(!added(&events[..respawn]).contains(&pig), "the pig shown to a removed player");
    let removed: Vec<i32> = events[..respawn]
        .iter()
        .flat_map(|e| if let Event::Entity(EntityEvent::Remove(ids)) = e { ids.as_slice() } else { &[] })
        .copied()
        .collect();
    let packets = guest_packets(&g);
    assert!(added_to_guest(&t, &packets).contains(&pig), "the guest sees the pig");
    let gone = ids(&t).remove_entities;
    let from_guest: Vec<i32> = packets
        .iter()
        .filter(|p| id_of(p) == gone)
        .flat_map(|p| rc_proto_v777::entity::read_remove_entities(&mut rc_proto::Reader::new(body(p))).expect("removal"))
        .collect();
    for (what, id) in entities {
        assert_eq!(removed.iter().filter(|r| **r == id).count(), 1, "the {what} in {removed:?}");
        assert!(!from_guest.contains(&id), "the guest still sees the {what}: {from_guest:?}");
    }
}
