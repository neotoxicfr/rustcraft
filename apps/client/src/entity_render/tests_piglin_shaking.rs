//! Piglins and hoglins shake where the world turns them into zombified ones, a rule read at their
//! own position. 26.3 data and game, windowless GPU; without them, test skipped (failure under
//! `RUSTCRAFT_OPT_REQUIRE=1`).

use super::tests_g2f03::{Kit, kit};
use super::*;
use rc_proto_v777::entity::Meta;

#[test]
fn piglins_shake_where_the_world_zombifies_them() {
    let Some(k) = kit() else { return };
    let east = |p: [f64; 3]| p[0] > 0.0;
    let tints = |_: i32, _: i32, _: i32| [0xff_ffff; 4];
    let world = ShadowWorld {
        state: &|_, _, _| 0,
        brightness: &|_, _, _| 15,
        ambient: 0.0,
        biome_tints: &tints,
        piglins_zombify: &east,
    };
    for (kind, immune) in [("piglin", 16), ("piglin_brute", 16), ("hoglin", 18)] {
        let shakes = |x: f64, meta: Option<(u8, Meta)>| {
            let e = Kit::entity(kind, 7, |e| {
                e.pos[0] = x;
                if let Some((index, value)) = meta {
                    e.meta.insert(index, value);
                }
            });
            k.r.shaking(&e, &k.r.pose_env(&e, 0.0, &world))
        };
        assert!(shakes(8.0, None), "{kind} where it turns");
        assert!(!shakes(-8.0, None), "{kind} where it does not");
        assert!(!shakes(8.0, Some((immune, Meta::Bool(true)))), "{kind} immune");
        assert!(!shakes(8.0, Some((15, Meta::Byte(1)))), "{kind} without AI");
    }
    let zombie = Kit::entity("zombie", 7, |_| {});
    assert!(!k.r.shaking(&zombie, &k.r.pose_env(&zombie, 0.0, &world)));
}
