//! Aiming and camera of a spectator: dragon parts under the crosshair, eyes and view of the entity
//! looked through, its pull-back and what shakes it, teleport that keeps the interpolation. Each
//! test fails on the code before it.

use super::*;
use crate::camera::{Camera, TickIn};
use crate::entities::{Entities, dragon_parts};
use crate::grid_world::hides_followed;
use crate::pick::{self, Hit};
use crate::pick_targets::{TargetArea, TargetPaths, TargetSource, candidates};
use crate::players::PlayerList;
use crate::stack::ComponentIds;
use rc_client::EntityEvent;
use rc_data::Aabb;
use rc_proto_v777::entity::{AddEntity, Meta};
use rc_proto_v777::item::ItemStack;
use rc_proto_v777::play::{PlayerPosition, relative};

/// Eyes of the scenes, looking toward +z.
const EYE: [f64; 3] = [0.5, 65.62, 0.5];

struct Scene {
    data: std::sync::Arc<rc_data::VersionData>,
    ents: Entities,
    ids: ComponentIds,
}

impl Scene {
    fn new() -> Scene {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
        let names = data.registry("minecraft:entity_type").expect("type registry").entries.clone();
        let ents = Entities { type_names: names, dims: data.entity_dims.clone(), local: -7, ..Default::default() };
        let ids = ComponentIds::new(&data);
        Scene { data, ents, ids }
    }

    /// Entity `id` of kind `kind` standing at `pos`; `data`: value of its spawn packet.
    fn spawn(&mut self, id: i32, kind: &str, pos: [f64; 3], data: i32) -> &mut Entity {
        let at = self.ents.type_names.iter().position(|n| n.strip_prefix("minecraft:") == Some(kind));
        let add = AddEntity {
            id,
            uuid: 0x7000 + id as u128,
            kind: at.unwrap_or_else(|| panic!("kind {kind} missing from the registry")) as i32,
            pos,
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data,
        };
        self.ents.apply(EntityEvent::Add(Box::new(add)));
        self.ents.map.get_mut(&id).expect("spawned")
    }

    /// Dragon 1 flying level, facing −z (its head 6.5 blocks in front of `pos`).
    fn dragon(&mut self, pos: [f64; 3]) {
        let e = self.spawn(1, "ender_dragon", pos, 0);
        e.history = vec![[pos[1], 0.0, 0.0]; 64];
        e.extra[0] = 0.0;
    }

    /// Normal targeting (blocks 4.5, entities 3, no block around) from `eye` toward +z, the camera
    /// on the entity `followed` or on the local player.
    fn aim(&self, eye: [f64; 3], followed: Option<i32>) -> Hit {
        let body =
            Aabb { min: [eye[0] - 0.3, eye[1] - 1.62, eye[2] - 0.3], max: [eye[0] + 0.3, eye[1] + 0.18, eye[2] + 0.3] };
        let dir = [0.0, 0.0, 1.0];
        let mut area = TargetArea::of(&pick::gaze_search_box(&body, dir, 4.5), followed.unwrap_or(-7));
        area.followed = followed;
        let players = PlayerList::default();
        let source = TargetSource {
            ents: &self.ents,
            players: &players,
            table: &self.data.entity_dims,
            painting: |_: i32| None,
            component_ids: &self.ids,
        };
        let found = candidates(source, area, TargetPaths::current());
        pick::pick(eye, dir, &body, 4.5, 3.0, &|_, _, _| pick::plain(&[]), &pick::no_interaction, found)
    }

    /// Gaze through entity `id` at the fraction `pt`.
    fn through(&self, id: i32, pt: f32) -> Gaze {
        let e = &self.ents.map[&id];
        let table = &self.data.entity_dims;
        Gaze::through(e, f64::from(e.size(table).eye), e.bounding_box(table, &|_| None, false), id, pt)
    }
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-6)
}

/// The crosshair on the head of a dragon gives the head (id of the dragon + 1), at the head's box.
#[test]
fn dragon_is_aimed_at_by_its_parts() {
    let mut s = Scene::new();
    // Head: 1 × 1 block at (0.5, 65, 2.5).
    s.dragon([0.5, 65.0, 9.0]);
    match s.aim(EYE, None) {
        Hit::Entity { id: 2, at } => assert!(close(at, [0.5, 65.62, 2.0]), "{at:?}"),
        h => panic!("{h:?}"),
    }
}

