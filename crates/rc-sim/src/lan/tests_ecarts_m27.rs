//! Vehicles and the guests of a local network: a guest pushes and boards like the host.
//! Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).

use super::tests_commands_reach_guests::{guest, guest_mut, host_and_guest, host_runs};
use crate::blocks::probe::Probe;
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
