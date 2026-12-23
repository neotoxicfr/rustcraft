//! Chunks the integrated server holds around a point: loading level and generation status, for the
//! F3 view `visualize_chunks_on_server` (texts over the chunks and map of the F3 screen). The debug
//! screen asks for a square of chunks; the server answers at its next loop turn, and computes nothing
//! while nobody asks.
//!
//! The levels are those of the loading tickets (view distance), the simulation distance has no part
//! in them. The server generates a chunk in one go: the status of a chunk being made is the one its
//! level aims at, the only approximation here.

use std::sync::{Arc, Mutex};

use crate::prep::Status;
use crate::server::Server;

/// Level of a chunk loaded in full whose entities tick, and last level with a full chunk.
const ENTITY_TICKING: i32 = crate::mobs::spawn::ENTITY_TICKING;
pub const FULL: i32 = 33;
/// Last level at which the server holds something for a chunk.
const LAST: i32 = 44;

/// A chunk held by the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerChunk {
    /// Loading level: 31 ticking entities, 32 ticking blocks, 33 full, above on the way.
    pub level: i32,
    /// Generation status reached; `None`: not loaded yet.
    pub status: Option<Status>,
    /// Status kept in the chunk itself; `None`: no chunk yet.
    pub stored: Option<Status>,
}

/// Square of chunks around `center`.
pub struct ChunkView {
    pub center: (i32, i32),
    pub radius: i32,
    /// Row by row (z), then by x; `None`: the server holds nothing there.
    cells: Vec<Option<ServerChunk>>,
}

impl ChunkView {
    /// The square filled from `cell`.
    pub fn new(center: (i32, i32), radius: i32, mut cell: impl FnMut((i32, i32)) -> Option<ServerChunk>) -> ChunkView {
        let around = |c: i32| c - radius..=c + radius;
        let cells = around(center.1).flat_map(|z| around(center.0).map(move |x| (x, z))).map(&mut cell).collect();
        ChunkView { center, radius, cells }
    }

    pub fn get(&self, (x, z): (i32, i32)) -> Option<ServerChunk> {
        let side = 2 * self.radius + 1;
        let (column, row) = (x - self.center.0 + self.radius, z - self.center.1 + self.radius);
        let inside = (0..side).contains(&column) && (0..side).contains(&row);
        inside.then(|| self.cells[(row * side + column) as usize]).flatten()
    }
}

/// What the square is asked for: each use has its own request and its own answer.
#[derive(Clone, Copy, Debug)]
pub enum Use {
    /// Texts over the chunks around the camera.
    Labels,
    /// Map of the F3 screen, around the player.
    Map,
}

#[derive(Default)]
struct Exchange {
    /// Request the server has not picked up: dimension, center, radius.
    asked: Option<(String, (i32, i32), i32)>,
    /// Last answer and its dimension.
    answer: Option<(String, Arc<ChunkView>)>,
}

/// Exchange between the client's F3 screen and the integrated server.
#[derive(Default)]
pub struct DebugChunks(Mutex<[Exchange; 2]>);

impl DebugChunks {
    fn lock(&self) -> std::sync::MutexGuard<'_, [Exchange; 2]> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Client: asks for the chunks of `dim` within `radius` of `center`; the last answer stays until
    /// the next one.
    pub fn ask(&self, to: Use, dim: &str, center: (i32, i32), radius: i32) {
        self.lock()[to as usize].asked = Some((dim.to_owned(), center, radius));
    }

    /// Client: last answer for the dimension `dim`.
    pub fn answer(&self, to: Use, dim: &str) -> Option<Arc<ChunkView>> {
        self.lock()[to as usize].answer.as_ref().filter(|(d, _)| d == dim).map(|(_, view)| view.clone())
    }

    /// Client: forgets the last answer (a new snapshot shows nothing of the server until it answers).
    pub fn forget(&self, to: Use) {
        self.lock()[to as usize].answer = None;
    }
}

impl Server {
    /// Answers to the F3 screen, once per loop turn while it asks.
    pub(crate) fn debug_chunks_tick(&self) {
        for to in [Use::Labels, Use::Map] {
            let asked = self.debug_chunks.lock()[to as usize].asked.take();
            // Another dimension, during a change: no answer, the client asks again.
            let Some((dim, center, radius)) = asked.filter(|a| a.0 == self.dim.name) else { continue };
            let squares = self.loading_squares();
            let view = ChunkView::new(center, radius, |c| self.held_chunk(&squares, c));
            self.debug_chunks.lock()[to as usize].answer = Some((dim, Arc::new(view)));
        }
    }

    /// Squares (center, Chebyshev radius) filled at level 31 by the players' loading tickets, view
    /// distance wide, and by the force-loaded chunks.
    pub(crate) fn loading_squares(&self) -> Vec<((i32, i32), i32)> {
        let view = self.ticket_view();
        let players = self.sim_centers();
        let players = players.iter().map(|&c| (c, view));
        players.chain(self.cmd.forced.iter().map(|&c| (c, 0))).collect()
    }

    /// Loading level of chunk `c`: 31 in one of the `squares`, one more per chunk away, or what the
    /// other tickets give (pearls, portals, dragon fight).
    fn loading_level(&self, squares: &[((i32, i32), i32)], c: (i32, i32)) -> i32 {
        let beyond = |&((x, z), radius): &((i32, i32), i32)| ((x - c.0).abs().max((z - c.1).abs()) - radius).max(0);
        let nearest = squares.iter().map(beyond).min();
        nearest.map_or(i32::MAX, |d| ENTITY_TICKING + d).min(self.ticket_level(c))
    }

    fn held_chunk(&self, squares: &[((i32, i32), i32)], c: (i32, i32)) -> Option<ServerChunk> {
        let level = self.loading_level(squares, c);
        if level > LAST {
            return None;
        }
        let aimed = Status::around_full((level - FULL).max(0));
        let in_memory = matches!(self.chunks.get(&c), Some(Some(_)));
        let (status, stored) = match (in_memory, level <= FULL) {
            (true, full) => (if full { Some(Status::Full) } else { aimed }, Some(Status::Full)),
            (false, true) => (None, None),
            (false, false) => (aimed, aimed),
        };
        Some(ServerChunk { level, status, stored })
    }

    /// Counts of the F3 line "Chunks[S]": chunks held, then entities known, entities visible,
    /// sections holding some, chunks whose entities are loaded, chunks where they are visible, and
    /// two queues always empty here (entities are read and put away within the tick).
    pub(crate) fn chunk_source_counts(&self) -> [usize; 8] {
        let squares = self.loading_squares();
        let mut held = hashbrown::HashSet::new();
        for &((x, z), radius) in &squares {
            let reach = radius + LAST - ENTITY_TICKING;
            held.extend((x - reach..=x + reach).flat_map(|x| (z - reach..=z + reach).map(move |z| (x, z))));
        }
        let entities = self.entities_with_players();
        let sections: hashbrown::HashSet<[i32; 3]> =
            entities.iter().map(|&e| self.e_pos(e).map(|v| (v.floor() as i32) >> 4)).collect();
        let loaded = || self.chunks.iter().filter(|(_, chunk)| chunk.is_some()).map(|(&c, _)| c);
        let visible = loaded().filter(|&c| self.loading_level(&squares, c) <= FULL).count();
        [held.len(), entities.len(), entities.len(), sections.len(), loaded().count(), visible, 0, 0]
    }
}
