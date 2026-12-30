//! Minecarts of a world with the improved minecarts experiment: speed rule, rails followed within a
//! tick, dips, contacts, placement and the steps sent to the clients. A world without it keeps the
//! old behaviour. Fresh flat world (top of the ground at y = -60): 26.3 data and client jar required.

use std::path::PathBuf;
use std::sync::Arc;

use rc_client::misc::{MinecartStep, Misc};
use rc_client::{EntityEvent, Event};

use crate::blocks::Dir;
use crate::blocks::probe::Probe;
use crate::minecart::Cart;
use crate::newworld::{NewWorld, Preset, create_world};
use crate::player::Stack;
use crate::tests_g3f13::{finish, reopen};

/// Fingerprint of [`old_course`] taken on the code before the improved behaviour.
const OLD_COURSE: u64 = 3_060_639_798_439_465_452;

/// Fresh flat world, `improved`: with the experiment. The host is far from the tracks.
fn world(tag: &str, improved: bool) -> (Probe, PathBuf) {
    let data = Arc::new(rc_testdata::version_data().expect("version data missing"));
    assert!(crate::registries::client_jar(&data).is_some(), "client jar missing");
    let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-m26-{tag}-{}", std::process::id())));
    let mut w = NewWorld::new(tag);
    w.seed = 1;
    w.preset = Preset::Flat;
    create_world(&dir, &data, &w).expect("world creation");
    if improved {
        let packs = ["vanilla".to_owned(), "minecart_improvements".to_owned()];
        let features = ["minecraft:vanilla".to_owned(), "minecraft:minecart_improvements".to_owned()];
        crate::storage::set_data_config(&dir, &packs, &[], &features).expect("data packs");
    }
    let mut p = reopen(&dir, data);
    assert_eq!(p.s.minecart_improvements, improved);
    p.s.pos = [40.5, -60.0, 24.5];
    (p, dir)
}

fn cmd(p: &mut Probe, text: &str) {
    let src = p.s.server_source();
    assert!(p.s.perform(src, text).0, "command refused: {text}");
}

fn ticks(p: &mut Probe, n: i32) {
    for _ in 0..n {
        p.s.game_tick();
        p.s.tick += 1;
    }
}

fn vehicle(p: &mut Probe, what: &str) -> i32 {
    cmd(p, &format!("summon {what}"));
    p.s.carts.list.iter().flatten().last().map(|c| c.id).expect("vehicle summoned")
}

fn cart(p: &Probe, id: i32) -> &Cart {
    p.s.cart_ref(id).expect("vehicle")
}

/// The client of the host, near the start of the tracks, has their chunks: it is told what moves.
fn client_near(p: &mut Probe) {
    p.s.pos = [20.5, -60.0, 8.5];
    p.s.sent.extend((-2..=6).flat_map(|x| (-2..=2).map(move |z| (x, z))));
}

/// One tick of cart `id` alone; how far it went along x.
fn tick_cart(p: &mut Probe, id: i32) -> f64 {
    let before = cart(p, id).pos[0];
    p.s.minecarts_tick();
    cart(p, id).pos[0] - before
}

/// Steps sent for vehicle `id`, and the number of ordinary movement or velocity packets.
fn sent(p: &Probe, id: i32) -> (Vec<Vec<MinecartStep>>, usize) {
    let (mut lists, mut ordinary) = (Vec::new(), 0);
    for e in p.take_events() {
        match e {
            Event::Misc(Misc::MinecartSteps { id: of, steps }) if of == id => lists.push(steps),
            Event::Entity(EntityEvent::Move(m)) if m.id == id => ordinary += 1,
            Event::Entity(EntityEvent::Sync(s)) if s.id == id => ordinary += 1,
            Event::Entity(EntityEvent::Motion { id: of, .. }) if of == id => ordinary += 1,
            _ => {}
        }
    }
    (lists, ordinary)
}

/// A straight line of powered rails, lit from below, from x = `a` to `b`.
fn lit_line(p: &mut Probe, a: i32, b: i32) {
    cmd(p, &format!("fill {a} -61 0 {b} -61 0 redstone_block"));
    cmd(p, &format!("fill {a} -60 0 {b} -60 0 powered_rail[shape=east_west,powered=true]"));
}

