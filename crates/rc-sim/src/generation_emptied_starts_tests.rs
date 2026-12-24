//! The start cache of the generator empties when it is full, whoever fills it. A spider corridor
//! whose spawner is placed must not place a second one in its next chunk because its start was
//! computed again meanwhile. Same corridor as `generation_far_corridors_tests.rs`, in one opening of
//! the world: the 26.3 data cache and the client jar are required.

use std::sync::Arc;

use super::far_corridors_tests::{Pos, TwoChunkCorridor, corridor_with_a_spawner_from_either_end};
use super::far_pieces_tests::{worker_on, world};

/// Spawners placed in the corridor, read in the blocks the worker holds.
fn spawners(w: &super::Worker, c: &TwoChunkCorridor) -> usize {
    let b = &w.dg.blocks;
    let spawner = b.default_state(b.block_id("spawner").expect("spawner"));
    let (lo, hi) = (c.bbox.min, c.bbox.max);
    let in_chunk = |p: Pos| {
        let chunk = &w.map.get(&p).expect("corridor held").c;
        let mut n = 0;
        for x in lo[0].max(p.0 * 16)..=hi[0].min(p.0 * 16 + 15) {
            for z in lo[2].max(p.1 * 16)..=hi[2].min(p.1 * 16 + 15) {
                n += (lo[1]..=hi[1]).filter(|&y| chunk.blocks[chunk.index(x, y, z)] == spawner).count();
            }
        }
        n
    };
    c.chunks.iter().map(|&p| in_chunk(p)).sum()
}

/// The start cache emptied at each insertion (another task's work, here made constant), the two
/// chunks of the corridor decorated one after the other: one spawner, whatever the starting chunk
/// is, nothing yet or a full chunk already handed to the server (which alone knows of the spawner).
/// The same when a reload of the data packs builds the generator again between the two. Fails on the
/// code before with a full starting chunk: two spawners.
#[test]
fn a_far_corridor_keeps_one_spawner_while_the_start_cache_empties() {
    let Some((s, dir)) = world("emptied-starts") else { return };
    drop(s);
    let c = corridor_with_a_spawner_from_either_end(&dir);
    let mut counts = Vec::new();
    for (start_full, reloaded) in [(false, false), (true, false), (true, true)] {
        let (mut w, _rx) = worker_on(&dir);
        let dg = Arc::get_mut(&mut w.dg).expect("a generator of its own");
        let starts = Arc::get_mut(dg.structures.as_mut().expect("structures")).expect("starts of its own");
        // One table: any insertion empties the whole cache.
        starts.reset_start_cache(false);
        starts.set_start_table_capacity(0);
        if start_full {
            w.process(&[c.start]);
        }
        for (k, p) in c.beyond.into_iter().enumerate() {
            if reloaded && k == 1 {
                let packs = w.setup.packs.clone();
                w.rebuild_under(packs, &super::ThreadGenerator::default());
            }
            w.process(&[p]);
        }
        assert!(reloaded || w.dg.structures.as_ref().is_some_and(|sg| sg.starts_clears() > 0), "never emptied");
        counts.push((start_full, reloaded, spawners(&w, &c)));
    }
    assert_eq!(counts, [(false, false, 1), (true, false, 1), (true, true, 1)], "corridor {:?} of {:?}", c.bbox, c.start);
}
