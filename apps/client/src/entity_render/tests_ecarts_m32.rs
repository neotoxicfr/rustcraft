//! Bodies, poses and animations (M32): expected values written from the 26.3 game, in our own
//! words. Everything is driven tick by tick; nothing depends on the machine's load.

use rc_client::EntityEvent;
use rc_proto_v777::entity::Meta;
use rc_proto_v777::item::ItemStack;

use super::animals::{BodyTurn, body_turn_at, camel_postures};
use super::keyframes::State;
use super::keyframes::testkit::{self, state, test_layer};
use super::tests_c3m11::mat_bits;
use super::tests_g2f03::{Kit, kit};
use super::*;
use crate::entities::{Entities, MountView, passenger_body};
use crate::level_events::WorldRandom;

/// Entities 1, 2… of the given kinds, all at the same place.
fn world(kinds: &[&str]) -> Entities {
    let names = kinds.iter().map(|k| format!("minecraft:{k}")).collect();
    let mut all = Entities { type_names: names, ..Default::default() };
    for i in 0..kinds.len() as i32 {
        let add = rc_proto_v777::entity::AddEntity {
            id: i + 1,
            uuid: 100 + i as u128,
            kind: i,
            pos: [0.5, 64.0, 0.5],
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

fn still() -> RotCtx {
    RotCtx {
        shaking: false,
        upside_down: false,
        fall_flying: false,
        swim: 0.0,
        env: PoseEnv::default(),
        height: 1.8,
        skip_identity_factors: true,
        walk: (0.0, 0.0),
    }
}

/// Render rotations of `e`, its body at `body` degrees.
fn turned(e: &Entity, pt: f32, body: f32, c: &RotCtx) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    pose_rotations(e, pt, body, &mut m, c);
    m
}

fn close(a: Mat4, b: Mat4) {
    assert!(a.abs_diff_eq(b, 1e-5), "{a:?}\n≠\n{b:?}");
}

fn health(all: &mut Entities, id: i32, h: f32) {
    all.apply(EntityEvent::Data { id, values: vec![(9, Meta::Float(h))] });
}

/// The fall starts from upright on the first tick spent dying, red from that tick on; the news of
/// a health of 0 alone starts it. Before: red and leaning one tick too early, and nothing without
/// the death event.
#[test]
fn death_starts_upright_on_the_first_dying_tick() {
    let mut all = testkit::spawn("zombie");
    let fall = |e: &Entity, pt: f32| rotation_y_degrees(180.0).inverse() * turned(e, pt, 0.0, &still());
    health(&mut all, 7, 0.0);
    assert!(all.map[&7].dying() && !red_overlay(&all.map[&7]));
    close(fall(&all.map[&7], 0.9), Mat4::IDENTITY);
    all.tick();
    let e = &all.map[&7];
    assert!(red_overlay(e));
    close(fall(e, 0.0), Mat4::IDENTITY);
    // Half a tick: √(0.5 / 20 × 1.6) = a fifth of a quarter turn.
    close(fall(e, 0.5), Mat4::from_rotation_z(deg(18.0)));
}

/// A mob declared dead by the event goes on dying whatever health comes after.
#[test]
fn declared_death_is_final() {
    let mut all = testkit::spawn("zombie");
    testkit::fire(&mut all, 3);
    all.tick();
    let count = all.map[&7].death_time;
    health(&mut all, 7, 20.0);
    all.tick();
    let e = &all.map[&7];
    assert!(e.dying() && e.alive());
    assert_eq!(e.death_time, count + 1);
}

/// A player brought back to life walks and swings again; its count stays where it stopped, like
/// the game's client. Before: frozen legs, count running on.
#[test]
fn revived_player_moves_again() {
    let mut all = testkit::spawn("player");
    health(&mut all, 7, 0.0);
    for _ in 0..3 {
        all.tick();
    }
    let count = all.map[&7].death_time;
    health(&mut all, 7, 20.0);
    all.tick();
    let e = all.map.get_mut(&7).unwrap();
    assert!(!e.dying());
    assert_eq!(e.death_time, count);
    e.pos_o = e.pos;
    e.pos[0] += 0.2;
    e.redo_walk();
    assert!(e.walk_speed > 0.0);
}

/// Body of a rider: its mount's, dragged along by a fifth of the angle past 50°, at most 85° away.
#[test]
fn passenger_body_follows_the_mount() {
    for (head, body) in [(40.0, 0.0), (50.0, 0.0), (60.0, 12.0), (100.0, 32.0), (120.0, 52.0), (-100.0, -32.0)] {
        assert!((passenger_body(head, 0.0) - body).abs() < 1e-4, "head {head}: {}", passenger_body(head, 0.0));
    }
    // Across the half turn.
    let across = passenger_body(-170.0, 170.0);
    assert!((across - 170.0 + 360.0).abs() < 1e-4 || (across - 170.0).abs() < 1e-4, "{across}");
}

/// Skeleton on a spider: drawn along the spider, its own body again once on foot. On a boat or a
/// minecart: its own body.
#[test]
fn rider_is_drawn_along_its_living_mount() {
    let mut all = world(&["spider", "skeleton", "minecart"]);
    let spider = all.map.get_mut(&1).unwrap();
    (spider.body_o, spider.body) = (80.0, 90.0);
    all.apply(EntityEvent::Passengers { vehicle: 1, passengers: vec![2] });
    let e = &all.map[&2];
    assert_eq!(e.drawn_body(0.5, 95.0), 85.0);
    assert!((e.drawn_body(1.0, 150.0) - 102.0).abs() < 1e-4);
    all.apply(EntityEvent::Passengers { vehicle: 1, passengers: vec![] });
    assert_eq!(all.map[&2].drawn_body(1.0, 150.0), 0.0);
    all.apply(EntityEvent::Passengers { vehicle: 3, passengers: vec![2] });
    assert_eq!(all.map[&2].drawn_body(1.0, 150.0), 0.0);
    // Seated, it does not walk: it starts again from a standing pose.
    let e = all.map.get_mut(&2).unwrap();
    (e.walk_pos, e.walk_speed) = (5.0, 1.0);
    all.tick();
    assert_eq!(all.map[&2].walk_at(0.5), (0.0, 0.0));
}

/// Angle a head may keep from its body, by kind.
#[test]
fn head_limit_per_kind() {
    let of = |k: &str| crate::entities::KindFacts::of(k).head_limit;
    for (kind, limit) in [
        ("axolotl", 1),
        ("dolphin", 1),
        ("frog", 5),
        ("goat", 15),
        ("camel", 30),
        ("camel_husk", 30),
        ("breeze", 30),
        ("armadillo", 32),
        ("ravager", 45),
        ("sniffer", 50),
        ("zombie", 75),
        ("cow", 75),
    ] {
        assert_eq!(of(kind), limit, "{kind}");
    }
    // On the tick: a goat's body comes within 15° of a head that turns at once.
    let mut all = testkit::spawn("goat");
    all.map.get_mut(&7).unwrap().head = 60.0;
    all.tick();
    assert_eq!(all.map[&7].body, 45.0);
}

/// Body of `kind` and its head after a tick with the head turned by 60°.
fn after_a_look_aside(kind: &str, edit: impl FnOnce(&mut Entity)) -> (f32, f32) {
    let mut all = testkit::spawn(kind);
    let e = all.map.get_mut(&7).unwrap();
    edit(e);
    e.head = 90.0;
    all.tick();
    let e = &all.map[&7];
    (e.body, e.head)
}

/// Watched creaking, sitting camel, rolled armadillo: the body does not move; the camel's head
/// stays within 30° of it, the armadillo's on it. Before: the common rule for all.
#[test]
fn held_bodies_stay() {
    let watched = |e: &mut Entity| {
        e.meta.insert(16, Meta::Bool(false));
    };
    assert_eq!(after_a_look_aside("creaking", watched), (0.0, 90.0));
    assert_eq!(after_a_look_aside("creaking", |_| {}), (15.0, 90.0));
    let sitting = |e: &mut Entity| {
        e.meta.insert(20, Meta::Long(-1_000));
    };
    assert_eq!(after_a_look_aside("camel", sitting), (0.0, 30.0));
    let rolled = |e: &mut Entity| {
        e.meta.insert(18, Meta::Int(2));
    };
    assert_eq!(after_a_look_aside("armadillo", rolled), (0.0, 0.0));
    assert_eq!(after_a_look_aside("armadillo", |_| {}), (58.0, 90.0));
    assert_eq!(after_a_look_aside("shulker", |_| {}), (0.0, 90.0));
}

/// Camel standing up: held for 52 ticks, then free.
#[test]
fn camel_body_is_held_while_it_stands_up() {
    let mut all = testkit::spawn("camel");
    let e = all.map.get_mut(&7).unwrap();
    e.meta.insert(20, Meta::Long(1_000));
    assert_eq!(body_turn_at(e, 1_051), BodyTurn::FrozenWithHead(30.0));
    assert_eq!(body_turn_at(e, 1_052), BodyTurn::Common);
    e.meta.insert(20, Meta::Long(-1_000));
    assert_eq!(body_turn_at(e, 9_000), BodyTurn::FrozenWithHead(30.0));
}

/// Phantom: its head shows the yaw the body had the tick before. Ridden happy ghast: body and head
/// on its yaw at once. Silverfish: the body starts the tick on the yaw.
#[test]
fn bodies_that_follow_the_yaw() {
    let mut all = testkit::spawn("phantom");
    all.map.get_mut(&7).unwrap().yaw = 40.0;
    all.tick();
    assert_eq!((all.map[&7].body, all.map[&7].head), (40.0, 0.0));
    all.tick();
    assert_eq!((all.map[&7].body, all.map[&7].head), (40.0, 40.0));

    let mut all = world(&["happy_ghast", "pig"]);
    let ghast = |all: &mut Entities| {
        let e = all.map.get_mut(&1).unwrap();
        e.yaw = 50.0;
        all.tick();
        (all.map[&1].body, all.map[&1].head)
    };
    assert_eq!(ghast(&mut all), (0.0, 0.0), "without a rider");
    all.apply(EntityEvent::Passengers { vehicle: 1, passengers: vec![2] });
    assert_eq!(ghast(&mut all), (50.0, 50.0));

    let mut all = testkit::spawn("silverfish");
    let e = all.map.get_mut(&7).unwrap();
    (e.yaw, e.head) = (90.0, 90.0);
    all.tick();
    assert_eq!(all.map[&7].body, 90.0);
}

/// Camel postures from the date of the last change: met sitting, it already sits; stood up at once
/// by water (date sent 52 ticks back), it plays no standing up; a change of this tick plays it.
/// Before: any change of the value replayed the whole transition.
#[test]
fn camel_plays_only_the_posture_in_progress() {
    let mut all = testkit::spawn("camel");
    let e = all.map.get_mut(&7).unwrap();
    let playing = |e: &Entity| [5, 6, 7, 8].map(|i: usize| State::started(e.extra[i]));
    e.meta.insert(20, Meta::Long(-900));
    camel_postures(e, 1_000);
    assert_eq!(playing(e), [false, true, false, false], "long seated");
    e.meta.insert(20, Meta::Long(948));
    camel_postures(e, 1_000);
    assert_eq!(playing(e), [false; 4], "stood up at once");
    e.meta.insert(20, Meta::Long(1_000));
    camel_postures(e, 1_000);
    assert_eq!(playing(e), [false, false, true, false], "standing up");
    e.meta.insert(19, Meta::Bool(true));
    camel_postures(e, 1_060);
    assert_eq!(playing(e), [false, false, false, true], "dash");
    e.meta.insert(20, Meta::Long(-1_061));
    camel_postures(e, 1_061);
    assert_eq!(playing(e), [true, false, false, false], "sitting down stops the dash");
    camel_postures(e, 1_101);
    assert_eq!(playing(e), [false, true, false, false], "seated after 40 ticks");
}

const ARMS: [(&str, Option<usize>); 6] =
    [("head", None), ("body", None), ("right_arm", None), ("left_arm", None), ("right_leg", None), ("left_leg", None)];

/// The arms sway once: an arm the zombie pose leaves alone (trident raised, spear) keeps the sway
/// it has, an arm it rewrites gets one. A piglin's strike sways twice. Before: a spear or a trident
/// swayed twice, a strike once.
#[test]
fn arms_sway_as_many_times_as_in_the_game() {
    let l = test_layer(&ARMS);
    let all = testkit::spawn("drowned");
    let mut s = state(&all.map[&7], 0.0);
    s.age = 20.0;
    let humanoid_arms = |s: &AnimState| {
        let mut p = Pose::reset(&l, Vec::new(), Vec::new());
        humanoid(&mut p, s);
        p
    };
    let roll = table_cos(20.0 * 0.09) * 0.05 + 0.05;
    for poses in [[arm::SPEAR, arm::EMPTY], [arm::TRIDENT, arm::EMPTY]] {
        s.arm_pose = poses;
        let once = humanoid_arms(&s).parts.clone();
        let mut p = humanoid_arms(&s);
        zombie_arms(&mut p, &s, true, false);
        assert_eq!(p.parts[2], once[2], "{poses:?}: right arm left alone");
        if poses[0] == arm::SPEAR {
            assert_eq!(p.parts[3], once[3]);
        } else {
            assert_eq!(p.parts[3][5], -roll, "rewritten arm");
        }
    }

    let all = testkit::spawn("piglin");
    let mut s = state(&all.map[&7], 0.0);
    (s.age, s.piglin, s.swing) = (20.0, piglin_pose::MELEE, 0.4);
    let mut p = Pose::reset(&l, Vec::new(), Vec::new());
    animate(&mut p, &all.map[&7], &s, 0.0, true);
    assert!((p.parts[2][5] - 2.0 * roll).abs() < 1e-6, "{}", p.parts[2][5]);
    assert!((p.parts[3][5] + 2.0 * roll).abs() < 1e-6, "{}", p.parts[3][5]);
}

/// Dying in a family pose: the death tilt first, then what the family adds; an upside-down phantom
/// pitches the other way; the pufferfish bobs under everything. Before: the family first.
#[test]
fn family_rotations_come_after_the_common_ones() {
    let mut all = testkit::spawn("cod");
    let e = all.map.get_mut(&7).unwrap();
    e.meta.insert(9, Meta::Float(0.0));
    (e.death_time, e.age) = (12, 40);
    let fall = Mat4::from_rotation_z(deg((10.0f32 / 20.0 * 1.6).sqrt() * 90.0));
    let sway = rotation_y_degrees(4.3 * table_sin(0.6 * 40.0));
    let aground = Mat4::from_translation(Vec3::new(0.1, 0.1, -0.1)) * Mat4::from_rotation_z(PI / 2.0);
    let c = still();
    close(turned(e, 0.0, 30.0, &c), rotation_y_degrees(150.0) * fall * sway * aground);

    let mut all = testkit::spawn("phantom");
    let e = all.map.get_mut(&7).unwrap();
    (e.pitch_o, e.pitch) = (20.0, 20.0);
    let up = turned(e, 0.0, 0.0, &still());
    close(up, rotation_y_degrees(180.0) * Mat4::from_rotation_x(deg(20.0)));
    // Upside down: raised straight up by its height and a tenth, then flipped, then pitched.
    let down = turned(e, 0.0, 0.0, &RotCtx { upside_down: true, ..still() });
    let flip = Mat4::from_translation(Vec3::new(0.0, 1.9, 0.0)) * Mat4::from_rotation_z(PI);
    close(down, rotation_y_degrees(180.0) * flip * Mat4::from_rotation_x(deg(-20.0)));

    let mut all = testkit::spawn("iron_golem");
    let e = all.map.get_mut(&7).unwrap();
    let walking = RotCtx { walk: (3.0, 1.0), ..still() };
    assert_ne!(turned(e, 0.0, 0.0, &walking), turned(e, 0.0, 0.0, &still()), "sway of the walk drawn");
}

/// Fish and axolotl read the water around them, not their air: a cod just out of the water flops
/// with its air still full, an axolotl under the rain is not swimming.
#[test]
fn fish_read_the_water_not_their_air() {
    let mut all = testkit::spawn("cod");
    let e = all.map.get_mut(&7).unwrap();
    let dry = turned(e, 0.0, 0.0, &still());
    e.in_water = true;
    let wet = turned(e, 0.0, 0.0, &still());
    close(wet, rotation_y_degrees(180.0));
    assert!(!dry.abs_diff_eq(wet, 1e-3), "a cod on land lies on its side");

    let Some(data) = rc_testdata::version_data() else { return };
    let water = data.blocks.iter().find(|b| b.name == "minecraft:water").expect("water").default_state;
    let sea = move |_: i32, y: i32, _: i32| if y < 64 { water } else { 0 };
    let soaked = |all: &mut Entities, y: f64| {
        for e in all.map.values_mut() {
            e.pos[1] = y;
        }
        water_track(all, &data, &data.entity_dims, &sea);
        all.map[&7].in_water
    };
    for kind in ["cod", "salmon", "tropical_fish", "pufferfish", "tadpole", "squid", "glow_squid", "axolotl", "panda"] {
        let mut all = testkit::spawn(kind);
        assert!(soaked(&mut all, 63.2), "{kind} in the sea");
        assert!(!soaked(&mut all, 64.0), "{kind} on the shore");
    }
}

/// A frog in a floating boat stays dry although its feet are under the surface; the boat sunk, the
/// frog is wet.
#[test]
fn a_floating_boat_keeps_its_riders_dry() {
    let Some(data) = rc_testdata::version_data() else { return };
    let water = data.blocks.iter().find(|b| b.name == "minecraft:water").expect("water").default_state;
    let sea = move |_: i32, y: i32, _: i32| if y < 64 { water } else { 0 };
    let names = &data.registry("minecraft:entity_type").expect("type registry").entries;
    let mut all = Entities { type_names: names.clone(), ..Default::default() };
    for (id, kind, y) in [(1, "minecraft:oak_boat", 63.5), (2, "minecraft:frog", 63.6)] {
        let add = rc_proto_v777::entity::AddEntity {
            id,
            uuid: id as u128,
            kind: names.iter().position(|n| n == kind).expect("kind") as i32,
            pos: [0.5, y, 0.5],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        };
        all.apply(EntityEvent::Add(Box::new(add)));
    }
    let wet = |all: &mut Entities| {
        water_track(all, &data, &data.entity_dims, &sea);
        all.map[&2].in_water
    };
    assert!(wet(&mut all), "swimming beside the boat");
    all.apply(EntityEvent::Passengers { vehicle: 1, passengers: vec![2] });
    assert!(!wet(&mut all), "sitting in it");
    for e in all.map.values_mut() {
        e.pos[1] -= 3.0;
    }
    assert!(wet(&mut all), "sunk with it");
}

/// Fuse of a sulfur cube: shown from its reception, counted down from the next tick, nothing lit before.
#[test]
fn sulfur_cube_fuse_starts_with_its_first_tick() {
    let mut all = testkit::spawn("sulfur_cube");
    assert_eq!(creatures::fuse_left(&all.map[&7], 0.0), 0.0);
    // Shown as soon as received, before any tick reads it.
    all.map.get_mut(&7).unwrap().meta.insert(20, Meta::Int(40));
    assert_eq!(creatures::fuse_left(&all.map[&7], 0.0), 41.0);
    all.tick();
    assert_eq!(creatures::fuse_left(&all.map[&7], 0.0), 40.0);
    all.tick();
    assert_eq!(creatures::fuse_left(&all.map[&7], 0.5), 38.5);
    all.map.get_mut(&7).unwrap().meta.insert(20, Meta::Int(9));
    assert_eq!(creatures::fuse_left(&all.map[&7], 0.5), 9.5);
}

/// Dragon landing 10 blocks above the podium: the neck bends by a trifle, the height counted.
/// Before: bent by 30° at once, as if the dragon were there.
#[test]
fn dragon_bends_its_neck_as_the_podium_comes_closer() {
    let l = test_layer(&[
        ("neck0", None),
        ("neck1", None),
        ("neck2", None),
        ("neck3", None),
        ("neck4", None),
        ("head", None),
    ]);
    let mut all = testkit::spawn("ender_dragon");
    let e = all.map.get_mut(&7).unwrap();
    e.meta.insert(16, Meta::Int(3));
    all.tick();
    let bend = |all: &mut crate::entities::Entities, podium: i32| {
        dragon::see_podium(all, &|| podium);
        let e = &all.map[&7];
        let s = state(e, 1.0);
        let mut p = Pose::reset(&l, Vec::new(), Vec::new());
        dragon::animate(&mut p, e, &s, 1.0);
        let wave = table_cos(0.45 * 4.0 + e.extra[1] * 2.0 * PI) * 0.15;
        (p.parts[4][3] - wave).to_degrees()
    };
    let far = bend(&mut all, 53);
    assert!(far > 0.5 && far < 2.0, "{far}");
    assert!((bend(&mut all, 64) - 30.0).abs() < 1e-3, "on the podium");
    // Taking off too, and a dragon without intelligence.
    let e = all.map.get_mut(&7).unwrap();
    e.meta.insert(16, Meta::Int(4));
    e.meta.insert(15, Meta::Byte(1));
    assert!(bend(&mut all, 53) < 2.0);

    // Landing learnt since the last tick (frames before the next one, or a frozen world): at once
    // right, whether the dragon has already lived a tick (effects included) or none.
    for ticked in [true, false] {
        let mut all = testkit::spawn("ender_dragon");
        all.map.get_mut(&7).unwrap().meta.insert(16, Meta::Int(2));
        if ticked {
            all.tick();
            let e = all.map.get_mut(&7).unwrap();
            dragon::client_fx(e, &mut WorldRandom::default(), &mut || 53, &mut |_| {});
        }
        all.map.get_mut(&7).unwrap().meta.insert(16, Meta::Int(3));
        let first = bend(&mut all, 53);
        assert!(first > 0.5 && first < 2.0, "ticked {ticked}: {first}");
    }
}

/// Crystal of the dragon: chosen on the ticks that search, the nearest within reach; kept until
/// the next search even when another comes closer, forgotten once gone, kept by a dying dragon.
#[test]
fn dragon_keeps_its_crystal_between_two_searches() {
    let mut all = testkit::spawn("ender_dragon");
    let e = all.map.get_mut(&7).unwrap();
    let dims: &[[f32; 4]] = &[[16.0, 8.0, 6.8, 8.0]];
    let size = {
        let c = testkit::spawn("end_crystal");
        crate::entities::Size { w: 2.0, h: 2.0, ..c.map[&7].size(&[[2.0, 2.0, 1.7, 2.0]]) }
    };
    let at = |id: i32, x: f64| (id, [0.5 + x, 64.0, 0.5], size);
    let look = |e: &mut Entity, search: bool, list: &[_]| {
        dragon::track_crystal(e, search, dims, list);
        dragon::crystal(e)
    };
    assert_eq!(look(e, false, &[at(1, 20.0)]), None);
    // Dragon 16 wide, crystal 2: they touch up to 41 blocks away.
    assert_eq!(look(e, true, &[at(1, 41.5)]), None);
    assert_eq!(look(e, true, &[at(1, 40.5), at(2, 20.0)]), Some(2));
    assert_eq!(look(e, false, &[at(1, 5.0), at(2, 20.0)]), Some(2));
    assert_eq!(look(e, true, &[at(1, 5.0), at(2, 20.0)]), Some(1));
    assert_eq!(look(e, false, &[at(2, 20.0)]), None);
    look(e, true, &[at(2, 20.0)]);
    e.death_time = 1;
    assert_eq!(look(e, true, &[at(1, 5.0), at(2, 20.0)]), Some(2));
}

/// Cape of the local player: it sways with the steps; nobody else's does.
#[test]
fn cape_sways_with_the_local_players_steps() {
    let mut all = world(&["player"]);
    let mut me = all.map.remove(&1).unwrap();
    me.on_ground = true;
    all.local = 1;
    all.me = Some(me);
    let mut flaps = Vec::new();
    for t in 1..=20 {
        all.tick_me([0.5 + 0.2 * f64::from(t), 64.0, 0.5], 0.0, 0.0, true, false);
        flaps.push(all.me.as_ref().unwrap().cape_angles(1.0, 0.0).0);
    }
    let (lo, hi) = flaps.iter().fold((0.0f32, 0.0f32), |(l, h), &f| (l.min(f), h.max(f)));
    assert!(lo < -1.0 && hi > 1.0, "{flaps:?}");
    // Riding: carried, it does not walk.
    let walked = all.me.as_ref().unwrap().walked.1;
    all.me.as_mut().unwrap().vehicle = Some(9);
    all.tick_me([9.0, 64.0, 0.5], 0.0, 0.0, true, false);
    assert_eq!(all.me.as_ref().unwrap().walked.1, walked);
    // Teleported a million blocks away: not a step, the next one counts as usual.
    all.me.as_mut().unwrap().vehicle = None;
    all.tick_me([1.0e6, 64.0, 0.5], 0.0, 0.0, true, false);
    assert_eq!(all.me.as_ref().unwrap().walked.1, walked);
    all.tick_me([1.0e6 + 0.5, 64.0, 0.5], 0.0, 0.0, true, false);
    assert!((all.me.as_ref().unwrap().walked.1 - walked - 0.3).abs() < 1e-5);
}

/// The local player walks again once given health back, but stays down and red until it respawns.
#[test]
fn local_player_walks_again_after_its_death() {
    let mut all = world(&["player"]);
    let me = all.map.remove(&1).unwrap();
    all.local = 1;
    all.me = Some(me);
    all.tick_me([1.0, 64.0, 0.5], 0.0, 0.0, true, true);
    all.tick_me([1.5, 64.0, 0.5], 0.0, 0.0, true, true);
    let me = all.me.as_ref().unwrap();
    assert!(me.dying() && red_overlay(me) && me.walk_speed == 0.0);
    all.tick_me([2.0, 64.0, 0.5], 0.0, 0.0, true, false);
    let me = all.me.as_ref().unwrap();
    assert!(!me.dying() && red_overlay(me) && me.walk_speed > 0.0);
    let count = me.death_time;
    all.tick_me([2.5, 64.0, 0.5], 0.0, 0.0, true, false);
    assert_eq!(all.me.as_ref().unwrap().death_time, count);
    // Respawned: a new player, upright.
    all.respawn_me(false, [2.5, 64.0, 0.5], 0.0);
    all.tick_me([3.0, 64.0, 0.5], 0.0, 0.0, true, false);
    let me = all.me.as_ref().unwrap();
    assert!(!me.dying() && !red_overlay(me) && me.walk_speed > 0.0);
}

/// Yaw left between the gaze and the body of `kind` after each of `ticks` ticks spent using `stack`
/// with the hand `hand`, standing still, the gaze turned aside by 100° on every tick.
fn lag_in_use(data: &rc_data::VersionData, kind: &str, hand: usize, stack: &ItemStack, ticks: usize) -> Vec<f32> {
    let mut all = world(&[kind]);
    let e = all.map.get_mut(&1).unwrap();
    e.equipment[hand] = Some(stack.clone());
    e.meta.insert(8, Meta::Byte(if hand == 0 { 1 } else { 3 }));
    let lag = |all: &mut Entities| {
        let e = all.map.get_mut(&1).unwrap();
        (e.yaw, e.body) = (100.0, 0.0);
        water_track(all, data, &data.entity_dims, &|_, _, _| 0);
        all.tick();
        let e = &all.map[&1];
        e.yaw - e.body
    };
    (0..ticks).map(|_| lag(&mut all)).collect()
}

/// A player keeps its body within 15° of its gaze while it blocks, 50° otherwise and until the
/// item has been up for its delay. Before: 50° behind a shield too.
#[test]
fn body_follows_closer_behind_a_shield() {
    let Some(data) = rc_testdata::version_data() else { return };
    let items = &data.registry("minecraft:item").expect("item registry").entries;
    let item = |name: &str| items.iter().position(|n| n == name).expect("item") as i32;
    let plain = |name: &str| ItemStack { item: item(name), count: 1, added: vec![], removed: vec![] };
    let component = crate::stack::component_type_id(&data, "minecraft:blocks_attacks").expect("component");
    let delayed = |name: &str, seconds: f32| {
        // Delay, then what the angle does not read.
        let bytes = [&seconds.to_be_bytes()[..], &[0; 21]].concat();
        ItemStack { added: vec![(component, bytes.into_boxed_slice())], ..plain(name) }
    };
    let shield = plain("minecraft:shield");
    // The delay of the shield: a quarter of a second, the fifth tick is the first to block.
    let raised = [50.0, 50.0, 50.0, 50.0, 15.0, 15.0];
    assert_eq!(lag_in_use(&data, "player", 0, &shield, 6), raised);
    assert_eq!(lag_in_use(&data, "player", 1, &shield, 6), raised);
    // Any item, by its component and its own delay.
    assert_eq!(lag_in_use(&data, "player", 0, &delayed("minecraft:stick", 0.1), 3), [50.0, 15.0, 15.0]);
    assert_eq!(lag_in_use(&data, "player", 0, &delayed("minecraft:shield", 0.0), 1), [15.0]);
    let disarmed = ItemStack { removed: vec![component], ..shield.clone() };
    assert_eq!(lag_in_use(&data, "player", 0, &disarmed, 6), [50.0; 6]);
    assert_eq!(lag_in_use(&data, "player", 0, &plain("minecraft:bow"), 6), [50.0; 6]);
    // Not a mannequin.
    assert_eq!(lag_in_use(&data, "mannequin", 0, &shield, 6), [50.0; 6]);
    // Shield lowered: back to 50° at once.
    let mut all = world(&["player"]);
    all.map.get_mut(&1).unwrap().blocking = true;
    water_track(&mut all, &data, &data.entity_dims, &|_, _, _| 0);
    assert!(!all.map[&1].blocking);
}

/// Seat of the local player: its body at the end of the tick is the one the seat gives.
#[test]
fn seat_turns_the_body_of_the_local_player() {
    let mut all = world(&["player"]);
    let me = all.map.remove(&1).unwrap();
    all.local = 1;
    all.me = Some(me);
    all.my_seat_body = Some(70.0);
    all.tick_me([0.5, 64.0, 0.5], 10.0, 0.0, false, false);
    assert_eq!(all.me.as_ref().unwrap().body, 70.0);
}

/// Entity of the kit with the real number of its kind: the layers of a kind are kept by that number.
fn entity(k: &Kit, kind: &str, id: i32, edit: impl FnOnce(&mut Entity)) -> Entity {
    let full = format!("minecraft:{kind}");
    let mut e = Kit::entity(kind, id, edit);
    let names = &k.r.source.registry("minecraft:entity_type").expect("type registry").entries;
    e.kind_id = names.iter().position(|n| *n == full).expect("kind") as i32;
    e
}

fn stack(k: &Kit, name: &str, added: Vec<(&str, Vec<u8>)>) -> Option<ItemStack> {
    let added = added.into_iter().map(|(n, b)| (k.r.ids.of(n).expect("component"), b.into_boxed_slice())).collect();
    Some(ItemStack { item: k.item(name), count: 1, added, removed: vec![] })
}

/// Part matrices placed for the single entity `e`.
fn placed(k: &mut Kit, e: &Entity) -> Vec<Vec<u32>> {
    k.draw(e);
    k.r.mats.iter().map(mat_bits).collect()
}

/// End to end, through the real engine: the drawn pose of each case differs from the one it had
/// before, or no longer differs where the game shows none.
#[test]
fn drawn_poses() {
    let Some(mut k) = kit() else { return };
    dead_and_mounted(&mut k);
    arm_poses(&mut k);
    held_and_worn(&mut k);
    antenna_block_state(&mut k);
    invisible_sulfur_cube(&mut k);
    dragon_beam_without_its_crystal(&mut k);
}

fn dead_and_mounted(k: &mut Kit) {
    let stride = |e: &mut Entity| (e.walk_pos, e.walk_speed, e.walk_speed_o) = (2.0, 1.0, 1.0);
    let dead = |e: &mut Entity| {
        e.meta.insert(9, Meta::Float(0.0));
        e.death_time = 1;
    };
    let corpse = entity(k, "zombie", 7, dead);
    let thrown = entity(k, "zombie", 7, |e| {
        dead(e);
        stride(e);
    });
    let walker = entity(k, "zombie", 7, stride);
    let still = placed(k, &corpse);
    assert_eq!(placed(k, &thrown), still, "the dead do not walk");
    assert_ne!(placed(k, &walker), still, "the living do");

    // Rider: its body follows the mount, the ears of the head it wears follow the mount's steps.
    let rider = |body: f32, steps: f32| {
        let head = stack(k, "minecraft:piglin_head", vec![]);
        entity(k, "zombie", 7, |e| {
            e.vehicle = Some(3);
            e.equipment[5] = head;
            e.mount = Some(MountView { body_o: body, body, walk_pos: steps, walk_speed: 0.0, baby: false });
        })
    };
    let [ahead, aside, walking] = [rider(0.0, 0.0), rider(20.0, 0.0), rider(0.0, 2.0)];
    let ahead = placed(k, &ahead);
    assert_ne!(placed(k, &aside), ahead, "body of the mount");
    assert_ne!(placed(k, &walking), ahead, "ears of the worn head");
}

fn arm_poses(k: &mut Kit) {
    // Piglins raise a spear like the other humanoid mobs.
    for kind in ["piglin", "piglin_brute"] {
        assert!(KindInfo::of(kind).has(K_SPEAR_MOB), "{kind}");
    }
    let spear = stack(k, "minecraft:iron_spear", vec![]);
    let piglin = entity(k, "piglin", 7, |e| e.equipment[0] = spear.clone());
    assert_eq!(k.r.mob_spear_poses(&piglin), [arm::SPEAR, arm::EMPTY]);

    // A stick a data pack made edible with another animation: 1.6 s, then the animation.
    let using = |item: Option<ItemStack>| {
        entity(k, "player", 7, |e| {
            e.meta.insert(8, Meta::Byte(1));
            e.equipment[0] = item;
            crate::entity_fx::learn_use(e, 32);
        })
    };
    for (animation, pose) in [
        (1, arm::ITEM),
        (3, arm::BLOCK),
        (4, arm::BOW),
        (5, arm::TRIDENT),
        (6, arm::CHARGE),
        (7, arm::SPYGLASS),
        (8, arm::HORN),
        (9, arm::BRUSH),
        (10, arm::ITEM),
        (11, arm::SPEAR),
    ] {
        let mut b = 1.6f32.to_be_bytes().to_vec();
        b.push(animation);
        let e = using(stack(k, "minecraft:stick", vec![("minecraft:consumable", b)]));
        assert_eq!(k.r.player_arm_poses(&e, false).0[0], pose, "animation {animation}");
    }
    for (item, pose) in [
        ("shield", arm::BLOCK),
        ("bow", arm::BOW),
        ("crossbow", arm::CHARGE),
        ("spyglass", arm::SPYGLASS),
        ("goat_horn", arm::HORN),
        ("brush", arm::BRUSH),
        ("apple", arm::ITEM),
    ] {
        let e = using(stack(k, &format!("minecraft:{item}"), vec![]));
        assert_eq!(k.r.player_arm_poses(&e, false).0[0], pose, "{item}");
    }

    // Charged crossbow (one arrow): lowered from the first instant of a swing, before it moves.
    let arrow = k.item("minecraft:arrow") as u32;
    let mut charged = vec![1u8];
    rc_proto::varint::write_varint(&mut charged, arrow as i32);
    charged.extend([1, 0, 0]);
    let crossbow = stack(k, "minecraft:crossbow", vec![("minecraft:charged_projectiles", charged)]);
    let shooter = |swing| {
        entity(k, "player", 7, |e| {
            e.equipment[0] = crossbow.clone();
            e.swing = swing;
        })
    };
    let (aiming, swinging) = (shooter(None), shooter(Some((0, 1, 6, 0))));
    assert_eq!(k.r.player_arm_poses(&aiming, false).0[0], arm::HOLD);
    assert_ne!(placed(k, &swinging), placed(k, &aiming), "first instant of the swing");
}

/// A spear in use jumps back in the hand for 10 ticks after each hit.
fn held_and_worn(k: &mut Kit) {
    let spear = stack(k, "minecraft:iron_spear", vec![]);
    let charging = entity(k, "player", 7, |e| {
        e.meta.insert(8, Meta::Byte(1));
        e.equipment[0] = spear;
        for _ in 0..30 {
            e.age += 1;
            tick_pose(e);
        }
    });
    k.r.world = crate::stack::HudEnv { game_time: 500, ..crate::stack::HudEnv::empty() };
    let calm = placed(k, &charging);
    for (hit, moved) in [(498, true), (400, false)] {
        k.r.kinetic_hits.insert(7, hit);
        assert_eq!(placed(k, &charging) != calm, moved, "hit at {hit}");
    }
    k.r.kinetic_hits.clear();
}

/// Block on the antenna: in the state its stack gives.
fn antenna_block_state(k: &mut Kit) {
    let mut open = vec![1u8, 13];
    open.extend(b"flower_amount");
    open.extend([1, b'4']);
    let bare = stack(k, "minecraft:pink_petals", vec![]);
    let four = stack(k, "minecraft:pink_petals", vec![("minecraft:block_state", open)]);
    k.r.antenna_blocks.clear();
    for s in [&bare, &four] {
        let golem = entity(k, "copper_golem", 7, |e| e.equipment[7] = s.clone());
        k.draw(&golem);
    }
    let amounts: std::collections::BTreeSet<String> =
        k.r.antenna_blocks
            .values()
            .flatten()
            .flat_map(|&s| k.r.source.state_properties(s))
            .filter(|p| p.0 == "flower_amount")
            .map(|p| p.1.to_owned())
            .collect();
    assert_eq!(amounts.into_iter().collect::<Vec<_>>(), ["1", "4"]);
}

/// Invisible sulfur cube seen by its team: the ghost is the shell, the interior is hidden.
fn invisible_sulfur_cube(k: &mut Kit) {
    let shape = |list: Vec<super::tests_g2f03::Drawn>| list.iter().map(|d| (d.0, d.1)).collect::<Vec<_>>();
    let cube = entity(k, "sulfur_cube", 7, |_| {});
    let whole = shape(k.draw(&cube).0);
    assert_eq!(whole.len(), 2, "interior and shell: {whole:?}");
    let shell = {
        let li = k.r.layer_index["minecraft:sulfur_cube#main"];
        (k.r.layers[li].first, k.r.layers[li].count)
    };
    assert!(whole.contains(&shell), "{whole:?} {shell:?}");
    let ghost = entity(k, "sulfur_cube", 7, |e| {
        e.meta.insert(0, Meta::Byte(0x20));
    });
    assert!(k.draw(&ghost).0.is_empty(), "nothing for the others");
    k.r.ghosts.insert(ghost.uuid);
    assert_eq!(shape(k.draw(&ghost).0), [shell]);
    k.r.ghosts.clear();
}

/// From 200 blocks the crystal is too far to be drawn, the dragon and its beam are not.
fn dragon_beam_without_its_crystal(k: &mut Kit) {
    let mut dragon = entity(k, "ender_dragon", 7, |_| {});
    let crystal = entity(k, "end_crystal", 8, |e| e.pos[0] += 10.0);
    let beam = |k: &mut Kit, dragon: &Entity, distance: f64| {
        let state = |_: i32, _: i32, _: i32| 0u32;
        let bright = |_: i32, _: i32, _: i32| 15i32;
        let tints = |_: i32, _: i32, _: i32| [0xff_ffff; 4];
        let world =
            ShadowWorld { state: &state, brightness: &bright, ambient: 0.0, biome_tints: &tints, piglins_zombify: &|_| true };
        k.r.prepare(
            [dragon, &crystal].into_iter(),
            0.0,
            [0, 0],
            [0.5, 65.0, 0.5 + distance],
            &|_, _, _| (15, 15),
            &crate::render::FrameVisibility::everything(),
            None,
            &world,
        );
        (k.r.drawn, k.r.free_verts[FREE_BEAM].len())
    };
    assert_eq!(beam(k, &dragon, 200.0), (1, 0), "no crystal chosen");
    dragon::set_crystal(&mut dragon, 8);
    let (drawn, near) = beam(k, &dragon, 20.0);
    assert!(drawn == 2 && near > 0);
    assert_eq!(beam(k, &dragon, 200.0), (1, near));
}
