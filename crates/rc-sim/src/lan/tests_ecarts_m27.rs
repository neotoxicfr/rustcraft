//! Vehicles and the guests of a local network: a guest pushes and boards like the host.
//! Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).

use super::tests_commands_reach_guests::{guest, guest_mut, host_and_guest, host_runs};
use crate::blocks::probe::Probe;
use crate::mobs::recent::vibration::Who;
use crate::mobs::species::Kind;
use crate::server::Server;

fn vehicle(p: &mut Probe, what: &str) -> i32 {
    assert!(host_runs(p, &format!("summon {what}")).0, "setup: {what}");
    p.s.carts.list.iter().flatten().last().map(|c| c.id).expect("vehicle")
}

fn speed(p: &Probe, id: i32) -> [f64; 3] {
    p.s.cart_ref(id).expect("vehicle").vel
}

/// The guest standing against a vehicle at rest pushes it, as the host does; a team that forbids it
/// holds both back. Before: only the host moved a vehicle.
#[test]
fn a_guest_pushes_a_vehicle_like_the_host() {
    for (tag, what) in [("m27-guest-cart", "minecart"), ("m27-guest-boat", "oak_boat")] {
        let (mut p, _dir, _packets, _keep) = host_and_guest(tag);
        guest_mut(&mut p, 0).pos = [6.0, -60.0, 0.5];
        let id = vehicle(&mut p, &format!("{what} 6.7 -60 0.5"));
        assert!(host_runs(&mut p, "team add still").0 && host_runs(&mut p, "team join still Guest").0);
        assert!(host_runs(&mut p, "team modify still collisionRule never").0);
        p.s.as_player(Some(0), Server::mobs_player_touch);
        assert_eq!(speed(&p, id), [0.0; 3], "{what}: pushed against the team's rule");
        assert!(host_runs(&mut p, "team modify still collisionRule always").0);
        p.s.as_player(Some(0), Server::mobs_player_touch);
        assert!(speed(&p, id)[0] > 0.0, "{what}: not pushed, speed {:?}", speed(&p, id));
        p.s.lan_close();
    }
}

/// A boat at rest moves aside for the guest that touches it in its own tick.
#[test]
fn a_boat_moves_aside_for_a_guest() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m27-guest-aside");
    guest_mut(&mut p, 0).pos = [6.0, -60.0, 0.5];
    let id = vehicle(&mut p, "oak_boat 6.9 -60 0.5");
    p.s.minecarts_tick();
    assert!(speed(&p, id)[0] > 0.0, "speed {:?}", speed(&p, id));
    p.s.lan_close();
}

/// A creature gets into the guest's boat: the guest's own advancements hear of it, not the host's.
/// Before: only the host's were told.
#[test]
fn a_guest_is_told_of_the_creature_that_boards_its_boat() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m27-guest-goat");
    let boat = vehicle(&mut p, "oak_boat 6.5 -60 0.5");
    assert!(host_runs(&mut p, "ride Guest mount @e[type=oak_boat,limit=1]").0, "the guest boards");
    guest_mut(&mut p, 0).prog.ride_started = false;
    p.s.prog.ride_started = false;
    let mut goat = p.s.new_mob(Kind::Goat, [6.5, -60.0, 0.5], 0.0);
    let (i, mut c) = p.s.cart_take(boat).expect("boat");
    assert!(p.s.cart_mob_start_riding(&mut c, &mut goat), "the goat boards");
    p.s.cart_put(i, c);
    assert!(guest(&p, 0).prog.ride_started, "the guest");
    assert!(!p.s.prog.ride_started, "the host, on foot");
    p.s.lan_close();
}

/// Nobody places a boat over another player: the host over the guest, the guest over the host. The
/// item stays. Before: only the player placing it counted.
#[test]
fn a_boat_is_not_placed_over_another_player() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m27-boat-over-player");
    let ahead = 1.62f32.atan2(2.0).to_degrees();
    let mut place = |seat: Option<usize>, other: [f64; 3]| {
        p.s.carts.list.clear();
        let (host, guest_at) = if seat.is_none() { ([0.5, -60.0, 0.5], other) } else { (other, [0.5, -60.0, 0.5]) };
        p.s.pos = host;
        guest_mut(&mut p, 0).pos = guest_at;
        let left = p.s.as_player(seat, |s| {
            (s.yaw, s.pitch, s.held, s.game_mode) = (-90.0, ahead, 0, 0);
            s.slots[36] = Some(s.item_input("minecraft:oak_boat", 2).expect("boat"));
            assert!(s.ray_item_use(0));
            s.slots[36].as_ref().map_or(0, |st| st.count)
        });
        (p.s.carts.list.iter().flatten().count(), left)
    };
    for seat in [None, Some(0)] {
        assert_eq!(place(seat, [2.8, -60.0, 0.5]), (0, 2), "{seat:?}: over the other player");
        assert_eq!(place(seat, [8.5, -60.0, 0.5]), (1, 1), "{seat:?}: free ground");
    }
    p.s.lan_close();
}

