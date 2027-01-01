//! F3 view and line of the chunks the integrated server holds (`debug_chunks.rs`), on a fresh flat
//! world. Expected values from the game's rules.

use crate::debug_chunks::{ChunkView, ServerChunk, Use};
use crate::prep::Status;
use crate::tests_debug_report::{cmd, open};

/// Levels for a view of 4 chunks: 31 up to the view, one more per chunk away, nothing past 44; a chunk
/// forced far from the player starts again from 31. Statuses: full where a full chunk is in memory,
/// not loaded yet where one is missing, the status aimed at further out.
#[test]
fn server_chunk_levels_follow_the_view() {
    let mut w = open("m29-levels");
    let p = &mut w.p;
    p.s.view = 4;
    assert_eq!(p.s.ticket_view(), 4);
    cmd(p, "forceload add 1600 0");
    let chunks = p.s.debug_chunks.clone();
    let dim = p.s.dim.name.clone();
    chunks.ask(Use::Map, &dim, (0, 0), 101);
    assert!(chunks.answer(Use::Map, &dim).is_none(), "nothing before the server's turn");
    p.s.debug_chunks_tick();
    let view = chunks.answer(Use::Map, &dim).expect("answer");
    let level = |x: i32| view.get((x, 0)).map(|c| c.level);
    assert_eq!([0, 4, 5, 6, 7, 17, 18].map(level), [Some(31), Some(31), Some(32), Some(33), Some(34), Some(44), None]);
    assert_eq!(level(-18), None);
    assert_eq!([100, 101, 87, 86].map(level), [Some(31), Some(32), Some(44), None], "forced chunk");
    let chunk = |level, status, stored| Some(ServerChunk { level, status, stored });
    let full = Some(Status::Full);
    assert_eq!(view.get((1, 1)), chunk(31, full, full), "loaded by the test");
    assert_eq!(view.get((3, 0)), chunk(31, None, None), "not loaded yet");
    let aimed = |x: i32| view.get((x, 0)).and_then(|c| c.status);
    assert_eq!(
        [7, 8, 9, 10, 17].map(aimed),
        [Status::InitializeLight, Status::Terrain, Status::NoiseBiomes, Status::StructureStarts, Status::StructureStarts]
            .map(Some)
    );
    // The other use and another dimension have their own answer.
    assert!(chunks.answer(Use::Labels, &dim).is_none() && chunks.answer(Use::Map, "minecraft:the_end").is_none());
    chunks.forget(Use::Map);
    p.s.debug_chunks_tick();
    assert!(chunks.answer(Use::Map, &dim).is_none(), "answered once per request");
}

/// Cells of a square: read by chunk, nothing outside it.
#[test]
fn chunk_view_reads_its_square() {
    let cell = |(x, z): (i32, i32)| Some(ServerChunk { level: 100 * x + z, status: None, stored: None });
    let view = ChunkView::new((5, -3), 2, cell);
    assert_eq!(view.get((3, -5)).map(|c| c.level), Some(295));
    assert_eq!(view.get((7, -1)).map(|c| c.level), Some(699));
    assert_eq!((view.get((8, -1)), view.get((3, 0))), (None, None));
}

/// "Chunks[S]" counts, given only when asked for: the chunks held around a player seeing 4 chunks
/// (17 chunks each way), the player and two creatures in two sections, the nine chunks in memory.
#[test]
fn chunk_source_counts_only_when_asked() {
    let mut w = open("m29-sources");
    let p = &mut w.p;
    p.s.view = 4;
    for pos in ["3 -60 3", "20 -60 3"] {
        cmd(p, &format!("summon minecraft:pig {pos} {{NoAI:1b}}"));
    }
    let (report, dim) = (p.s.debug_report.clone(), p.s.dim.name.clone());
    let mut asked = |sources| {
        report.request(&dim, [0, -60, 0], sources);
        p.s.debug_report_tick();
        report.request(&dim, [0, -60, 0], sources).expect("answer").sources
    };
    assert_eq!(asked(false), None);
    assert_eq!(asked(true), Some([35 * 35, 3, 3, 2, 9, 9, 0, 0]));
}
