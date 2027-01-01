use super::*;
use crate::structure::tests::world_data;

/// Old chunk whose 16 columns have the height `h`, the density `d` everywhere and the biome `biome`.
fn old_chunk(h: f32, d: f32, biome: u16) -> Arc<OldChunk> {
    let terrain = OldTerrain { min_section: 0, max_section: 16, heights: None };
    let edge = Edge { density: vec![d; 32].into(), biomes: vec![biome; 64].into() };
    Arc::new(OldChunk { terrain, heights: [h; 16], edges: std::array::from_fn(|_| Some(edge.clone())) })
}

fn in_scan_order(centre: (i32, i32), keep: impl Fn((i32, i32)) -> bool) -> Vec<(i32, i32)> {
    let around = -REACH_CHUNKS..=REACH_CHUNKS;
    around
        .clone()
        .flat_map(|dx| around.clone().map(move |dz| (dx, dz)))
        .filter(|(dx, dz)| dx * dx + dz * dz <= 64)
        .map(|(dx, dz)| (centre.0 + dx, centre.1 + dz))
        .filter(|&c| keep(c))
        .collect()
}

/// The order of the sums decides their last bit, and the ties between two columns.
#[test]
fn old_chunks_are_walked_in_the_order_of_the_game() {
    let square = |(x, z): (i32, i32)| -> Vec<(i32, i32)> {
        (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (x + dx, z + dz))).collect()
    };
    assert_eq!(
        walk_order(&square((0, 0))),
        [(0, 0), (0, 1), (0, -1), (1, -1), (-1, 0), (-1, 1), (1, 1), (1, 0), (-1, -1)]
    );
    assert_eq!(
        walk_order(&square((10, -3))),
        [(10, -2), (9, -4), (11, -2), (9, -3), (10, -4), (11, -3), (10, -3), (11, -4), (9, -2)]
    );
    let half = walk_order(&in_scan_order((10, -3), |(x, _)| x < 10));
    assert_eq!(half.len(), 89);
    assert_eq!(half[..5], [(7, -4), (5, 2), (8, -2), (4, -7), (6, 3)]);
    assert_eq!(half[85..], [(9, -1), (8, 4), (6, -1), (4, 2)]);
    let digest = half.iter().fold(0u32, |h, &(x, z)| {
        h.wrapping_mul(31).wrapping_add((x as u32 & 0xffff) << 16 | (z as u32 & 0xffff))
    });
    assert_eq!(digest, 0x3c4f_6ac1);
    assert_eq!(walk_order(&in_scan_order((10, -3), |_| true)).len(), 193);
}

/// Offset that puts the surface at a height, and weight of the new terrain by distance.
#[test]
fn relief_bends_towards_the_old_heights() {
    for (h, bits) in
        [(0, 0xbf7f_bcda), (62, 0xbf07_ae14), (63, 0xbf03_5e51), (64, 0xbeff_79b4), (128, 0x3a86_4b8a), (319, 0x3fbe_50d8)]
    {
        assert_eq!((offset_of_height(f64::from(h)) as f32).to_bits(), bits, "height {h}");
    }
    let old = old_chunk(80.0, 1.0, 0);
    let blend = Blend::around((1, 0), |c| (c == (0, 0)).then(|| old.clone())).expect("old terrain in reach");
    // The far side of the old chunk is the first row of quarts of the new one.
    assert_eq!((blend.alpha(16, 8), blend.offset(16, 8)), (0.0, offset_of_height(80.0) as f32));
    for (distance, alpha) in [(1, 0.003_735_422_9), (14, 0.5), (27, 0.996_264_6)] {
        assert_eq!(blend.alpha(16 + distance * 4, 0), alpha, "distance {distance}");
    }
    assert_eq!((blend.alpha(16 + 28 * 4, 0), blend.offset(16 + 28 * 4, 0)), (1.0, 0.0));
    // Kept for the quarts of the chunk, computed for those further: same value.
    let far = Blend::around((4, 0), |c| (c == (0, 0)).then(|| old.clone())).expect("old terrain in reach");
    for x in (16..100).step_by(4) {
        assert_eq!(blend.relief(x >> 2, 1), far.relief(x >> 2, 1), "x {x}");
    }
}

