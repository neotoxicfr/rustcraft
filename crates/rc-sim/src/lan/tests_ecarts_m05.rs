//! A guest on an animal that takes a portal in the host's world. Fresh flat world: the 26.3 data
//! cache and the client jar are required (absent: FAILURE).

use super::tests_commands_reach_guests::{guest, guest_mut, host_and_guest, host_runs, tagged_mob};
use crate::dims::{END, OVERWORLD};
use crate::mobs::mob::Passenger;
use crate::mobs::species::Kind;

/// The guest follows the pig it sits on into the End and stays on it, the host stays where it is,
/// with the mob ridden by nobody next to it. Before: a ridden mob never passed.
#[test]
fn a_guest_follows_its_mount_through_a_portal() {
    let (mut p, _dir, _packets, _keep) = host_and_guest("m05-guest-mount");
    assert!(host_runs(&mut p, "setblock 3 -60 3 minecraft:end_portal").0);
    let pig = "summon minecraft:pig 3.5 -59.8 3.5 {NoAI:1b,NoGravity:1b,Tags:[\"mount\"]}";
    let pig = tagged_mob(&mut p, Kind::Pig, pig);
    assert!(host_runs(&mut p, "ride Guest mount @e[tag=mount,limit=1]").0, "setup: on the pig");
    let cow = tagged_mob(&mut p, Kind::Cow, "summon minecraft:cow 6.5 -60 6.5 {NoAI:1b}");
    let guest_id = guest(&p, 0).player_id;

    // The credits hold it back on the way out of the End only.
    guest_mut(&mut p, 0).seen_credits = false;
    p.s.mobs_portal_tick();
    assert_eq!(p.s.dim.name, OVERWORLD, "the host stays");
    assert!(p.s.mob_ref(cow).is_some() && p.s.mob_ref(pig).is_none(), "the pig alone left");
    assert_eq!(guest(&p, 0).client_world, END, "the guest follows its pig");
    assert_eq!(guest(&p, 0).ride.vehicle, Some(pig), "the guest stays on it");
    let (riders, seat) = p.s.in_world(END, |s| {
        let m = s.mob_ref(pig).expect("pig in the End");
        (m.mount.passengers.clone(), s.seat_of(m, 0, None))
    });
    assert_eq!(riders, [Passenger::Player(guest_id)]);
    assert_eq!(guest(&p, 0).pos, seat, "the guest arrives on its seat");
    p.s.lan_close();
}
