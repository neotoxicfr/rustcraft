//! Snow melted by light and heard by the sculk, broken ice and the drops of a stalactite where
//! water evaporates. Fresh flat world of `g6f01_tests`: the 26.3 cache and the client jar are
//! required.

use super::g6f01_tests::{W, Y, world};

/// Snow a light melts emits the event of a destroyed block, like any block destroyed without a
/// player. Fails on the code before (nothing emitted).
#[test]
fn melted_snow_is_heard() {
    let mut w = world("m23-snow");
    let at = [5, Y, 5];
    w.set(at, "minecraft:snow[layers=3]");
    let snow = w.p.s.get(at);
    w.p.s.random_tick(snow, at);
    assert_eq!(w.p.s.get(at), snow, "melted without a light");
    w.set([6, Y, 5], "minecraft:glowstone");
    w.ticks(2, &mut Vec::new());
    assert!(w.p.s.light_at(at, false) > 11, "block light {}", w.p.s.light_at(at, false));
    w.p.s.mobs.rec.vib.log.clear();
    w.p.s.random_tick(snow, at);
    assert_eq!(w.name(at), "minecraft:air");
    let heard: Vec<_> = w.p.s.mobs.rec.vib.log.iter().filter(|e| e.0 == "minecraft:block_destroy").collect();
    assert_eq!(heard.len(), 1, "{heard:?}");
    let centre = [5.5, f64::from(Y) + 0.5, 5.5];
    assert!(heard[0].1 == centre && heard[0].2.is_none() && heard[0].3 == Some(snow), "{heard:?}");
}

/// The work of `f` in a data pack dimension of the Nether's type, then in the overworld.
fn in_both(w: &mut W, mut f: impl FnMut(&mut W) -> String) -> [String; 2] {
    w.p.s.wgs.add_dimension_for_test("test:alias", crate::dims::NETHER);
    w.p.s.dim.rename("test:alias");
    let evaporating = f(w);
    w.p.s.dim.rename(crate::dims::OVERWORLD);
    [evaporating, f(w)]
}

/// A water bucket emptied where water evaporates is used up, but not above the world (26.3 emptied it
/// there too).
#[test]
fn water_does_not_evaporate_above_the_world() {
    let mut w = world("2641-evaporate");
    let h = w.p.s.dim.height;
    let top = h.min_y + h.sections as i32 * 16;
    let emptied = in_both(&mut w, |w| {
        let at = |y| [5, y, 5];
        let done = [top - 1, top].map(|y| w.p.s.bucket_empty_at(at(y), true, None, None));
        format!("{done:?} {}", w.name(at(top - 1)))
    });
    assert_eq!(emptied[0], "[true, false] minecraft:air");
    assert!(emptied[1].starts_with("[true, false] minecraft:water"), "{}", emptied[1]);
}

/// Ice broken above a full block leaves water, except where water evaporates, which the type of
/// the dimension says. Fails on the code before (only the dimension named `minecraft:the_nether`).
#[test]
fn broken_ice_leaves_water_by_the_dimension_type() {
    let mut w = world("m23-ice");
    let at = [5, Y, 5];
    let ice = w.p.s.default_state("minecraft:ice");
    let left = in_both(&mut w, |w| {
        let air = w.p.s.default_state("minecraft:air");
        w.p.s.set_update(at, air);
        w.p.s.player_destroyed(at, ice, None);
        w.name(at)
    });
    assert_eq!(left[0], "minecraft:air");
    assert!(left[1].starts_with("minecraft:water"), "overworld: {}", left[1]);
}

/// Mud above a stalactite dries into clay, except where water evaporates (same rule). 300 random
/// ticks: about one in six makes a drop.
#[test]
fn mud_above_a_stalactite_dries_by_the_dimension_type() {
    let mut w = world("m23-mud");
    let (mud, tip) = ([5, Y + 3, 5], [5, Y + 1, 5]);
    let left = in_both(&mut w, |w| {
        let hanging = [("vertical_direction".to_owned(), "down".to_owned())];
        for (y, block, props) in [(3, "mud", &[][..]), (2, "dripstone_block", &[]), (1, "pointed_dripstone", &hanging)]
        {
            let state = w.p.s.state_with(&format!("minecraft:{block}"), props).expect("known block");
            w.p.s.set_block([5, Y + y, 5], state, 2);
        }
        let stalactite = w.p.s.get(tip);
        for _ in 0..300 {
            w.p.s.speleothem_random_tick(stalactite, tip, super::table::Spel::Dripstone);
        }
        w.name(mud)
    });
    assert_eq!(left, ["minecraft:mud", "minecraft:clay"]);
}