/// Without old terrain within 7 chunks a chunk is made as in a new world.
#[test]
fn nothing_blends_out_of_reach() {
    let old = old_chunk(80.0, 1.0, 0);
    for (centre, reached) in [((7, 0), true), ((8, 0), false), ((7, 3), true), ((7, 4), false), ((-7, 0), true)] {
        let blend = Blend::around(centre, |c| (c == (0, 0)).then(|| old.clone()));
        assert_eq!(blend.is_some(), reached, "{centre:?}");
    }
}

#[test]
fn density_is_the_old_one_on_the_edge_and_the_noise_two_quarts_away() {
    let old = old_chunk(80.0, -4.0, 0);
    let blend = Blend::around((1, 0), |c| (c == (0, 0)).then(|| old.clone())).expect("old terrain in reach");
    assert_eq!(blend.density(16, 64, 0, 9.0), -4.0 * DENSITY_SCALE);
    // One quart away, a third of the way to the noise.
    let near = blend.density(20, 64, 4, 0.5);
    assert!((near - (-0.4 + 0.9 / 3.0)).abs() < 0.05, "{near}");
    assert_eq!(blend.density(16 + 12, 64, 0, 9.0), 9.0);
    // The bottom cell of an old terrain is solid over the whole chunk, inside of it too.
    let within = Blend::around((0, 0), |c| (c == (0, 0)).then(|| old.clone())).expect("itself");
    assert_eq!(within.density(8, 0, 8, -9.0), DENSITY_SCALE);
    // The vertical cell is cut towards 0: the last blocks under y = 0 read the same one.
    assert_eq!(within.density(8, -7, 8, -9.0), DENSITY_SCALE);
    assert_eq!(within.density(8, -8, 8, -9.0), -9.0);
}

/// At equal distance the first column walked wins; and only within half the reach, give or take the
/// noise.
#[test]
fn biomes_are_those_of_the_closest_old_column() {
    let (west, east) = (old_chunk(80.0, 1.0, 1), old_chunk(80.0, 1.0, 2));
    let at = |c: (i32, i32)| match c {
        (0, 0) => Some(west.clone()),
        (2, 0) => Some(east.clone()),
        _ => None,
    };
    let blend = Blend::around((1, 0), at).expect("old terrain in reach");
    let first = blend.near[0].1.edges[0].as_ref().expect("edge").biomes[0];
    // 128 quarts high from -64: old terrain from 0 to 255 only.
    let mut biomes = vec![9u16; 16 * 96];
    blend.bend_biomes([4, -16, 0], &mut biomes);
    let quart = |x: usize, y: i32, z: usize| biomes[((y + 16) as usize * 4 + z) * 4 + x];
    for z in 0..4 {
        let row: Vec<u16> = (0..4).map(|x| quart(x, 20, z)).collect();
        assert_eq!(row, [1, 1, first, 2], "row {z}");
        assert_eq!(quart(0, -1, z), 9, "under the old terrain");
        assert_eq!(quart(0, 63, z), 1);
        assert_eq!(quart(0, 64, z), 9, "above the old terrain");
    }
    let far = Blend::around((7, 0), |c| (c == (0, 0)).then(|| west.clone())).expect("old terrain in reach");
    let mut biomes = vec![9u16; 16];
    far.bend_biomes([28, 10, 0], &mut biomes);
    assert_eq!(biomes, [9; 16], "24 quarts away");
}

