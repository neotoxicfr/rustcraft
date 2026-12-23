//! Riders turned by their seat and pushed on their mount (M32): expected values written from the
//! 26.3 game, in our own words.

use super::*;
use crate::entities::Entities;
use crate::entity_events::{roar_on_mount, roar_push};
use rc_client::EntityEvent;
use rc_proto_v777::entity::AddEntity;

/// Entities 1, 2… of the given kinds.
fn world(kinds: &[&str]) -> Entities {
    let names = kinds.iter().map(|k| format!("minecraft:{k}")).collect();
    let mut all = Entities { type_names: names, ..Default::default() };
    for i in 0..kinds.len() as i32 {
        let add = AddEntity {
            id: i + 1,
            uuid: i as u128 + 1,
            kind: i,
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        };
        all.apply(EntityEvent::Add(Box::new(add)));
    }
    all
}

/// Body the vehicle `vehicle` (yaw 40, body 25) gives the rider `id` of kind `rider`, one of
/// `count` riders.
fn body_given(vehicle: &str, id: i32, rider: &str, count: usize) -> Option<f32> {
    let mut all = world(&[vehicle]);
    let v = all.map.get_mut(&1).unwrap();
    (v.yaw, v.body) = (40.0, 25.0);
    v.passengers = vec![id; count];
    seat_body(v, id, rider)
}

/// Horses, llamas, camels and chickens give their body to their riders, boats and rafts their yaw;
/// two animals fill a boat and sit sideways, one side or the other by their id, a single one is
/// enough in a chest boat. Nothing from a pig or a minecart, nor for a breeze in a boat.
#[test]
fn seat_gives_its_body() {
    for v in ["horse", "zombie_horse", "camel", "camel_husk", "llama", "trader_llama", "chicken"] {
        assert_eq!(body_given(v, 7, "zombie", 1), Some(25.0), "{v}");
    }
    for v in ["pig", "strider", "minecart", "ravager", "happy_ghast"] {
        assert_eq!(body_given(v, 7, "zombie", 1), None, "{v}");
    }
    for v in ["oak_boat", "bamboo_raft"] {
        assert_eq!(body_given(v, 7, "player", 2), Some(40.0));
        assert_eq!(body_given(v, 7, "villager", 2), Some(40.0));
        assert_eq!(body_given(v, 7, "cow", 1), Some(40.0));
        assert_eq!(body_given(v, 8, "cow", 2), Some(130.0));
        assert_eq!(body_given(v, 7, "cow", 2), Some(310.0));
        assert_eq!(body_given(v, 7, "breeze", 1), None);
    }
    assert_eq!(body_given("oak_chest_boat", 8, "cow", 1), Some(130.0));
    assert_eq!(body_given("bamboo_chest_raft", 8, "cow", 1), Some(130.0));
}

/// A mob in a boat is held whole: yaw on the body, head within its reach; a player keeps its yaw
/// and its head, a mob on a horse its own too.
#[test]
fn boat_holds_a_mob_whole() {
    let mut all = world(&["goat", "player", "zombie"]);
    let mut turn = |id: i32, in_boat: bool| {
        let e = all.map.get_mut(&id).unwrap();
        (e.yaw, e.head) = (10.0, 100.0);
        turn_rider(e, 40.0, in_boat);
        (e.body, e.yaw, e.head)
    };
    assert_eq!(turn(1, true), (40.0, 40.0, 55.0));
    assert_eq!(turn(3, true), (40.0, 40.0, 100.0));
    assert_eq!(turn(2, true), (40.0, 10.0, 100.0));
    assert_eq!(turn(1, false), (40.0, 10.0, 100.0));
}

/// An armadillo in a boat looks aside by 32°, rolled up not at all.
#[test]
fn rolled_armadillo_in_a_boat_looks_ahead() {
    for (state, head) in [(0, 72.0), (1, 40.0), (2, 40.0)] {
        let mut all = world(&["armadillo"]);
        let e = all.map.get_mut(&1).unwrap();
        e.meta.insert(18, rc_proto_v777::entity::Meta::Int(state));
        e.head = 100.0;
        turn_rider(e, 40.0, true);
        assert_eq!(e.head, head, "state {state}");
    }
}

/// Ravager's roar: 4 over the distance away from it and 0.2 upwards, for what touches its box
/// widened by 4; nothing further.
#[test]
fn roar_pushes_within_reach() {
    let ravager = ([10.0, 64.0, 10.0], (1.95, 2.2));
    let horse = (1.4, 1.6);
    let push = roar_push(ravager, [13.0, 64.0, 10.0], horse).expect("3 blocks away");
    assert!((push[0] - 4.0 / 3.0).abs() < 1e-12 && push[1] == 0.2 && push[2] == 0.0, "{push:?}");
    // Reach: half of the two widths, plus 4.
    assert!(roar_push(ravager, [15.67, 64.0, 10.0], horse).is_some());
    assert!(roar_push(ravager, [15.68, 64.0, 10.0], horse).is_none());
    assert!(roar_push(ravager, [13.0, 70.3, 10.0], horse).is_none());
    assert!(roar_push(ravager, [13.0, 58.5, 10.0], horse).is_some());
    // On the spot: no division by zero.
    assert_eq!(roar_push(ravager, [10.0, 64.0, 10.0], horse), Some([0.0, 0.2, 0.0]));
}

/// The roar pushes the living mount within reach, by its own size; not a boat, another ravager, a
/// dead horse, one out of reach nor an entity that is gone.
#[test]
fn roar_pushes_the_living_mount() {
    let ravager = ([10.0, 64.0, 10.0], (1.95, 2.2));
    let push = |kind: &str, x: f64, health: f32| {
        let mut all = world(&[kind]);
        all.dims = vec![[1.4, 1.6, 1.52, 1.6]];
        let e = all.map.get_mut(&1).unwrap();
        e.pos = [x, 64.0, 10.0];
        e.meta.insert(9, rc_proto_v777::entity::Meta::Float(health));
        roar_on_mount(&all, ravager, 1)
    };
    for kind in ["horse", "camel", "pig"] {
        let v = push(kind, 13.0, 20.0).expect(kind);
        assert!((v[0] - 4.0 / 3.0).abs() < 1e-12 && v[1] == 0.2 && v[2] == 0.0, "{kind} {v:?}");
    }
    assert!(push("horse", 15.67, 20.0).is_some());
    assert_eq!(push("horse", 15.68, 20.0), None);
    assert_eq!(push("horse", 13.0, 0.0), None);
    assert_eq!(push("oak_boat", 13.0, 20.0), None);
    assert_eq!(push("ravager", 13.0, 20.0), None);
    assert_eq!(roar_on_mount(&world(&["horse"]), ravager, 2), None);
}
