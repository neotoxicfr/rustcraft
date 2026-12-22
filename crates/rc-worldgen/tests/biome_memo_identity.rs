//! The memos of the biome search (`ColumnClimates`) belong to the generator they read, which
//! the unit tests of `biome.rs` cannot build: this needs the game data.

mod common;

use rc_worldgen::biome::{BiomeSource, ColumnClimates};
use rc_worldgen::{Ctx, Generator};

/// Same column read through one `ColumnClimates` with two generators (seeds), then back to the
/// first: every read equals the point climate of its own generator, never the other's memo.
#[test]
fn column_climates_follow_their_generator() {
    let Some(pack) = common::data_pack() else { return };
    let (g1, g2) = (Generator::new(&pack, "overworld", 1).unwrap(), Generator::new(&pack, "overworld", 2).unwrap());
    let mut memo = ColumnClimates::default();
    let mut differs = false;
    for (x, z) in [(250, 500), (-731, 40)] {
        // The column stays the same while the generator changes.
        for g in [&g1, &g2, &g1] {
            let (mut want_ctx, mut got_ctx) = (Ctx::cached(), Ctx::cached());
            let other = if g.seed == 1 { &g2 } else { &g1 };
            for y in [16, -4, 40] {
                let want = BiomeSource::climate_at(g, &mut want_ctx, x, y, z);
                assert_eq!(memo.climate_at(g, &mut got_ctx, x, y, z), want, "seed {} quart {x},{y},{z}", g.seed);
                differs |= BiomeSource::climate_at(other, &mut Ctx::cached(), x, y, z) != want;
            }
        }
    }
    assert!(differs, "the two generators must disagree somewhere for this test to prove anything");
}