/// The game keeps its caves within 4 blocks of the old terrain and refuses them further, in the
/// chunks that touch it; a chunk that does not digs as usual.
#[test]
fn caves_next_to_old_terrain_stop_four_blocks_away() {
    let old = old_chunk(80.0, 1.0, 0);
    let blend = Blend::around((1, 0), |c| (c == (0, 0)).then(|| old.clone())).expect("old terrain in reach");
    let dug = |x: i32| (0..64).filter(|&i| blend.lets_carve(x, 20 + i, i % 16)).count();
    // The noise moves the limit by a few blocks.
    assert_eq!((dug(0), dug(12)), (64, 0));
    let further = Blend::around((2, 0), |c| (c == (0, 0)).then(|| old.clone())).expect("old terrain in reach");
    assert!((0..16).all(|x| further.lets_carve(x, 30, x)));
}

/// Columns facing old neighbours are not kept; the corner of the first quart as soon as one side
/// is new, the others only with everything around them new.
#[test]
fn edges_kept_are_those_facing_new_chunks() {
    let count = |new: NewSides| EDGES.iter().filter(|&&e| kept(e, new)).count();
    assert_eq!((count(0), count(0xff)), (0, 16));
    let of = |new: NewSides| -> Vec<(i32, i32)> { EDGES.into_iter().filter(|&e| kept(e, new)).collect() };
    assert_eq!(of(N), [(3, 0), (2, 0), (1, 0), (0, 0)]);
    assert_eq!(of(E), [(4, 3), (4, 2), (4, 1)]);
    assert_eq!(of(E | NE), [(4, 3), (4, 2), (4, 1), (4, 0)]);
    assert_eq!(of(S), [(0, 4), (1, 4), (2, 4), (3, 4)]);
    assert_eq!(of(SE), []);
    assert_eq!(of(NW), [(0, 0)]);
}

/// A saved list of heights is only taken whole: with another length the chunk counts as new.
#[test]
fn saved_heights_have_sixteen_values() {
    use rc_proto::nbt::Nbt;
    let data = |heights: Option<usize>| {
        let mut fields = vec![("min_section".into(), Nbt::Int(0)), ("max_section".into(), Nbt::Int(16))];
        if let Some(n) = heights {
            fields.push(("heights".into(), Nbt::List((0..n).map(|i| Nbt::Double(i as f64)).collect())));
        }
        Nbt::Compound(fields)
    };
    assert_eq!(OldTerrain::read(&data(None)).expect("bounds").heights, None);
    assert_eq!(OldTerrain::read(&data(Some(16))).expect("bounds").heights.expect("heights")[15], 15.0);
    assert_eq!(OldTerrain::read(&data(Some(15))), None);
    assert_eq!(OldTerrain::read(&Nbt::Compound(vec![("min_section".into(), Nbt::Int(0))])), None);
}

/// Surface, densities and biomes read from the blocks of an old chunk.
#[test]
fn edges_are_read_from_the_blocks() {
    let Some(w) = world_data() else { return };
    let b = &w.blocks;
    let blocks = EdgeBlocks::new(b);
    let (stone, grass, log) = (
        b.state_from_str("minecraft:stone").expect("stone"),
        b.state_from_str("minecraft:grass_block").expect("grass"),
        b.state_from_str("minecraft:oak_log").expect("log"),
    );
    let air = b.default_state(b.k.air);
    for (h, above, below) in
        [(56, -4.0, 0.266_666_68), (59, -4.0, 3.111_111_2), (60, -3.111_111_2, 4.0), (63, -0.266_666_68, 4.0)]
    {
        let mut c = DecoChunk::new(0, 0, -64, 384);
        for z in 0..16 {
            for x in 0..16 {
                for y in -64..320 {
                    let i = c.index(x, y, z);
                    // A trunk stands on the ground: neither surface nor ground.
                    c.blocks[i] = match y {
                        _ if y < h => stone,
                        _ if y == h => grass,
                        _ if y < h + 5 => log,
                        _ => air,
                    };
                }
            }
        }
        for (i, biome) in c.biomes.iter_mut().enumerate() {
            *biome = (i / 16) as u16;
        }
        let terrain = OldTerrain { min_section: 0, max_section: 16, heights: None };
        let old = OldChunk::read(terrain.clone(), &c, N, OldStage::Full, b, &blocks);
        assert_eq!(old.heights[..4], [h as f32; 4]);
        assert_eq!(old.heights[4], NO_HEIGHT);
        assert_eq!(old.heights().expect("computed")[0], h as f32);
        let edge = old.edges[0].as_ref().expect("north side");
        assert!(old.edges[4].is_none());
        // Cell of the surface, counted from the one above the bottom.
        let k = (h / 8 - 1) as usize;
        assert_eq!((edge.density[k + 1], edge.density[k]), (above, below), "height {h}");
        assert_eq!((edge.density[0], edge.density[k + 3]), (1.0, -1.0));
        assert_eq!((edge.biomes.len(), edge.biomes[0], edge.biomes[63]), (64, 16, 79));
        // Heights already saved are taken as they are.
        let saved = OldTerrain { heights: Some([70.0; 16]), ..terrain };
        assert_eq!(OldChunk::read(saved, &c, N, OldStage::Full, b, &blocks).heights, [70.0; 16]);
    }
}