/// A shrieker under the boat a guest steers answers the guest: its shriek is the guest's, as a
/// warden nearby hears it, not the host's. Before: silent under any vehicle.
#[test]
fn a_shrieker_answers_the_guest_steering_the_boat_on_it() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m27-guest-shrieker");
    let at = [6, -60, 0];
    let shrieks = |p: &Probe| p.s.prop(at, rc_data::PropKey::Shrieking) == Some("true");
    guest_mut(&mut p, 0).pos = [12.5, -60.0, 6.5];
    assert!(host_runs(&mut p, "setblock 6 -60 0 minecraft:sculk_shrieker").0);
    let boat = vehicle(&mut p, "oak_boat 6.5 -59.5 0.5");
    let boat_tick = |p: &mut Probe| {
        let (i, mut c) = p.s.cart_take(boat).expect("boat");
        c.on_ground = true;
        p.s.cart_block_effects(&mut c);
        p.s.cart_put(i, c);
    };
    boat_tick(&mut p);
    assert!(!shrieks(&p), "nobody steers it");
    assert!(host_runs(&mut p, "ride Guest mount @e[type=oak_boat,limit=1]").0, "the guest boards");
    // There once the guest is aboard: the shriek is all it hears.
    guest_mut(&mut p, 0).game_mode = 0;
    let warden = p.s.new_mob(Kind::Warden, [6.5, -60.0, 6.5], 0.0);
    let (ear, eye) = (warden.id, [6.5, warden.eye_y(), 6.5]);
    p.s.add_mob(warden);
    p.s.listener_move(Who::Mob(ear), eye);
    boat_tick(&mut p);
    assert!(shrieks(&p), "the guest steers it");
    let heard = p.s.mob_ref(ear).and_then(|m| m.rec.vib.selector.as_ref()).map(|(v, _)| v);
    let heard = heard.map(|v| (v.event.as_str(), v.src_uuid));
    assert_eq!(heard, Some(("minecraft:shriek", Some(guest(&p, 0).uuid))), "the host is {}", p.s.uuid);
    p.s.lan_close();
}

/// A minecart rolling past a guest is pushed aside by it, unless the guest's team forbids it.
#[test]
fn a_rolling_minecart_is_pushed_back_by_a_guest() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m27-guest-rolling");
    assert!(host_runs(&mut p, "team add still").0 && host_runs(&mut p, "team join still Guest").0);
    for (x, rule, pushed) in [(20.5, "never", false), (30.5, "always", true)] {
        assert!(host_runs(&mut p, &format!("team modify still collisionRule {rule}")).0);
        guest_mut(&mut p, 0).pos = [x + 0.4, -60.0, 1.4];
        let id = vehicle(&mut p, &format!("minecart {x} -60 0.5 {{Motion:[0.4,0.0,0.0]}}"));
        p.s.minecarts_tick();
        assert_eq!(speed(&p, id)[2] < 0.0, pushed, "rule {rule}: {:?}", speed(&p, id));
    }
    p.s.lan_close();
}

/// The shrieker that answers a guest steering a boat on it warns that guest, not the host far from
/// there: each player has its own warning level.
#[test]
fn a_guest_steering_a_boat_on_a_shrieker_is_warned_itself() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m27-guest-warned");
    p.s.pos = [60.5, -60.0, 0.5];
    assert!(host_runs(&mut p, "difficulty hard").0);
    assert!(host_runs(&mut p, "setblock 6 -60 0 minecraft:sculk_shrieker[can_summon=true]").0);
    let boat = vehicle(&mut p, "oak_boat 6.5 -59.5 0.5");
    assert!(host_runs(&mut p, "ride Guest mount @e[type=oak_boat,limit=1]").0, "the guest boards");
    guest_mut(&mut p, 0).game_mode = 0;
    let (i, mut c) = p.s.cart_take(boat).expect("boat");
    c.on_ground = true;
    p.s.cart_block_effects(&mut c);
    p.s.cart_put(i, c);
    let levels = (guest(&p, 0).vit.warden_tracker.warning_level, p.s.life.vit.warden_tracker.warning_level);
    assert_eq!(levels, (1, 0), "guest, host");
    p.s.lan_close();
}
