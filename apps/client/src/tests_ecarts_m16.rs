//! Where the client seats riders: the points of the game, babies, sizes and poses included. Without a
//! world nor a window.

use rc_client::EntityEvent;
use rc_proto_v777::entity::{AddEntity, Meta};

use crate::entities::{Entities, Entity};
use crate::riding::{collision_size, passenger_point, rider_attach};

/// Dimensions of the only type of these worlds: width, height, eyes, name.
type Dims = [f32; 4];

fn entity(kind: &str, values: Vec<(u8, Meta)>) -> Entity {
    let mut all = Entities { type_names: vec![format!("minecraft:{kind}")], ..Default::default() };
    all.apply(EntityEvent::Add(Box::new(AddEntity {
        id: 1,
        uuid: 1,
        kind: 0,
        pos: [0.0; 3],
        velocity: [0.0; 3],
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        data: 0,
    })));
    all.apply(EntityEvent::Data { id: 1, values });
    all.map.remove(&1).expect("spawned")
}

fn seat(v: &Entity, dims: Dims) -> [f64; 3] {
    passenger_point(v, 0, Some("text_display"), 1_000, &[dims])
}

fn assert_seat(got: [f64; 3], want: [f64; 3], what: &str) {
    let off = (0..3).map(|k| (got[k] - want[k]).abs()).fold(0.0, f64::max);
    assert!(off < 1.0e-6, "{what}: {got:?} instead of {want:?}");
}

/// Babies seat their riders at a point of their own. Before: at half the height of the adult's.
#[test]
fn babies_have_their_own_seat() {
    let any: Dims = [0.9, 1.9, 1.0, 1.9];
    for (kind, want) in [
        ("cow", [0.0, 0.75, 0.0]),
        ("pig", [0.0, 0.5, 0.0]),
        ("turtle", [0.0, 0.12, -0.075]),
        ("wolf", [0.0, 0.4375, 0.0]),
        ("llama", [0.0, 0.81, -0.15]),
        ("horse", [0.0, 1.0325, 0.0]),
        ("polar_bear", [0.0, 0.625, 0.0]),
        ("strider", [0.0, 0.65625, 0.0]),
        ("happy_ghast", [0.0, 0.95, 0.40375]),
        ("sniffer", [0.0, 1.046_875, 0.0]),
        ("zombie", [0.0, 0.98, 0.0]),
    ] {
        assert_seat(seat(&entity(kind, vec![(16, Meta::Bool(true))]), any), want, kind);
    }
    let mut camel = entity("camel", vec![(16, Meta::Bool(true))]);
    camel.meta.insert(20, Meta::Long(1));
    assert_seat(seat(&camel, [1.7, 2.375, 2.275, 2.375]), [0.0, 1.4 - 0.09375, 0.3], "camel");
}

/// Of the two spiders, the large one alone declares a seat: the cave spider carries on top of its box.
/// Before: at the height of the large one.
#[test]
fn a_cave_spider_carries_on_top_of_its_box() {
    assert_seat(seat(&entity("cave_spider", Vec::new()), [0.7, 0.5, 0.45, 0.5]), [0.0, 0.5, 0.0], "cave spider");
    assert_seat(seat(&entity("spider", Vec::new()), [1.4, 0.9, 0.65, 0.9]), [0.0, 0.765, 0.0], "spider");
}

/// The scale attribute raises the seat of the types that declare none; the size of a phantom, the pose
/// of a sniffer and of a goat move it too. Before: none of them did.
#[test]
fn scale_size_and_pose_move_the_seat() {
    let mut villager = entity("villager", Vec::new());
    villager.scale = 2.0;
    assert_seat(seat(&villager, [0.6, 1.95, 1.62, 1.95]), [0.0, 3.9, 0.0], "a villager twice as large");
    let phantom = entity("phantom", vec![(16, Meta::Int(2))]);
    assert_seat(seat(&phantom, [0.9, 0.5, 0.175, 0.5]), [0.0, 0.3375 * 1.3, 0.0], "phantom");
    assert!((rider_attach(&phantom, 1.0) - 0.125 * 1.3).abs() < 1.0e-6, "phantom seated");
    let sniffer = entity("sniffer", vec![(18, Meta::Int(5))]);
    assert_seat(seat(&sniffer, [1.9, 1.75, 1.05, 1.75]), [0.0, 1.35, 0.0], "a digging sniffer");
    let goat = entity("goat", vec![(6, Meta::Pose(6))]);
    assert_seat(seat(&goat, [0.9, 1.3, 1.105, 1.3]), [0.0, 1.1125 * 0.7, 0.0], "a leaping goat");
}

/// A steered mount collides with the box its scale attribute gives it. Before: with that of its type, so
/// a small horse was stopped where it fits, and a large one ran into walls until the server put it back.
#[test]
fn a_steered_mount_collides_at_its_scale() {
    let mut horse = entity("horse", Vec::new());
    assert_eq!(collision_size(&horse, &[[1.5, 1.5, 1.5, 1.5]]), (1.5, 1.5));
    horse.scale = 0.5;
    assert_eq!(collision_size(&horse, &[[1.5, 1.5, 1.5, 1.5]]), (0.75, 0.75));
}
