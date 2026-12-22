//! Random teleports near the world border. Fresh flat world: the 26.3 data cache and the client
//! jar are required (absent: FAILURE).

use crate::mobs::species::Kind;
use crate::tests_g3f13::{finish, open};

/// High sides of the border, as the game brings a point back inside: 1e-5 (single precision) short.
const EDGE: f64 = 1.0e-5f32 as f64;

/// A destination drawn outside the world border is brought back to its edge, for the player and
/// for a mob (fox eating the fruit, cat's morning gift). Before: both landed outside.
#[test]
fn random_teleports_are_brought_back_inside_the_border() {
    let (mut p, dir) = open("chorus-border");
    p.s.cmd.border.center = [0.5, 0.5];
    p.s.cmd.border.size = 6.0;
    let (low, high) = (-2.5, 3.5 - EDGE);
    let inside = |v: f64| (low..=high).contains(&v);
    let (mut moved, mut at_the_edge) = (0, 0);
    for fruit in 0..32 {
        p.s.pos = [0.5, -60.0, 0.5];
        moved += usize::from(p.s.chorus_teleport(16.0, true));
        let [x, _, z] = p.s.pos;
        assert!(inside(x) && inside(z), "fruit {fruit}: the player landed outside, {:?}", p.s.pos);
        at_the_edge += usize::from([x, z].iter().any(|v| *v == low || *v == high));
    }
    assert!(moved > 16 && at_the_edge > 0, "{moved} fruits moved the player, {at_the_edge} to the edge");

    let mut fox = p.s.new_mob(Kind::Fox, [0.5, -60.0, 0.5], 0.0);
    assert!(p.s.mob_random_teleport(&mut fox, [9.5, -58.0, -9.5], "minecraft:consumable_does_not_teleport_to"));
    assert_eq!([fox.pos()[0], fox.pos()[2]], [high, low], "a mob");
    finish(p, dir);
}