/// The rule sets the speed: at 20 blocks a second, a cart on powered rails goes a block a tick and
/// more. Before: 0.4 at most.
#[test]
fn improved_cart_outruns_eight_blocks() {
    let (mut p, dir) = world("speed", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 20");
    lit_line(&mut p, 0, 80);
    let id = vehicle(&mut p, "minecart 1.5 -60 0.5 {Motion:[0.5d,0d,0d]}");
    let gone: Vec<f64> = (0..40).map(|_| tick_cart(&mut p, id)).collect();
    // The limit, then one push of the powered rails a tick.
    let last = gone[39];
    assert!((last - 1.06).abs() < 1.0e-9, "blocks a tick: {last}");
    assert!(gone.windows(2).all(|w| w[1] >= w[0] - 1.0e-9), "speeds up: {gone:?}");
    let c = cart(&p, id);
    assert!(c.on_rails && (c.pos[1] + 59.9).abs() < 1.0e-9, "on the rail: {:?}", c.pos);
    assert_eq!(c.known_movement(true), c.vel);
    finish(p, dir);
}

/// Without the experiment, nothing of it: 0.4 a tick, ordinary movement packets.
#[test]
fn old_cart_is_unchanged_without_the_flag() {
    let (mut p, dir) = world("old", false);
    lit_line(&mut p, 0, 60);
    let id = vehicle(&mut p, "minecart 1.5 -60 0.5 {Motion:[0.5d,0d,0d]}");
    client_near(&mut p);
    p.take_events();
    let mut far = 0.0f64;
    for _ in 0..40 {
        let from = cart(&p, id).pos[0];
        ticks(&mut p, 1);
        far = far.max(cart(&p, id).pos[0] - from);
    }
    assert!((far - 0.4).abs() < 1.0e-9, "blocks a tick: {far}");
    let (lists, ordinary) = sent(&p, id);
    assert!(lists.is_empty() && ordinary > 5, "{} lists, {ordinary} ordinary", lists.len());
    assert!((cart(&p, id).pos[1] + 59.9375).abs() < 1.0e-9, "height {}", cart(&p, id).pos[1]);
    finish(p, dir);
}

/// A course of the old behaviour: slopes, corners, powered, unpowered and detector rails, a block at
/// its end, a mob taken aboard and pushes between carts; the bits of every place, speed and yaw.
fn old_course(p: &mut Probe) -> u64 {
    lit_line(p, 0, 6);
    cmd(p, "setblock 7 -60 0 detector_rail[shape=east_west]");
    cmd(p, "setblock 8 -60 0 rail[shape=ascending_east]");
    cmd(p, "fill 9 -60 0 12 -60 0 stone");
    cmd(p, "fill 9 -59 0 11 -59 0 rail[shape=east_west]");
    cmd(p, "setblock 12 -59 0 rail[shape=south_west]");
    cmd(p, "fill 12 -60 1 12 -60 9 stone");
    cmd(p, "fill 12 -59 1 12 -59 8 rail[shape=north_south]");
    cmd(p, "setblock 12 -59 4 powered_rail[shape=north_south,powered=false]");
    cmd(p, "setblock 12 -59 9 stone");
    cmd(p, "summon pig 5.5 -60 0.5 {NoAI:1b,NoGravity:1b}");
    let mut carts = vec![
        vehicle(p, "minecart 1.5 -60 0.5 {Motion:[0.3d,0d,0d]}"),
        vehicle(p, "chest_minecart 10.5 -59 0.5"),
        vehicle(p, "furnace_minecart 12.5 -59 6.5 {PushX:0d,PushZ:-0.2d,Fuel:200s}"),
        // Off the rails.
        vehicle(p, "minecart 2.5 -58 6.5 {Motion:[0.6d,0d,0.1d]}"),
    ];
    let mut bits = 0xcbf2_9ce4_8422_2325u64;
    for _ in 0..300 {
        p.s.minecarts_tick();
        carts.retain(|&id| p.s.cart_ref(id).is_some());
        for &id in &carts {
            let c = cart(p, id);
            let values = c.pos.iter().chain(&c.vel).copied().chain([f64::from(c.yaw), f64::from(c.pitch)]);
            for v in values {
                bits = (bits ^ v.to_bits()).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    assert_eq!(carts.len(), 4);
    bits
}

/// Without the experiment, minecarts move to the bit as they did before it was written.
#[test]
fn old_carts_keep_their_course_to_the_bit() {
    let (mut p, dir) = world("old-course", false);
    assert_eq!(old_course(&mut p), OLD_COURSE);
    finish(p, dir);
}

/// The clients get the way rail by rail, in one packet every three ticks, and no other movement
/// packet; a cart placed at rest says nothing more, except once every 60 ticks.
#[test]
fn improved_cart_sends_steps() {
    let (mut p, dir) = world("steps", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 40");
    lit_line(&mut p, 0, 60);
    client_near(&mut p);
    let id = vehicle(&mut p, "minecart 1.5 -60 0.5 {Motion:[1.5d,0d,0d]}");
    ticks(&mut p, 1);
    p.take_events();
    ticks(&mut p, 12);
    let (lists, ordinary) = sent(&p, id);
    assert_eq!((lists.len(), ordinary), (4, 0), "{lists:?}");
    for list in &lists {
        assert!(list.len() > 4, "several rails a tick: {list:?}");
        assert!(list.iter().all(|s| s.weight > 0.0 && s.weight <= 2.0));
        assert!(list.windows(2).all(|w| w[1].pos[0] > w[0].pos[0]), "in the order of the way: {list:?}");
        // The weights are the distances.
        let way: f64 = list.windows(2).map(|w| w[1].pos[0] - w[0].pos[0]).sum();
        let weights: f64 = list[1..].iter().map(|s| f64::from(s.weight)).sum();
        assert!((way - weights).abs() < 1.0e-4, "{way} / {weights}");
    }
    assert!(lists[3].last().unwrap().pos[0] <= cart(&p, id).pos[0]);
    cmd(&mut p, "setblock 20 -60 4 rail[shape=east_west]");
    let id = vehicle(&mut p, "minecart 20.5 -60 4.5");
    ticks(&mut p, 6);
    p.take_events();
    ticks(&mut p, 60);
    let (lists, ordinary) = sent(&p, id);
    assert_eq!((lists.len(), ordinary), (1, 0), "at rest: {lists:?}");
    assert_eq!(lists[0].len(), 1);
    assert_eq!((lists[0][0].pos, lists[0][0].weight), (cart(&p, id).pos, 1.0));
    finish(p, dir);
}

/// A corner costs nothing: the cart takes it within its tick, distance kept. Each of its rails gives
/// a step, turned along the way.
#[test]
fn improved_cart_takes_a_corner_within_a_tick() {
    let (mut p, dir) = world("corner", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 100");
    cmd(&mut p, "fill 0 -60 0 3 -60 0 rail[shape=east_west]");
    cmd(&mut p, "setblock 4 -60 0 rail[shape=south_west]");
    cmd(&mut p, "fill 4 -60 1 4 -60 20 rail[shape=north_south]");
    let id = vehicle(&mut p, "minecart 0.5 -60 0.5 {Motion:[4d,0d,0d]}");
    p.s.minecarts_tick();
    let c = cart(&p, id);
    // 4 × 0.975 in all: 3.5 to the corner, the rest on its diagonal.
    assert!(c.pos[0] > 4.0 && c.pos[0] < 4.5 && c.pos[2] > 0.5 && c.pos[2] < 1.0, "in the corner: {:?}", c.pos);
    p.s.minecarts_tick();
    let c = cart(&p, id);
    assert!((c.pos[0] - 4.5).abs() < 1.0e-9 && c.pos[2] > 3.0, "past it, along z: {:?}", c.pos);
    assert!((c.vel[2] - 4.0 * 0.975 * 0.975).abs() < 1.0e-6 && c.vel[0].abs() < 1.0e-6, "speed kept: {:?}", c.vel);
    assert!((c.yaw.rem_euclid(180.0) - 90.0).abs() < 1.0e-3, "turned along z: {}", c.yaw);
    finish(p, dir);
}

/// Rolling back and forth in the dip of two slopes, the cart comes to rest at the bottom instead of
/// trembling for ever.
#[test]
fn improved_cart_rests_in_a_dip() {
    let (mut p, dir) = world("dip", true);
    cmd(&mut p, "fill 0 -60 0 0 -59 0 stone");
    cmd(&mut p, "setblock 0 -58 0 rail[shape=east_west]");
    cmd(&mut p, "setblock 1 -60 0 stone");
    cmd(&mut p, "setblock 1 -59 0 rail[shape=ascending_west]");
    cmd(&mut p, "setblock 2 -60 0 rail[shape=ascending_west]");
    cmd(&mut p, "setblock 3 -60 0 rail[shape=ascending_east]");
    cmd(&mut p, "setblock 4 -60 0 stone");
    cmd(&mut p, "setblock 4 -59 0 rail[shape=ascending_east]");
    cmd(&mut p, "fill 5 -60 0 5 -59 0 stone");
    cmd(&mut p, "setblock 5 -58 0 rail[shape=east_west]");
    let id = vehicle(&mut p, "minecart 1.5 -59 0.5");
    let mut lowest = f64::MAX;
    for _ in 0..600 {
        p.s.minecarts_tick();
        lowest = lowest.min(cart(&p, id).pos[1]);
    }
    let c = cart(&p, id);
    assert!(lowest < -59.7, "rolled down: {lowest}");
    // Like the game, it still goes from one side of the edge of the two rails to the other.
    assert!((c.pos[0] - 3.0).abs() < 2.0e-5 && c.pos[1] < -59.89, "at the bottom: {:?}", c.pos);
    assert_eq!(c.vel, [0.0; 3], "at rest");
    finish(p, dir);
}

/// The rail laid on a block that a slope leans on: the cart climbs through it without a stop, tilted
/// along the way.
#[test]
fn improved_cart_climbs_past_the_block_of_the_slope() {
    let (mut p, dir) = world("climb", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 40");
    cmd(&mut p, "fill 0 -60 0 2 -60 0 rail[shape=east_west]");
    cmd(&mut p, "setblock 3 -60 0 rail[shape=ascending_east]");
    cmd(&mut p, "fill 4 -60 0 20 -60 0 stone");
    cmd(&mut p, "fill 4 -59 0 20 -59 0 rail[shape=east_west]");
    let id = vehicle(&mut p, "minecart 0.5 -60 0.5 {Motion:[0.9d,0d,0d]}");
    let mut tilted = false;
    for _ in 0..8 {
        p.s.minecarts_tick();
        tilted |= cart(&p, id).pitch.abs() > 40.0;
    }
    let c = cart(&p, id);
    assert!(tilted, "never tilted");
    assert!(c.pos[0] > 5.0 && (c.pos[1] + 58.9).abs() < 1.0e-6, "on the upper track: {:?}", c.pos);
    assert!(c.vel[0] > 0.5, "speed {:?}", c.vel);
    finish(p, dir);
}

/// A slow cart (0.05 a tick) takes the mob it touches aboard, and goes on: the old one needed 0.1.
#[test]
fn improved_cart_picks_a_mob_up_at_any_speed() {
    for improved in [true, false] {
        let (mut p, dir) = world(if improved { "mob" } else { "mob-old" }, improved);
        cmd(&mut p, "fill 0 -60 0 9 -60 0 rail[shape=east_west]");
        cmd(&mut p, "summon pig 2.2 -60 0.5 {NoAI:1b,NoGravity:1b}");
        let id = vehicle(&mut p, "minecart 1.05 -60 0.5 {Motion:[0.05d,0d,0d]}");
        for _ in 0..2 {
            p.s.minecarts_tick();
        }
        assert_eq!(cart(&p, id).is_vehicle(), improved, "improved: {improved}");
        if improved {
            assert!(cart(&p, id).vel[0] > 0.04, "goes on: {:?}", cart(&p, id).vel);
        }
        finish(p, dir);
    }
}

/// A cart that follows several rails within its tick stops on each and plays the blocks there: a detector
/// rail passed on the way lights up. (The blocks crossed between two stops: the cobweb test below.)
#[test]
fn improved_cart_lights_every_detector_it_crosses() {
    let (mut p, dir) = world("detector", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 100");
    cmd(&mut p, "fill 0 -60 0 20 -60 0 rail[shape=east_west]");
    cmd(&mut p, "setblock 2 -60 0 detector_rail[shape=east_west]");
    let id = vehicle(&mut p, "minecart 0.5 -60 0.5 {Motion:[5d,0d,0d]}");
    p.s.minecarts_tick();
    assert!(cart(&p, id).pos[0] > 5.0, "past it: {:?}", cart(&p, id).pos);
    assert_eq!(p.s.view().get_named(p.s.get([2, -60, 0]), "powered"), Some("true"));
    finish(p, dir);
}

/// Off the rails the tick is a single move: a cobweb crossed on the way entangles the cart, even when
/// it ends far from it.
#[test]
fn improved_cart_is_caught_by_the_cobweb_it_crosses() {
    let (mut p, dir) = world("cobweb", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 100");
    cmd(&mut p, "setblock 2 -60 0 cobweb");
    let id = vehicle(&mut p, "minecart 0.5 -60 0.5 {Motion:[5d,0d,0d]}");
    p.s.minecarts_tick();
    assert!(cart(&p, id).pos[0] > 4.0, "past it: {:?}", cart(&p, id).pos);
    assert_eq!(cart(&p, id).stuck[0], 0.25);
    finish(p, dir);
}

/// A portal crossed within the tick takes the cart, although it ends blocks away from it, with whoever
/// is aboard. At 5 blocks a tick the box where it ends never met the portal.
#[test]
fn improved_cart_is_taken_by_the_portal_it_crosses() {
    let nether = ["fill 5 -61 -1 5 -57 2 obsidian", "fill 5 -60 0 5 -58 1 nether_portal[axis=z]"];
    for (tag, portal, to) in
        [("nether", &nether[..], crate::dims::NETHER), ("end", &["setblock 5 -60 0 end_portal"], crate::dims::END)]
    {
        for player in [false, true] {
            let (mut p, dir) = world(&format!("portal-{tag}-{player}"), true);
            cmd(&mut p, "gamerule minecraft:max_minecart_speed 100");
            cmd(&mut p, "fill 0 -60 0 2 -60 0 rail[shape=east_west]");
            portal.iter().for_each(|text| cmd(&mut p, text));
            let id = vehicle(&mut p, "minecart 0.5 -60 0.5 {Motion:[5d,0d,0d]}");
            if player {
                p.s.pos = [0.5, -60.0, 1.5];
                assert!(p.s.cart_interact(id, 0) && p.s.pcart.vehicle == Some(id), "aboard");
            }
            p.s.minecarts_tick();
            let x = cart(&p, id).pos[0];
            assert!(x > 7.0, "past the portal: {x}");
            p.s.carts_portal_tick();
            if player {
                assert_eq!((p.s.dim.name.as_str(), p.s.pcart.vehicle), (to, Some(id)), "{tag}: with its player");
            }
            assert!(p.s.in_world(to, |s| s.cart_ref(id).is_some()), "{tag}: gone through");
            finish(p, dir);
        }
    }
}

/// Lava crossed within the tick destroys the cart (two passes, 4 of damage each), although it ends out of
/// it; just above its surface, in the same cell, nothing happens.
#[test]
fn improved_cart_burns_in_the_lava_it_crosses() {
    let (mut p, dir) = world("lava", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 100");
    cmd(&mut p, "setblock 3 -50 0 lava");
    for (y, burns) in [(-49.5, true), (-49.05, false)] {
        let id = vehicle(&mut p, &format!("minecart 0.5 {y:?} 0.5 {{Motion:[5d,0d,0d]}}"));
        p.s.minecarts_tick();
        assert_eq!(p.s.bname([3, -50, 0]), "minecraft:lava");
        let left = p.s.cart_ref(id).filter(|c| !c.removed);
        assert_eq!(left.is_none(), burns, "from {y}: {:?}", left.map(|c| (c.pos, c.fire, c.damage)));
        if let Some(c) = left {
            assert!(c.pos[0] > 5.0 && c.pos[1] < -49.0, "over the cell: {:?}", c.pos);
            assert_eq!((c.fire, c.damage), (0, 0.0));
        }
    }
    finish(p, dir);
}

/// Water crossed within the tick puts the cart out; the order of the way counts: a fire met after the
/// water leaves it burning.
#[test]
fn improved_cart_is_put_out_by_the_water_it_crosses() {
    let (mut p, dir) = world("water", true);
    cmd(&mut p, "gamerule minecraft:max_minecart_speed 100");
    cmd(&mut p, "fill 0 -51 0 9 -51 0 netherrack");
    let mut fire_after = |cells: [&str; 2], fire: i32| {
        for (x, block) in [2, 4].into_iter().zip(cells) {
            // Refused where the block is already that one.
            let src = p.s.server_source();
            p.s.perform(src, &format!("setblock {x} -50 0 {block}"));
        }
        let id = vehicle(&mut p, &format!("minecart 0.5 -50 0.5 {{Motion:[5d,0d,0d],Fire:{fire}s}}"));
        p.s.minecarts_tick();
        assert_eq!([2, 4].map(|x| p.s.bname([x, -50, 0]).trim_start_matches("minecraft:")), cells);
        let c = cart(&p, id);
        assert!(c.pos[0] > 5.0, "past them: {:?}", c.pos);
        c.fire
    };
    assert_eq!(fire_after(["structure_void", "structure_void"], 200), 200, "nothing on the way");
    assert_eq!(fire_after(["water", "structure_void"], 200), 0);
    assert_eq!(fire_after(["fire", "water"], 0), 0);
    assert_eq!(fire_after(["water", "fire"], 0), 160);
    finish(p, dir);
}

/// Where it stands too, and without the experiment: lava destroys the cart in the tick it touches it
/// (before: one hit, destroyed at the next), and water puts it out with the hiss of a fire.
#[test]
fn a_cart_at_rest_burns_and_goes_out_with_the_blocks_it_touches() {
    for improved in [true, false] {
        let (mut p, dir) = world(if improved { "rest" } else { "rest-old" }, improved);
        client_near(&mut p);
        cmd(&mut p, "setblock 2 -50 0 lava");
        let id = vehicle(&mut p, "minecart 2.5 -50 0.5 {NoGravity:1b}");
        p.s.minecarts_tick();
        assert!(p.s.cart_ref(id).is_none_or(|c| c.removed), "destroyed, improved: {improved}");
        cmd(&mut p, "setblock 2 -50 0 water");
        let id = vehicle(&mut p, "minecart 2.5 -50 0.5 {NoGravity:1b,Fire:200s}");
        p.take_events();
        p.s.minecarts_tick();
        assert_eq!(cart(&p, id).fire, 0, "improved: {improved}");
        let hiss = rc_packets::play::SoundRef::Id(p.s.sound_id("minecraft:entity.generic.extinguish_fire").expect("sound"));
        let heard = p.take_events().iter().filter(|e| matches!(e, Event::Sound(s) if s.sound == hiss)).count();
        assert_eq!(heard, 1, "improved: {improved}");
        finish(p, dir);
    }
}

fn stack(id: &str, count: i32) -> Stack {
    Stack { id: id.into(), count, components: None }
}

fn cart_count(p: &Probe) -> usize {
    p.s.carts.list.iter().flatten().filter(|c| !c.removed).count()
}

/// The item sets the cart on its rail at once, turned along it, and places nothing on another cart.
#[test]
fn improved_cart_is_not_placed_on_another() {
    let (mut p, dir) = world("place", true);
    cmd(&mut p, "setblock 2 -60 0 rail[shape=north_south]");
    let item = stack("minecraft:minecart", 1);
    let id = p.s.place_minecart(&item, [2, -60, 0]).expect("placed on a free rail");
    let c = cart(&p, id);
    assert_eq!(c.pos, [2.5, -60.0 + 0.1, 0.5]);
    assert_eq!(c.yaw.rem_euclid(180.0), 90.0, "along z");
    assert_eq!(p.s.place_minecart(&item, [2, -60, 0]), None, "the place is taken");
    assert_eq!(cart_count(&p), 1);
    finish(p, dir);
}

/// Right click in survival: the first cart costs an item, the second click, refused, costs nothing.
/// Without the experiment the second cart is placed on the first.
#[test]
fn a_refused_minecart_keeps_the_stack() {
    for (improved, left, carts) in [(true, 2, 1), (false, 1, 2)] {
        let (mut p, dir) = world(if improved { "stack" } else { "stack-old" }, improved);
        cmd(&mut p, "setblock 2 -60 0 rail[shape=east_west]");
        p.s.pos = [2.5, -60.0, 2.5];
        p.s.game_mode = 0;
        p.s.held = 0;
        p.s.slots[36] = Some(stack("minecraft:minecart", 3));
        for _ in 0..2 {
            p.s.use_item_on_block([2, -60, 0], Dir::Up, [0.5, 0.1, 0.5]);
        }
        assert_eq!(p.s.slots[36].as_ref().map(|s| s.count), Some(left), "improved: {improved}");
        assert_eq!(cart_count(&p), carts, "improved: {improved}");
        finish(p, dir);
    }
}

/// The cart of a dispenser is set on its rail too (it comes out past the middle of the block), but,
/// unlike the item's, it is placed even where another one stands.
#[test]
fn a_dispenser_places_an_improved_cart_on_another() {
    let (mut p, dir) = world("dispense", true);
    cmd(&mut p, "setblock 2 -60 0 rail[shape=north_south]");
    cmd(&mut p, "setblock 1 -60 0 dispenser[facing=east]");
    let rest = p.s.dispense_item([1, -60, 0], Dir::East, 0, stack("minecraft:minecart", 2));
    let rest = rest.expect("one left");
    assert_eq!((rest.count, cart_count(&p)), (1, 1));
    let c = p.s.carts.list.iter().flatten().last().expect("dispensed");
    assert!((c.pos[0] - 2.5).abs() < 1.0e-9 && (c.pos[1] + 59.9).abs() < 1.0e-9, "on the rail: {:?}", c.pos);
    assert_eq!(c.yaw.rem_euclid(180.0), 90.0, "along z");
    assert!(p.s.dispense_item([1, -60, 0], Dir::East, 0, rest).is_none(), "the last one too");
    assert_eq!(cart_count(&p), 2);
    finish(p, dir);
}

const SPEED: &str = "minecraft:max_minecart_speed";

/// The rules the server sends to the screen of the open world: how many, and the speed of the carts.
fn rules_sent(p: &mut Probe) -> (usize, Option<String>) {
    p.take_events();
    p.s.send_game_rule_values();
    let values = p.take_events().into_iter().find_map(|e| match e {
        Event::GameRuleValues(v) => Some(v),
        _ => None,
    });
    let values = values.expect("rule values");
    (values.len(), values.into_iter().find(|(k, _)| k == SPEED).map(|(_, v)| v))
}

/// The packet of the rules screen: the speed set to `value`.
fn set_speed_rule(p: &mut Probe, value: &str) {
    let mut w = Vec::new();
    rc_proto::varint::write_varint(&mut w, 1);
    let rule = p.s.data.registry_id("minecraft:game_rule", SPEED).expect("speed rule");
    rc_proto::varint::write_varint(&mut w, rule as i32);
    rc_proto::write_str(&mut w, value);
    let id = p.s.peer.ids().set_game_rule_out;
    assert!(p.s.solo_packet(id, &mut rc_proto::Reader::new(&w)));
}

/// The rules screen of an open world lists the speed rule of the experiment and sets it, within its
/// bounds.
#[test]
fn the_rules_screen_sets_the_speed_of_the_experiment() {
    let (mut p, dir) = world("rules", true);
    p.s.cmd.op = 4;
    assert_eq!(rules_sent(&mut p), (59, Some("8".to_owned())));
    set_speed_rule(&mut p, "20");
    assert_eq!(rules_sent(&mut p).1.as_deref(), Some("20"));
    assert_eq!(p.s.rule_int(SPEED, 8), 20);
    for refused in ["0", "1001", "true"] {
        set_speed_rule(&mut p, refused);
        assert_eq!(rules_sent(&mut p).1.as_deref(), Some("20"), "{refused}");
    }
    finish(p, dir);
}

/// Without the experiment, the world has no such rule: neither sent nor set by the screen.
#[test]
fn the_rules_screen_has_no_speed_rule_without_the_flag() {
    let (mut p, dir) = world("rules-old", false);
    p.s.cmd.op = 4;
    set_speed_rule(&mut p, "20");
    assert_eq!(rules_sent(&mut p), (58, None));
    assert_eq!(p.s.rule_int(SPEED, 8), 8);
    finish(p, dir);
}

/// `/gamerule` on a world that never wrote the rule: it is 8, and setting it to 8 changes nothing.
#[test]
fn the_speed_rule_is_eight_until_set() {
    let (mut p, dir) = world("rule-default", true);
    let mut run = |text: &str| {
        let src = p.s.server_source();
        p.s.perform(src, text)
    };
    assert_eq!(run("gamerule max_minecart_speed"), (true, 8));
    assert!(!run("gamerule max_minecart_speed 8").0, "already 8");
    assert_eq!(run("gamerule max_minecart_speed 9"), (true, 9));
    finish(p, dir);
}

/// Without the experiment `/gamerule` does not know the rule: refused, and out of the tree the client
/// and the guests receive; nothing else leaves the tree.
#[test]
fn the_speed_rule_is_no_command_without_the_flag() {
    let rules = |p: &Probe| -> Vec<String> {
        let level = p.s.cmd.level(4).expect("command tree");
        let sent = level.packet().expect("packet");
        let body = crate::lan::commands_body(&p.s, 4).expect("packet of the guests");
        let guests = rc_packets::commands::read_commands(&mut rc_proto::Reader::new(&body)).expect("packet");
        assert_eq!(sent, guests);
        let root = &sent.nodes[sent.root as usize];
        let named = |i: &&u32| sent.nodes[**i as usize].name == "gamerule";
        let node = *root.children.iter().find(named).expect("gamerule");
        sent.nodes[node as usize].children.iter().map(|&i| sent.nodes[i as usize].name.clone()).collect()
    };
    let (p, dir) = world("rule-tree", true);
    let with = rules(&p);
    finish(p, dir);
    let (mut p, dir) = world("rule-tree-old", false);
    let without = rules(&p);
    let gone: Vec<&str> = with.iter().filter(|r| !without.contains(r)).map(String::as_str).collect();
    assert_eq!((gone.len(), with.len() - without.len()), (2, 2), "{gone:?}");
    assert!(gone.iter().all(|r| r.trim_start_matches("minecraft:") == "max_minecart_speed"), "{gone:?}");
    for text in ["gamerule max_minecart_speed", "gamerule minecraft:max_minecart_speed 20"] {
        let src = p.s.server_source();
        assert!(!p.s.perform(src, text).0, "{text}");
    }
    cmd(&mut p, "gamerule max_entity_cramming 20");
    assert_eq!(p.s.rule_int(SPEED, 8), 8);
    finish(p, dir);
}

/// A bubble column pushes the cart whose move ends in it, not the one that leaves it by a short move.
#[test]
fn improved_cart_leaves_a_bubble_column_without_a_push() {
    let (mut p, dir) = world("bubbles", true);
    cmd(&mut p, "setblock 2 -61 0 soul_sand");
    cmd(&mut p, "setblock 2 -60 0 bubble_column[drag=false]");
    for (x, pushed) in [(3.2, true), (3.4, false)] {
        let id = vehicle(&mut p, &format!("minecart {x} -60 0.5 {{Motion:[0.2d,0d,0d]}}"));
        p.s.minecarts_tick();
        assert_eq!(p.s.view().get_named(p.s.get([2, -60, 0]), "drag"), Some("false"), "column there");
        let c = cart(&p, id);
        assert_eq!(c.pos[0] - 0.49 < 3.0, pushed, "{:?}", c.pos);
        assert_eq!(c.vel[1] > 0.0, pushed, "from {x}: {:?} {:?}", c.pos, c.vel);
        cmd(&mut p, "kill @e[type=minecart]");
        p.s.carts.list.clear();
    }
    finish(p, dir);
}

/// Without ground the height comes first: the cart that leaves the column sideways while it rises or
/// falls is still in it at the end of the vertical part, so the first of the two passes pushes it, once;
/// the second goes straight to where it is, out of the column. One that stays in is pushed twice. The
/// same cart in plain water tells the pushes from the rest.
#[test]
fn improved_cart_leaves_a_bubble_column_in_mid_air_with_one_push() {
    let (mut p, dir) = world("bubbles-air", true);
    let mut speed = |block: &str, x: f64, vy: f64| {
        cmd(&mut p, &format!("setblock 2 -50 0 {block}"));
        let id = vehicle(&mut p, &format!("minecart {x:?} -49.6 0.5 {{Motion:[0.2d,{vy}d,0d]}}"));
        p.s.minecarts_tick();
        assert_eq!(p.s.bname([2, -50, 0]), block.split('[').next().unwrap(), "block there");
        let c = cart(&p, id);
        assert!(!c.on_ground && c.pos[1] != -49.6, "in mid-air: {:?}", c.pos);
        let out = (c.vel[1], c.pos[0] - 0.49 >= 3.0);
        p.s.carts.list.clear();
        out
    };
    for vy in [0.2, -0.2] {
        for (x, leaves, pushes) in [(3.4, true, 1.0), (3.0, false, 2.0), (3.6, true, 0.0)] {
            let (water, _) = speed("minecraft:water", x, vy);
            let (column, left) = speed("minecraft:bubble_column[drag=false]", x, vy);
            assert_eq!(left, leaves, "from {x}");
            // The top cell of a column adds 0.1 at each push.
            assert!((column - water - 0.1 * pushes).abs() < 1.0e-9, "from {x}, {vy}: {water} then {column}");
        }
    }
    finish(p, dir);
}

/// The player aboard sets it going with its keys, a little more every tick (0.001), and an unlit
/// powered rail does not stop it while it does; without the keys the rail holds it.
#[test]
fn a_rider_sets_an_improved_cart_going() {
    let (mut p, dir) = world("rider", true);
    cmd(&mut p, "fill 0 -60 0 9 -60 0 powered_rail[shape=east_west,powered=false]");
    let id = vehicle(&mut p, "minecart 2.5 -60 0.5");
    p.s.pos = [2.5, -60.0, 1.5];
    p.s.yaw = -90.0;
    assert!(p.s.cart_interact(id, 0) && p.s.pcart.vehicle == Some(id), "aboard");
    let mut push = |keys: u8| {
        p.s.mobs.mounts.riding.keys = keys;
        p.s.minecarts_tick();
        cart(&p, id).vel[0]
    };
    assert_eq!(push(0), 0.0);
    let speeds: Vec<f64> = (0..5).map(|_| push(1)).collect();
    assert!((speeds[0] - 0.001 * 0.997).abs() < 1.0e-9, "{speeds:?}");
    assert!(speeds.windows(2).all(|w| w[1] > w[0] + 0.0009), "faster every tick: {speeds:?}");
    assert_eq!(push(0), 0.0, "the rail stops it");
    finish(p, dir);
}

/// Out of the rails, it falls and slides like an entity, level on the ground.
#[test]
fn improved_cart_lies_flat_on_the_ground() {
    let (mut p, dir) = world("ground", true);
    let id = vehicle(&mut p, "minecart 2.5 -58 0.5 {Motion:[0.3d,0d,0d]}");
    for _ in 0..60 {
        p.s.minecarts_tick();
    }
    let c = cart(&p, id);
    assert!(c.on_ground && !c.on_rails && c.pos[1] == -60.0, "{:?}", c.pos);
    assert!(c.pitch.abs() < 1.0e-3 && c.pos[0] > 2.6, "pitch {} at {:?}", c.pitch, c.pos);
    finish(p, dir);
}