/// The 16 × 8 box of the dragon itself is empty where no part stands.
#[test]
fn dragon_box_corner_is_empty() {
    let mut s = Scene::new();
    // Box of the dragon from x = −0.5 and z = 1; nearest wing from x = 1.
    s.dragon([7.5, 64.0, 9.0]);
    assert_eq!(s.aim(EYE, None), Hit::Miss);
}

/// A part is found by its box alone: the dragon standing in a section the search leaves out does
/// not hide its head.
#[test]
fn dragon_part_found_whatever_the_section_of_the_dragon() {
    let mut s = Scene::new();
    s.dragon([0.5, 65.0, 16.5]);
    assert!(matches!(s.aim([0.5, 65.62, 8.0], None), Hit::Entity { id: 2, .. }));
}

/// The eight ids after a dragon's stand for its parts, unless an entity bears one of them.
#[test]
fn part_ids_lead_back_to_the_dragon() {
    let mut s = Scene::new();
    s.dragon([10.0, 70.0, -4.0]);
    s.spawn(5, "cow", [100.0, 64.0, 100.0], 0);
    let part = |id: i32| s.ents.part_owner(id).map(|(e, index)| (e.id, index));
    assert_eq!((part(1), part(2), part(9), part(10)), (None, Some((1, 0)), Some((1, 7)), None));
    assert_eq!(part(5), None, "the cow");
    // Interaction point and F3+I: feet of the part (first wing 4.5 aside, 2 higher).
    let (owner, feet) = s.ents.aimed(8).expect("wing");
    assert_eq!(owner.id, 1);
    assert!(close(feet, [14.5, 72.0, -4.0]), "{feet:?}");
    assert_eq!(s.ents.aimed(1).map(|(_, feet)| feet), Some([10.0, 70.0, -4.0]));
    assert_eq!(s.ents.aimed_uuid(1), Some(0x7001));
    assert_ne!(s.ents.aimed_uuid(2), Some(0x7001), "a part has its own");
    let head = dragon_parts::boxes(&s.ents.map[&1])[0];
    assert!(close(head.min, [9.5, 70.0, -11.0]) && close(head.max, [10.5, 71.0, -10.0]), "{head:?}");
}

/// Eyes in the box of the entity looked through: it is never aimed at, what stands in front is.
/// Its parts are not either, for a dragon.
#[test]
fn the_followed_entity_is_never_its_own_target() {
    let mut s = Scene::new();
    s.spawn(1, "zombie", [0.5, 64.0, 0.5], 0);
    assert!(matches!(s.aim(EYE, None), Hit::Entity { id: 1, .. }), "someone else's zombie");
    assert_eq!(s.aim(EYE, Some(1)), Hit::Miss);
    s.spawn(2, "zombie", [0.5, 64.0, 2.5], 0);
    assert!(matches!(s.aim(EYE, Some(1)), Hit::Entity { id: 2, .. }));
    let mut s = Scene::new();
    s.dragon([0.5, 65.0, 9.0]);
    assert_eq!(s.aim(EYE, Some(1)), Hit::Miss);
}

/// A sulfur cube with an item in its body lets the gaze of eyes inside its box through; an empty
/// one stops it.
#[test]
fn sulfur_cube_with_an_item_is_not_aimed_at_from_inside() {
    let mut s = Scene::new();
    s.spawn(1, "sulfur_cube", [0.5, 64.0, 0.5], 0);
    s.ents.apply(EntityEvent::Data { id: 1, values: vec![(18, Meta::Int(4))] });
    assert!(matches!(s.aim(EYE, None), Hit::Entity { id: 1, .. }), "empty");
    let item = ItemStack { item: 1, count: 1, added: vec![], removed: vec![] };
    s.ents.map.get_mut(&1).expect("cube").equipment[6] = Some(item);
    assert_eq!(s.aim(EYE, None), Hit::Miss, "from inside");
    assert!(matches!(s.aim([0.5, 65.62, -2.0], None), Hit::Entity { id: 1, .. }), "from outside");
}