/// Biomes of the sides of an old chunk: from its decoration on it gives those of its blocks, two
/// further on each axis, and past its side those of the other side; before that those of its cells.
#[test]
fn the_sides_of_an_old_chunk_give_their_biomes() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let blocks = EdgeBlocks::new(b);
    let mut c = DecoChunk::new(0, 0, 0, 16);
    for (i, biome) in c.biomes.iter_mut().enumerate() {
        *biome = 100 + (i % 4) as u16;
    }
    // The biome of a block is its x, plus 20 per layer.
    let each = (0..4096).map(|i| (i & 15) as u16 + 20 * (i >> 8) as u16).collect();
    c.block_biomes = vec![Some(crate::biome::SectionBiomes::Each(each))];
    let terrain = OldTerrain { min_section: 0, max_section: 1, heights: Some([4.0; 16]) };
    let of_blocks = ([42, 122, 202, 282], [41, 121, 201, 281]);
    for (stage, (near, far)) in [
        (OldStage::Full, of_blocks),
        (OldStage::Decorated, of_blocks),
        (OldStage::Undecorated, ([100; 4], [103; 4])),
    ] {
        let old = OldChunk::read(terrain.clone(), &c, W, stage, b, &blocks);
        assert_eq!(*old.edges[4].as_ref().expect("west side").biomes, near, "west, {stage:?}");
        let old = OldChunk::read(terrain.clone(), &c, E, stage, b, &blocks);
        assert_eq!(*old.edges[12].as_ref().expect("east side").biomes, far, "east, {stage:?}");
    }
}

/// The surface of an old chunk is looked for from its generation height map as long as it has one:
/// what was put above since does not count. A full chunk has none, nor one whose file lacks it.
#[test]
fn the_height_of_an_old_chunk_starts_from_its_generation_map() {
    let Some(w) = world_data() else { return };
    let b = &*w.blocks;
    let blocks = EdgeBlocks::new(b);
    let stone = b.default_state(b.block_id("stone").expect("stone"));
    let mut c = DecoChunk::new(0, 0, 0, 32);
    c.blocks.fill(b.default_state(b.k.air));
    for y in (0..11).chain([20]) {
        let i = c.index(0, y, 4);
        c.blocks[i] = stone;
    }
    c.heights[Hm::WorldSurfaceWg as usize] = [11; 256];
    let terrain = OldTerrain { min_section: 0, max_section: 2, heights: None };
    for (without, stage, height) in [
        (false, OldStage::Undecorated, 10.0),
        (false, OldStage::Decorated, 10.0),
        (false, OldStage::Full, 20.0),
        (true, OldStage::Decorated, 20.0),
        (true, OldStage::Undecorated, 20.0),
    ] {
        c.without_generation_surface = without;
        let old = OldChunk::read(terrain.clone(), &c, W, stage, b, &blocks);
        assert_eq!(old.heights[4], height, "{stage:?}, without its map {without}");
    }
}
