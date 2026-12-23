//! Boat aim of the client: what the player's eyes may be inside of, judged as the server does, so
//! that a refused boat makes no arm swing and leaves its turn to the other hand.

use super::*;

const EYE: [f64; 3] = [0.5, 65.62, 0.5];

/// Whether the eyes `eye`, looking toward +z, are held by an entity of kind `kind` at `pos`, with
/// the data `values` (a player: in game mode `game_mode`).
fn eyes_held(eye: [f64; 3], kind: &str, pos: [f64; 3], values: Vec<(u8, Meta)>, game_mode: i32) -> bool {
    let mut s = Scene::new(&data(), 1, 0);
    s.ents.local = LOCAL;
    let add = AddEntity {
        id: 1,
        uuid: 1,
        kind: type_id(&s.ents.type_names, kind),
        pos,
        velocity: [0.0; 3],
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        data: 0,
    };
    s.ents.apply(EntityEvent::Add(Box::new(add)));
    s.ents.apply(EntityEvent::Data { id: 1, values });
    s.players.map.insert(1, PlayerEntry { game_mode, ..Default::default() });
    let to = [eye[0], eye[1], eye[2] + 5.0];
    let area = TargetArea::of(&pick::along_search_box(eye, to, &camera_box(eye)), LOCAL);
    let [old, new] = [TargetPaths::OLD, TargetPaths { kind_flags: true, cached_boxes: true }]
        .map(|paths| pick::holds_eyes(eye, candidates(s.source(), area, paths)));
    assert_eq!(old, new, "{kind}: both paths");
    new
}

/// Eyes inside anything the crosshair can hit refuse the boat, a projectile counting one block
/// around its box. Fails on the code before: only creatures and vehicles counted, by their bare box.
#[test]
fn no_boat_from_inside_what_one_can_aim_at() {
    for kind in
        ["end_crystal", "interaction", "tnt", "falling_block", "leash_knot", "cow", "oak_boat", "armor_stand", "player"]
    {
        assert!(eyes_held(EYE, kind, [0.5, 65.3, 0.5], vec![], 0), "{kind}");
    }
    // Hung on the north side of the block, facing south: the eyes in their thickness.
    for kind in ["item_frame", "painting"] {
        let south = vec![(8, Meta::Direction(3))];
        assert!(eyes_held([0.5, 65.62, 0.02], kind, [0.5, 65.5, 0.03], south, 0), "{kind}");
    }
    for kind in ["shulker_bullet", "fireball", "wind_charge"] {
        assert!(eyes_held(EYE, kind, [1.6, 65.5, 0.5], vec![], 0), "{kind} less than a block away");
        assert!(!eyes_held(EYE, kind, [2.7, 65.5, 0.5], vec![], 0), "{kind} further");
    }
}

/// Eyes inside what cannot be aimed at do not: a marker armor stand, a spectator, an item, the
/// Ender dragon's large box away from its parts. Fails on the code before for the spectator and the
/// dragon, creatures counted by their box (a marker's has no size, an item was never counted).
#[test]
fn a_boat_from_inside_what_one_cannot_aim_at() {
    let around = [0.5, 65.3, 0.5];
    assert!(!eyes_held(EYE, "armor_stand", around, vec![(15, Meta::Byte(0x10))], 0), "marker");
    assert!(!eyes_held(EYE, "player", around, vec![], 3), "spectator");
    assert!(!eyes_held(EYE, "item", around, vec![], 0), "item");
    // The parts of a dragon that has not flown yet are around the world's origin.
    let dragon = [6.5, 64.0, 0.5];
    assert!(!eyes_held(EYE, "ender_dragon", dragon, vec![], 0), "large box");
    assert!(eyes_held([0.5, 1.62, 0.5], "ender_dragon", dragon, vec![], 0), "a part");
}

/// The crosshair aims at a shulker bullet up to one block around its box, like at a fireball. Fails
/// on the code before: only by its bare box.
#[test]
fn a_shulker_bullet_is_aimed_at_a_block_around() {
    let aim = |x: f64| aim_at("shulker_bullet", [x, 65.5, 3.0], 1.0, LOCAL, None);
    assert!(matches!(aim(1.5), Hit::Entity { id: 1, .. }), "{:?}", aim(1.5));
    assert_eq!(aim(1.8), Hit::Miss);
}