/// Eyes of a followed mob: its head turning from 80° to 90° over the tick, not its body; its
/// position interpolated. The attack-range targeting leaves from the end of the tick.
#[test]
fn gaze_follows_the_head_of_a_mob() {
    let mut s = Scene::new();
    let e = s.spawn(1, "zombie", [2.0, 64.0, 0.0], 0);
    (e.pos_o, e.head_o, e.head) = ([0.0, 64.0, 0.0], 80.0, 90.0);
    (e.body, e.yaw, e.pitch_o, e.pitch) = (0.0, 0.0, 10.0, 20.0);
    let eye_height = f64::from(s.ents.map[&1].size(&s.data.entity_dims).eye);
    let g = s.through(1, 0.5);
    assert_eq!(g.eye, [1.0, 64.0 + eye_height, 0.0]);
    assert_eq!(g.dir, rc_physics::view_vector(15.0, 85.0));
    assert_eq!(g.tick_eye, [2.0, 64.0 + eye_height, 0.0]);
    assert_eq!(g.head_dir, rc_physics::view_vector(20.0, 90.0));
    assert_eq!((g.followed, g.root), (Some(1), 1));
    // Box of the entity itself, where it stands now.
    assert!((g.body.min[0] - 1.7).abs() < 1e-6 && (g.body.max[1] - 65.95).abs() < 1e-6, "{:?}", g.body);
}

/// The eyes of a followed mob rise with its scale.
#[test]
fn eyes_of_a_followed_mob_follow_its_scale() {
    let mut s = Scene::new();
    s.spawn(1, "zombie", [0.0, 64.0, 0.0], 0);
    let height = |s: &Scene| s.through(1, 1.0).eye[1] - 64.0;
    let normal = height(&s);
    s.ents.map.get_mut(&1).expect("zombie").scale = 2.0;
    assert!((height(&s) - 2.0 * normal).abs() < 1e-6);
}

/// Without a head: the rotation of the boat itself; a frame on a west wall looks west from the
/// middle of its box, not from the corner of the block its packet names.
#[test]
fn gaze_of_a_boat_and_of_an_item_frame() {
    let mut s = Scene::new();
    let e = s.spawn(1, "oak_boat", [0.0, 64.0, 0.0], 0);
    (e.yaw_o, e.yaw) = (20.0, 40.0);
    let g = s.through(1, 0.5);
    assert_eq!(g.dir, rc_physics::view_vector(0.0, 30.0));
    assert_eq!(g.head_dir, rc_physics::view_vector(0.0, 0.0), "no head: south");
    s.spawn(2, "item_frame", [5.0, 70.0, 5.0], 4);
    let g = s.through(2, 0.5);
    assert_eq!(g.dir, rc_physics::view_vector(0.0, 90.0));
    assert!((g.eye[0] - 5.968_75).abs() < 1e-9 && (g.eye[2] - 5.5).abs() < 1e-9, "{:?}", g.eye);
}

/// Attack-range targeting: the segment leaves the eyes of the end of the tick, the block it finds
/// is kept or not by its distance to the eyes of the frame.
#[test]
fn attack_range_block_measured_from_the_eyes_of_the_frame() {
    const FULL: [Aabb; 1] = [Aabb { min: [0.0; 3], max: [1.0; 3] }];
    let wall = |_: i32, _: i32, z: i32| pick::plain(if z == 4 { &FULL[..] } else { &[][..] });
    let reach = pick::AttackReach { min: 0.0, max: 4.5, margin: 0.0 };
    let open = [-3.0e7, 3.0e7, -3.0e7, 3.0e7];
    let from = |frame_eye: [f64; 3]| {
        let (eye, dir) = ([0.5, 65.62, -0.3], [0.0, 0.0, 1.0]);
        pick::pick_attack(eye, frame_eye, dir, reach, 0.0, 4.5, open, &wall, &pick::no_interaction, std::iter::empty())
    };
    assert!(matches!(from([0.5, 65.62, -0.3]), Hit::Block { pos: [0, 65, 4], .. }));
    assert_eq!(from([0.5, 65.62, -0.6]), Hit::Miss, "4.6 blocks from the frame's eyes");
}

/// Third-person pull-back: `camera_distance` of the followed entity × its scale, 4 when it is not
/// living, or that of the living mount it rides when it is longer.
#[test]
fn pull_back_of_the_followed_entity() {
    let mut s = Scene::new();
    let kinds = ["zombie", "ender_dragon", "giant", "ghast", "happy_ghast", "oak_boat"];
    for (id, kind) in kinds.into_iter().enumerate() {
        s.spawn(id as i32, kind, [0.0; 3], 0);
    }
    s.ents.map.get_mut(&0).expect("zombie").scale = 1.5;
    let names = vec!["minecraft:scale".to_owned(), "minecraft:camera_distance".to_owned()];
    let of = |s: &Scene, id: i32, vehicle: Option<i32>| {
        pull_back_through(&s.ents.map[&id], vehicle.map(|v| &s.ents.map[&v]), &names)
    };
    assert_eq!([0, 1, 2, 3, 4, 5].map(|id| of(&s, id, None)), [6.0, 16.0, 16.0, 8.0, 8.0, 4.0]);
    assert_eq!((of(&s, 0, Some(4)), of(&s, 0, Some(5)), of(&s, 1, Some(4))), (8.0, 6.0, 16.0));
    s.ents.map.get_mut(&0).expect("zombie").set_synced_attribute(1, 10.0);
    assert_eq!(of(&s, 0, None), 15.0, "value sent by the server");
}

