//! Light of a chunk among neighbours that have theirs: the same as the full light when all of it was
//! computed since the chunks were loaded; the light a neighbour was read with stays out.

use super::*;
use crate::{Columns, light_chunk};

const AIR: u32 = 0;
const STONE: u32 = 1;
const TORCH: u32 = 3;
const HEIGHT: i32 = 32;

/// Air, stone, leaves (attenuation 1), torch, slab (bottom face), sea lantern.
fn tables() -> LightTables {
    const F: [u64; 4] = [u64::MAX; 4];
    LightTables::from_parts(
        vec![0, 0, 0, 14, 0, 15],
        vec![0, 15, 1, 0, 0, 15],
        vec![0, 1, 0, 0, 2, 1],
        vec![[[0; 4]; 6], [F; 6], [F, [0; 4], [0; 4], [0; 4], [0; 4], [0; 4]]],
    )
}

fn full(t: &LightTables, chunks: &[Vec<u32>], sky: bool) -> LightSheets {
    let cols: Columns = std::array::from_fn(|i| chunks.get(i).map(|c| &c[..]));
    light_chunk(t, cols, HEIGHT, sky)
}

fn around<'a>(chunks: &'a [Vec<u32>], lit: &'a [Option<LightSheets>]) -> [Option<Lit<'a>>; 9] {
    std::array::from_fn(|i| {
        let (sky, block) = lit[i].as_ref()?;
        Some(Lit { blocks: &chunks[i], sky, block, read: None })
    })
}

/// Lit one after the other in any order, chunks whose light is all computed end with the light the
/// blocks of the nine give at once. The neighbours are lit with what the nine hold.
#[test]
fn chunks_lit_one_by_one_get_the_full_light() {
    let t = tables();
    let mut seed = 0x3f1a_u64;
    let mut rnd = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    for case in 0..12 {
        let sky = case % 3 != 2;
        let chunks: Vec<Vec<u32>> = (0..9)
            .map(|_| {
                let cell = |k: usize| match rnd(100) {
                    _ if k >> 8 > 20 + (k & 7) && case % 4 != 3 => AIR,
                    0 => TORCH,
                    1 => 5,
                    2..=6 => 4,
                    7..=9 => 2,
                    10..=54 => AIR,
                    _ => STONE,
                };
                (0..256 * HEIGHT as usize).map(cell).collect()
            })
            .collect();
        // The middle one last, from what enters; its neighbours by the full light of the nine blocks.
        let mut lit: Vec<Option<LightSheets>> = (0..9)
            .map(|i: i32| {
                let (x, z) = (i % 3, i / 3);
                let cols: Columns = std::array::from_fn(|k| {
                    let (dx, dz) = (x + k as i32 % 3 - 1, z + k as i32 / 3 - 1);
                    let there = (0..3).contains(&dx) && (0..3).contains(&dz);
                    // Without the middle one, not lit yet.
                    (there && (dx, dz) != (1, 1)).then(|| &chunks[(dz * 3 + dx) as usize][..])
                });
                (i != 4).then(|| light_chunk(&t, cols, HEIGHT, sky))
            })
            .collect();
        let expected = full(&t, &chunks, sky);
        let changed = light_chunk_among(&t, &chunks[4], &around(&chunks, &lit), HEIGHT, sky);
        assert!(changed.len() > 1, "case {case}: nothing leaves the chunk");
        for (i, sheets) in changed {
            lit[i] = Some(sheets);
        }
        assert_eq!(lit[4].as_ref(), Some(&expected), "case {case}");
        // Lit again among neighbours that now have what it gave them: nothing more.
        let again = light_chunk_among(&t, &chunks[4], &around(&chunks, &lit), HEIGHT, sky);
        assert!(again == [(4, expected)], "case {case}: not settled");
    }
}

/// A torch at the border of a chunk read with its light does not light the next one, nor does the
/// open sky over it; what was added to that light since then does.
#[test]
fn the_light_a_neighbour_was_read_with_stays_out() {
    let t = tables();
    let at = |x: usize, y: usize, z: usize| (y << 8) | (z << 4) | x;
    let mut roofed = vec![AIR; 256 * HEIGHT as usize];
    roofed[at(0, 20, 0)..=at(15, 20, 15)].fill(STONE);
    let mut torch = vec![AIR; 256 * HEIGHT as usize];
    torch[at(15, 4, 8)] = TORCH;
    let mut chunks = vec![vec![STONE; 256 * HEIGHT as usize]; 9];
    chunks[3] = torch;
    chunks[4] = roofed;
    let cols = |i: usize| std::array::from_fn(|k| (k == 4).then_some(&chunks[i][..]));
    let (sky, block) = light_chunk(&t, cols(3), HEIGHT, true);
    let west = Lit { blocks: &chunks[3], sky: &sky, block: &block, read: None };
    let light = |west: Lit| {
        let mut around = [None; 9];
        around[3] = Some(west);
        let (_, (sky, block)) = light_chunk_among(&t, &chunks[4], &around, HEIGHT, true)
            .into_iter()
            .find(|(i, _)| *i == 4)
            .expect("the chunk itself");
        (level(&sky, 1, [0, 4, 8], true), level(&block, 1, [0, 4, 8], false))
    };
    assert_eq!(light(west), (14, 13), "light computed since the chunk was loaded");
    assert_eq!(light(Lit { read: Some((&sky, &block)), ..west }), (0, 0), "light read with the chunk");
    let dark = vec![Some(rc_world::zero_layer()); sky.len()];
    assert_eq!(light(Lit { read: Some((&dark, &block)), ..west }), (14, 0), "sky light added since");
    assert_eq!(light(Lit { read: Some((&sky, &dark)), ..west }), (0, 13), "block light added since");
}
