//! A mob drawn by food looks for it in the hands of every player of the world, the nearest first,
//! not in the host's alone.

use super::tests_g3f05::{FLOOR, T, feet, guest_ready, host_ready, join, open, publish, server_tick};
use crate::mobs::mob::Ent;
use crate::mobs::species::Kind;
use crate::player::Stack;

/// A goat between the host (empty hands, the nearer of the two) and a guest holding wheat: the
/// goat is drawn to the guest and deals with them. Fails on the code before (the sensor only read
/// the host's hands: nothing tempted the goat, which wandered off on its own); sabotage verified
/// (failure): the search left on the installed player alone.
#[test]
fn a_goat_follows_the_guest_holding_wheat_not_the_empty_handed_host() {
    let mut t = open("tempt-guest");
    publish(&mut t, false);
    let _g = join(&mut t, "Guest", 2);
    host_ready(&mut t, feet([-5, FLOOR + 1, -2]));
    guest_ready(&mut t, feet([4, FLOOR + 1, 0]));
    let wheat = Stack { id: "minecraft:wheat".into(), count: 1, components: None };
    {
        let c = t.s.lan.as_mut().unwrap().guests[0].ctx.as_mut().unwrap();
        let held = 36 + c.held as usize;
        c.slots[held] = Some(wheat);
    }
    let guest_id = t.s.lan.as_ref().unwrap().guests[0].ctx.as_ref().unwrap().player_id;
    let mut goat = t.s.new_mob(Kind::Goat, feet([-4, FLOOR + 1, 0]), 0.0);
    goat.persistent = true;
    let id = goat.id;
    t.s.add_mob(goat);
    let tempted = |t: &T| {
        t.s.mob_ref(id).is_some_and(|m| {
            m.bound_player() == Some(guest_id) && m.bm.brain.as_ref().is_some_and(|b| b.mem.tempting.get() == Some(Ent::Player))
        })
    };
    let mut found = false;
    for _ in 0..200 {
        server_tick(&mut t);
        if tempted(&t) {
            found = true;
            break;
        }
    }
    assert!(found, "the goat was never tempted by the guest's wheat");
    let x_then = t.s.mob_ref(id).expect("goat").pos()[0];
    for _ in 0..60 {
        server_tick(&mut t);
    }
    let x_now = t.s.mob_ref(id).expect("goat").pos()[0];
    assert!(x_now > x_then + 1.0, "the goat did not walk toward the guest: {x_then} then {x_now}");
}
