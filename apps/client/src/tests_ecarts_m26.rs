//! Minecarts of a world with the improved minecarts experiment, seen by the client: the way they
//! follow between two ticks, what rides them, the camera, the view that turns with them, their
//! sounds. Without a world nor a window.

use glam::{Mat4, Vec3};
use rc_client::EntityEvent;
use rc_client::misc::MinecartStep;
use rc_proto_v777::entity::AddEntity;

use crate::entities::{Entities, Interp};
use crate::entity_render::improved_minecart_pose;
use crate::misc::Cart;

const CART: i32 = 7;
const PIG: i32 = 8;

/// A plain minecart at the origin with a pig aboard, `improved`: in a world with the experiment.
fn cart_and_pig(improved: bool) -> Entities {
    let type_names = vec!["minecraft:minecart".into(), "minecraft:pig".into()];
    let mut all = Entities { type_names, improved_minecarts: improved, ..Default::default() };
    for (id, kind) in [(CART, 0), (PIG, 1)] {
        all.apply(EntityEvent::Add(Box::new(AddEntity {
            id,
            uuid: id as u128,
            kind,
            pos: [0.0; 3],
            velocity: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
        })));
    }
    all.apply(EntityEvent::Passengers { vehicle: CART, passengers: vec![PIG] });
    all
}

fn step(pos: [f64; 3], yaw: f32, weight: f32) -> MinecartStep {
    MinecartStep { pos, vel: [0.1, 0.0, 0.0], yaw, pitch: 0.0, weight }
}

/// The way: 0.6 along x, then a corner of 0.4 long, then 2 along z, in 3 ticks of a block each.
fn corner(all: &mut Entities) {
    let way = all.map.get_mut(&CART).and_then(|e| e.way.as_mut()).expect("improved");
    way.receive(vec![
        step([0.6, 0.0, 0.0], 0.0, 0.6),
        step([0.8, 0.0, 0.2], 90.0, 0.4),
        step([0.8, 0.0, 2.2], 90.0, 2.0),
    ]);
}

/// Within a tick, the cart is drawn on its rails, not on the straight line between its two ticks: its
/// steps follow one another by their weights. What rides it moves with it.
#[test]
fn minecart_steps_place_the_cart_between_ticks() {
    let mut all = cart_and_pig(true);
    corner(&mut all);
    all.tick();
    let cart = &all.map[&CART];
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1.0e-6);
    assert!(near(cart.pos, [0.8, 0.0, 0.2]), "a tick of way, the first two steps: {:?}", cart.pos);
    for (pt, want, yaw) in [(0.3, [0.3, 0.0, 0.0], 0.0), (0.6, [0.6, 0.0, 0.0], 0.0), (0.8, [0.7, 0.0, 0.1], 45.0)] {
        let s = cart.way.as_ref().unwrap().at(pt).expect("on its way");
        assert!(near(s.pos, want) && (s.yaw - yaw).abs() < 1.0e-3, "{pt}: {:?}, yaw {}", s.pos, s.yaw);
        let offset = all.way_offset(cart, pt).expect("offset");
        let line = cart.render_pos(pt);
        assert!(near(std::array::from_fn(|i| line[i] + offset[i]), want), "drawn at {pt}");
        assert_eq!(all.way_offset(&all.map[&PIG], pt), Some(offset), "the pig at {pt}");
        let seat = cart.pos.map(|v| v + 0.25);
        let feet = all.feet_on_the_way(Some(CART), seat, pt).expect("camera");
        assert!(near(feet, want.map(|v| v + 0.25)), "camera at {pt}: {feet:?}");
    }
    // The three ticks over, it stands: nothing is offset any more.
    (0..3).for_each(|_| all.tick());
    let cart = &all.map[&CART];
    assert_eq!(cart.pos, [0.8, 0.0, 2.2]);
    assert!(all.way_offset(cart, 0.5).is_none() && all.feet_on_the_way(Some(CART), [0.0; 3], 0.5).is_none());
}