/// The view shakes with the wounds and the death of the followed entity; only a player's swings
/// and leans to the side of the wound, and a boat's never moves.
#[test]
fn view_shakes_with_the_followed_entity() {
    let mut s = Scene::new();
    let e = s.spawn(1, "zombie", [0.0; 3], 0);
    assert_eq!(shake_through(e, 0.25), Shake::default());
    (e.hurt_time, e.hurt_dir) = (7, 30.0);
    // Two ticks after the death.
    e.death_time = 3;
    e.meta.insert(9, rc_proto_v777::entity::Meta::Float(0.0));
    assert_eq!(shake_through(e, 0.25), Shake { hurt: Some((6.75, 0.0)), death: Some(2.25), stride: None });
    let e = s.spawn(2, "player", [0.0; 3], 0);
    (e.bob_o, e.bob) = (0.0, 0.1);
    (e.hurt_time, e.hurt_dir) = (7, 30.0);
    let shake = shake_through(e, 0.5);
    assert_eq!((shake.stride, shake.hurt), (Some((0.0, 0.05)), Some((6.5, 30.0))));
    let e = s.spawn(3, "oak_boat", [0.0; 3], 0);
    e.hurt_time = 5;
    assert_eq!(shake_through(e, 0.0), Shake::default());
    // On the view: nothing of the local player's walk is left.
    let camera = Camera::default();
    assert_eq!(camera.render_view_shaken(0.0, false, &Shake::default()).tilt, glam::Mat4::IDENTITY);
    let dying = camera.render_view_shaken(0.0, false, &Shake { death: Some(20.0), ..Shake::default() });
    assert!(dying.fov < 70.0 && dying.tilt != glam::Mat4::IDENTITY);
}

/// Field of view: that of the followed entity (none for a mob), whatever the local player does.
#[test]
fn field_of_view_of_the_followed_entity() {
    let mut camera = Camera::default();
    let sprint = |followed_fov| TickIn {
        eye_height: 1.62,
        flying: true,
        movement_speed: 0.13,
        on_ground: true,
        swimming: false,
        dead: false,
        riding: false,
        moved: 0.0,
        speed: 0.0,
        yaw: 0.0,
        pitch: 0.0,
        followed_fov,
    };
    let settled = |camera: &mut Camera, followed: Option<f32>| {
        for _ in 0..40 {
            camera.tick(&sprint(followed));
        }
        camera.render_view(1.0, false, None).fov
    };
    assert!(settled(&mut camera, None) > 80.0, "the player's own flight and sprint");
    assert!((settled(&mut camera, Some(1.0)) - 70.0).abs() < 0.01, "through a mob");
    let drawing = UseFov::of(Some(("minecraft:bow", 20)));
    let archer = camera.fov_modifier(false, 0.1, 0.1, drawing);
    assert!((archer - 0.85).abs() < 1e-6, "{archer}");
    assert_eq!(UseFov::of(Some(("minecraft:stone", 3))), UseFov::None);
}

/// The followed entity is drawn in first person only while it sleeps, always in third person.
#[test]
fn followed_sleeper_is_drawn_in_first_person() {
    assert!(hides_followed(false, false));
    assert!(!hides_followed(false, true));
    assert!(!hides_followed(true, false) && !hides_followed(true, true));
    let mut s = Scene::new();
    s.spawn(1, "villager", [0.0; 3], 0);
    assert_eq!(s.ents.map[&1].sleeping_pos(), None);
    s.ents.apply(EntityEvent::Data { id: 1, values: vec![(14, Meta::BlockPos(Some([3, 64, -2])))] });
    assert_eq!(s.ents.map[&1].sleeping_pos(), Some([3, 64, -2]));
}

/// Teleport of 5 blocks along x during a walk: the previous position moves by the same offset, so
/// the frames keep interpolating the step; the absolute axes take the new value.
#[test]
fn relative_teleport_moves_the_previous_position_too() {
    let p =
        PlayerPosition { id: 1, pos: [5.0, 70.0, 5.0], delta: [0.0; 3], yaw: 0.0, pitch: 0.0, relative: relative::X };
    let previous = previous_position(&p, [5.8, 64.0, 0.25]);
    assert!(close(previous, [10.8, 70.0, 5.0]), "{previous:?}");
}

