//! Block rules that look at the players of a world with a LAN guest around: the conduit's
//! power goes only to players of the conduit's world, and fire spreads around any player of its
//! world (the host, the current player or a guest) other than a spectator, within the radius of
//! the block's corner. Fresh flat world of the click-block tests (the 26.3 cache and the client
//! jar are required).

use super::super::g6f01_tests::{W, world};
use crate::dims::NETHER;

/// Block of the conduit and standing place of the guest, high enough for the Nether.
const AT: [i32; 3] = [8, 70, 8];

/// A guest standing at [`AT`] in the overworld, allowed to run commands.
fn add_guest(w: &mut W) {
    let pos = [f64::from(AT[0]) + 0.5, f64::from(AT[1]), f64::from(AT[2]) + 0.5];
    let _ = crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut w.p.s, "Guest", pos);
    guest_ctx(w).op = 4;
}

fn guest_ctx(w: &mut W) -> &mut crate::lan::ctx::PlayerCtx {
    w.p.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_deref_mut()).expect("guest state")
}

/// Water around [`AT`] in `world`.
fn fill_water(w: &mut W, world: &str) {
    let around: Vec<(i32, i32)> = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z))).collect();
    w.p.s.in_world(world, |s| s.load_now(&around));
    crate::other_dimension_send_tests::run(&mut w.p, &format!("execute in {world} run fill 6 70 6 10 74 10 minecraft:water"));
}

fn guest_has_power(w: &mut W) -> bool {
    w.p.s.as_player(Some(0), |s| s.life.fx.has("minecraft:conduit_power"))
}

/// The conduit's world is the overworld: a guest in water at the conduit's coordinates gets its
/// power there (the control), but not when it stands in the Nether.
#[test]
fn conduit_power_goes_to_guests_of_its_world_only() {
    let mut w = world("conduit-guest-world");
    add_guest(&mut w);
    fill_water(&mut w, crate::dims::OVERWORLD);
    w.p.s.conduit_effects(AT, 42);
    assert!(guest_has_power(&mut w), "control: the guest in the overworld, in water, gets the power");
    w.p.s.lan_close();

    let mut w = world("conduit-guest-other-world");
    add_guest(&mut w);
    fill_water(&mut w, NETHER);
    let moved = w.p.s.as_player(Some(0), |s| {
        let src = s.player_source();
        s.perform(src, "execute in minecraft:the_nether run tp @s 8.5 70 8.5").0
    });
    assert!(moved, "setup: the guest goes to the Nether");
    w.p.s.conduit_effects(AT, 42);
    assert!(!guest_has_power(&mut w), "the guest in the Nether got the power of an overworld conduit");
    w.p.s.lan_close();
}

/// Fire spreads when a player of its world, other than a spectator, is closer than the radius
/// (128) to the block's corner: a guest counts as the host does, while the host is far or away.
#[test]
fn fire_spreads_around_the_players_of_its_world() {
    let mut w = world("fire-spread-guest");
    let (host_at, far) = ([0.0, 70.0, 0.0], [500, 70, 500]);
    w.p.s.pos = host_at;
    assert!(!w.p.s.can_spread_fire_around(far), "setup: the host is too far");
    add_guest(&mut w);
    guest_ctx(&mut w).pos = [510.0, 70.0, 500.0];
    assert!(w.p.s.can_spread_fire_around(far), "a guest 10 blocks away");

    guest_ctx(&mut w).game_mode = 3;
    assert!(!w.p.s.can_spread_fire_around(far), "a spectator guest does not count");
    guest_ctx(&mut w).game_mode = 0;
    guest_ctx(&mut w).client_world = NETHER.into();
    assert!(!w.p.s.can_spread_fire_around(far), "a guest in another world does not count");
    w.p.s.lan_close();

    // The host alone: 127 blocks from the corner of the block, then exactly 128.
    let mut w = world("fire-spread-corner");
    w.p.s.pos = host_at;
    assert!(w.p.s.can_spread_fire_around([127, 70, 0]));
    assert!(!w.p.s.can_spread_fire_around([128, 70, 0]), "128 blocks from the corner is not closer than 128");
    w.p.s.game_mode = 3;
    assert!(!w.p.s.can_spread_fire_around([1, 70, 0]), "a spectator host does not count");
}