/// A usual world: minecarts interpolated over 3 ticks, no way. An improved one is placed at once.
#[test]
fn only_the_experiment_gives_minecarts_a_way() {
    let usual = cart_and_pig(false);
    assert!(usual.map[&CART].way.is_none() && usual.map[&CART].interp == Interp::Linear(3));
    assert!(usual.way_offset(&usual.map[&CART], 0.5).is_none());
    let improved = cart_and_pig(true);
    assert!(improved.map[&CART].way.is_some() && improved.map[&CART].interp == Interp::None);
    assert!(improved.map[&PIG].way.is_none());
}

/// The view of the rider makes up for half of the turn left at every tick, by the short way, from what
/// the cart had turned when it was boarded.
#[test]
fn the_view_of_a_rider_follows_half_of_the_turn_left() {
    let mut way = Cart::default();
    way.turns(90.0);
    assert_eq!([way.turn_rider(), way.turn_rider()], [45.0, 22.5]);
    let mut way = Cart::default();
    way.turns(350.0);
    way.boarded();
    assert_eq!(way.turn_rider(), 0.0, "turned before it was boarded");
    way.turns(20.0);
    assert_eq!(way.turn_rider(), 10.0, "350 to 10 degrees by the short way");
}

/// A cart that turns while it moves hands its turn over; one turned on the spot does not.
#[test]
fn a_cart_counts_the_turns_made_on_the_move() {
    let mut all = cart_and_pig(true);
    corner(&mut all);
    all.tick();
    let turn = |all: &mut Entities| all.map.get_mut(&CART).and_then(|e| e.way.as_mut()).unwrap().turn_rider();
    assert_eq!(turn(&mut all), 45.0, "half of the corner");
    let mut all = cart_and_pig(true);
    all.map.get_mut(&CART).and_then(|e| e.way.as_mut()).unwrap().receive(vec![step([0.0; 3], 90.0, 1.0)]);
    (0..3).for_each(|_| all.tick());
    assert_eq!(all.map[&CART].yaw, 90.0);
    assert_eq!(turn(&mut all), 0.0, "on the spot");
}

/// Drawing: turned by the yaw itself (not a half turn less), then raised along the tilted axis.
#[test]
fn an_improved_cart_is_raised_along_its_tilt() {
    let near = |m: Mat4, p: Vec3, want: Vec3| {
        let got = m.transform_point3(p);
        assert!((got - want).length() < 1.0e-5, "{got} instead of {want}");
    };
    near(improved_minecart_pose(90.0, 0.0), Vec3::X, Vec3::new(0.0, 0.375, -1.0));
    let k = 0.375 * std::f32::consts::FRAC_1_SQRT_2;
    near(improved_minecart_pose(0.0, -45.0), Vec3::ZERO, Vec3::new(-k, k, 0.0));
}

/// Off the rails it makes no rolling sound; on one, or just above it on a slope, it does.
#[test]
fn improved_carts_are_silent_off_the_rails() {
    let data = rc_testdata::version_data().expect("26.3 version data missing");
    let rail = data.block_named("minecraft:powered_rail").expect("powered rail").default_state;
    let silent = |improved: bool, y: f64, at: i32| {
        let mut all = cart_and_pig(improved);
        let e = all.map.get_mut(&CART).unwrap();
        e.pos = [0.5, y, 0.5];
        crate::entity_loops::silent_off_rails(e, &data, |x, y, z| if [x, y, z] == [0, at, 0] { rail } else { 0 })
    };
    assert!(silent(true, 10.1, 5), "no rail");
    assert!(!silent(true, 10.1, 10), "on its rail");
    assert!(!silent(true, 10.05, 9), "the rail below");
    assert!(!silent(false, 10.1, 5), "the usual minecart rolls everywhere");
}