/// The hit point sent for a click is relative to where the entity stood when it was aimed at, at
/// the start of the tick, not to where the tick has moved it since. Same for a dragon part.
#[test]
fn hit_point_is_relative_to_the_entity_aimed_at() {
    let mut s = Scene::new();
    s.spawn(1, "zombie", [0.5, 64.0, 2.5], 0);
    let aim = |s: &Scene| Aim::of(s.aim(EYE, None), &s.ents, |e| e.pos);
    let aimed = aim(&s);
    let expected = aimed.offset().expect("zombie");
    assert!(close(expected, [0.0, 1.62, -0.3]), "{expected:?}");
    let path = rc_proto_v777::entity::PositionSync {
        id: 1,
        path: rc_proto_v777::entity::PositionPath { linear: true, steps: vec![([0.8, 64.0, 2.5], 0)] },
        yaw: 0.0,
        pitch: 0.0,
        on_ground: true,
    };
    s.ents.apply(EntityEvent::Sync(path));
    for _ in 0..4 {
        s.ents.tick();
    }
    assert!((s.ents.map[&1].pos[0] - 0.8).abs() < 1e-6, "the zombie walked");
    assert_eq!(aimed.feet, Some([0.5, 64.0, 2.5]));
    assert_eq!(aimed.offset(), Some(expected));
    let mut s = Scene::new();
    s.dragon([0.5, 65.0, 9.0]);
    let head = aim(&s);
    s.ents.map.get_mut(&1).expect("dragon").pos[0] += 0.3;
    assert!(close(head.offset().expect("head"), [0.0, 0.62, -0.5]), "{head:?}");
}

/// A frame stands at the middle of its box, not at the corner of the block its packet names.
#[test]
fn hit_point_on_a_frame_is_relative_to_its_middle() {
    let mut s = Scene::new();
    s.spawn(1, "item_frame", [0.0, 65.0, 2.0], 2);
    let table = s.data.entity_dims.clone();
    let aim = Aim::of(s.aim(EYE, None), &s.ents, |e| e.bounding_box(&table, &|_| None, false).0);
    let offset = aim.offset().expect("frame");
    assert!(close(offset, [0.0, 0.12, -0.031_25]), "{offset:?}");
}

/// The view swings with the velocity the server tells of a followed player, reached over three
/// ticks: walking alone, which it never tells, leaves the view still. A mount stops it at once.
#[test]
fn followed_player_swings_with_its_known_velocity() {
    let mut s = Scene::new();
    s.spawn(1, "player", [0.0, 64.0, 0.0], 0).on_ground = true;
    for step in 1..=10 {
        s.ents.map.get_mut(&1).expect("player").pos[0] = 0.2 * f64::from(step);
        s.ents.tick();
        let e = &s.ents.map[&1];
        assert_eq!((e.bob_o, e.bob), (0.0, 0.0), "step {step}");
    }
    s.ents.apply(EntityEvent::Motion { id: 1, velocity: [0.15, 0.0, 0.0] });
    let mut bobs = Vec::new();
    for _ in 0..4 {
        s.ents.tick();
        bobs.push(s.ents.map[&1].bob);
    }
    // Velocity 0.05, then 0.1 and 0.15 (0.1 at most) kept afterwards.
    let mut expected = 0.0f32;
    for (bob, target) in bobs.iter().zip([0.05f32, 0.1, 0.1, 0.1]) {
        expected += (target - expected) * 0.4;
        assert!((bob - expected).abs() < 1e-6, "{bobs:?}");
    }
    // Swimming stops it; crawling (same pose, without the flag) does not.
    let settle = |s: &mut Scene, flags: i8| {
        s.ents.apply(EntityEvent::Data { id: 1, values: vec![(0, Meta::Byte(flags)), (6, Meta::Pose(3))] });
        (0..60).for_each(|_| s.ents.tick());
        s.ents.map[&1].bob
    };
    assert!(settle(&mut s, 0x10) < 1e-6);
    assert!((settle(&mut s, 0) - 0.1).abs() < 1e-4);
    s.ents.map.get_mut(&1).expect("player").vehicle = Some(9);
    s.ents.tick();
    let e = &s.ents.map[&1];
    assert!((e.bob_o - 0.06).abs() < 1e-4 && e.bob == 0.0, "{} {}", e.bob_o, e.bob);
    assert_eq!(e.velocity, [0.0; 3]);
}
