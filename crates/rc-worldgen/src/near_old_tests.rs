//! Chunks made next to old ones, compared with the same chunks in a world without any.

use super::*;
use crate::structure::tests::{dim, world_data};

const CHUNKS: [(i32, i32); 3] = [(3, -2), (-7, 11), (20, 5)];

/// Where nothing old is in reach, the path of the chunks near old ones and the generator that
/// blends give the ordinary terrain, block for block: only the old terrain makes a difference.
#[test]
fn the_blending_path_gives_the_ordinary_terrain_without_old_terrain() {
    let Some(w) = world_data() else { return };
    let dg = dim(w, Some(20_261_011));
    let mut base = BiomeCache::default();
    dg.prepare_biomes(&mut base, &CHUNKS);
    let none: &OldAround<'_> = &|_| None;
    let mut near = BiomeCache::default();
    dg.prepare_biomes_near_old(&mut near, &base, &CHUNKS, none);
    let around = OldSurroundings { old: none, biomes: &near };
    for (x, z) in CHUNKS {
        let (ordinary, _) = dg.terrain_with_structures(x, z, &base, None);
        let (other, references) = dg.terrain_near_old((x, z), around, None);
        assert!(other.blocks == ordinary.blocks && other.biomes == ordinary.biomes, "blocks of {x} {z}");
        assert!(other.heights == ordinary.heights && other.post_process == ordinary.post_process);
        assert_eq!(other.structures, ordinary.structures);
        assert_eq!(references.is_some(), dg.reference_use.kept_for_decoration);
        assert!(dg.blending_gen.get().is_none(), "second generator built for nothing");
    }
    let blending = dg.blending_gen().expect("generator that blends");
    let Kind::Noise(ordinary) = &dg.kind else { panic!("noise world") };
    for at in CHUNKS {
        let (a, b) = (blending.generate_blended(at, &near, None, None), ordinary.generate(at.0, at.1, &base, None));
        let same = (0..256).all(|i| {
            (dg.min_y..dg.min_y + dg.height).all(|y| {
                a.get(i & 15, y, i >> 4) == b.get(i & 15, y, i >> 4)
            })
        });
        assert!(same, "chunk {at:?}: the generator that blends differs without old terrain");
    }
}
