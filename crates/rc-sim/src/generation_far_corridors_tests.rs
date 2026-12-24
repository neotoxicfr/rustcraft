//! A spider corridor of a mineshaft that crosses two chunks, both far from its starting chunk: its
//! only spawner is placed with the first one, the world is closed, and the second chunk is
//! decorated by the next opening (new generation thread, start computed again without the flag).
//! The flag must come back from the starting chunk, whatever that chunk was when the spawner was
//! placed. The whole production path is used: generation thread, server, save, region files. Fresh
//! world with structures: the 26.3 data cache and the client jar are required.

use rc_worldgen::chunkgen::DimGen;
use rc_worldgen::structure::Piece;
use rc_worldgen::structure_coded::CodedPiece;
use rc_worldgen::template::BBox;

use super::far_pieces_tests::{worker_on, world};
use crate::server::Server;

pub(super) type Pos = (i32, i32);

fn distance(a: Pos, b: Pos) -> i32 {
    (a.0 - b.0).abs().max((a.1 - b.1).abs())
}

/// A spider corridor over exactly two chunks.
pub(super) struct TwoChunkCorridor {
    pub(super) start: Pos,
    pub(super) bbox: BBox,
    pub(super) chunks: [Pos; 2],
    /// Chunk to make full so that one of `chunks` is decorated and not the other (a full chunk
    /// decorates its 3 × 3): one step beyond it, along the corridor.
    pub(super) beyond: [Pos; 2],
    /// Chunk to make full so that the starting chunk receives its terrain only (two steps away from
    /// it), on the side away from the corridor.
    beside_start: Pos,
}

impl TwoChunkCorridor {
    /// `None` unless both chunks of the corridor are far enough from the starting chunk for it to
    /// stay without terrain while they are decorated, and out of reach of `beside_start`.
    fn new(start: Pos, bbox: BBox) -> Option<Self> {
        let a = (bbox.min[0] >> 4, bbox.min[2] >> 4);
        let b = (bbox.max[0] >> 4, bbox.max[2] >> 4);
        let step = (b.0 - a.0, b.1 - a.1);
        if step != (1, 0) && step != (0, 1) {
            return None;
        }
        let beyond = [(a.0 - step.0, a.1 - step.1), (b.0 + step.0, b.1 + step.1)];
        let away = |s: i32, c: i32| if c > s { s - 2 } else { s + 2 };
        let beside_start = (away(start.0, a.0), away(start.1, a.1));
        let far = beyond.iter().all(|&p| distance(p, start) >= 3) && [a, b].iter().all(|&p| distance(p, beside_start) >= 2);
        far.then_some(TwoChunkCorridor { start, bbox, chunks: [a, b], beyond, beside_start })
    }

    fn placed(&self, dg: &DimGen) -> bool {
        self.chunks.iter().any(|&c| dg.spider_corridor_over(self.start, c, true))
    }

    /// Cave spider spawners in the corridor, once both its chunks are full on the server.
    fn spawners(&self, s: &Server) -> usize {
        let (lo, hi) = (self.bbox.min, self.bbox.max);
        let mut n = 0;
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let state = s.state_at([x, y, z]).expect("corridor loaded");
                    n += usize::from(s.data.block_of(state).is_some_and(|b| b.name == "minecraft:spawner"));
                }
            }
        }
        n
    }
}

/// The first corridor near the origin each of whose two chunks receives a spawner when it is the only one
/// decorated: the second would receive one more if the first one's was forgotten.
pub(super) fn corridor_with_a_spawner_from_either_end(dir: &std::path::Path) -> TwoChunkCorridor {
    let (mut one, _rx1) = worker_on(dir);
    let (mut other, _rx2) = worker_on(dir);
    let dg = one.dg.clone();
    for start in (-40..=40).flat_map(|x| (-40..=40).map(move |z| (x, z))) {
        for st in dg.structure_starts(start.0, start.1).iter() {
            for p in &st.pieces {
                let Piece::Coded { bbox, data, .. } = p else { continue };
                if !matches!(&**data, CodedPiece::MsCorridor { spider: true, .. }) {
                    continue;
                }
                let Some(c) = TwoChunkCorridor::new(start, *bbox) else { continue };
                one.process(&[c.beyond[0]]);
                if !c.placed(&one.dg) {
                    continue;
                }
                other.process(&[c.beyond[1]]);
                if c.placed(&other.dg) {
                    return c;
                }
            }
        }
    }
    panic!("no spider corridor over two chunks far from its starting chunk");
}

/// One spawner in the corridor, whatever its starting chunk was when the first of its two chunks
/// was decorated: nothing generated, proto-chunk in memory, proto-chunk on disk only, or full
/// chunk of the server. Before: two of them in every case (the start's compound was only read back
/// for the 3 × 3 chunks of a decoration, and only written there or in a full chunk).
#[test]
fn spider_corridor_far_from_its_start_keeps_one_spawner_after_a_restart() {
    let Some((s, dir)) = world("corridor") else { return };
    drop(s);
    let c = corridor_with_a_spawner_from_either_end(&dir);
    let [first, second] = c.beyond;
    // Each case: the chunks made full, one after the other, in each opening of the world.
    let cases: [(&str, Vec<Vec<Pos>>); 4] = [
        ("start not generated", vec![vec![first]]),
        ("start held as a proto-chunk", vec![vec![c.beside_start, first]]),
        ("start as a proto-chunk on disk", vec![vec![c.beside_start], vec![first]]),
        ("start full on the server", vec![vec![c.start, first]]),
    ];
    let mut counts = Vec::new();
    for (i, (name, openings)) in cases.into_iter().enumerate() {
        let (created, dir) = world(&format!("corridor-{i}")).expect("same data");
        let data = created.data.clone();
        drop(created);
        for list in openings {
            let mut s = crate::portal_tests::open_world(&dir, data.clone());
            for p in list {
                s.load_now(&[p]);
            }
            s.save(true);
        }
        let mut s = crate::portal_tests::open_world(&dir, data);
        s.load_now(&[second]);
        s.load_now(&c.chunks);
        counts.push((name, c.spawners(&s)));
    }
    let what = format!("spawners of the corridor {:?}, born in chunk {:?}", c.bbox, c.start);
    assert!(counts.iter().all(|&(_, n)| n == 1), "{what}: {counts:?}");
}
