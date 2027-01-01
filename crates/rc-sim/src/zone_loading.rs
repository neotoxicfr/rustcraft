//! Chunks loaded around the players without being sent to them.
//!
//! The game loads a square around each player, by the view distance of the server, and sends each
//! client a disc of it by its own view distance (`server::in_sent_view`). Everything that lives
//! (redstone, crops, animals) asks for loaded chunks: with the disc alone, the corners of the
//! square stood still until the player went there, and a guest had the zone of its own view.
//! `docs/specs/integrated-server.md`, § 3.4.

use crate::blocks::ticks::chunk_and_neighbours;
use crate::server::{Server, in_sent_view};

type Pos = (i32, i32);

/// Most chunks asked for at once, and at most once per tick: their reading stays short on the
/// server's thread, and a chunk to be shown, if it must be generated, waits for few others.
const LOT: usize = 16;

/// What the tickets of a player still have to load.
#[derive(Default)]
pub(crate) struct ZoneLoading {
    /// Centre, radius and chunk map (`Server::chunk_map_swaps`) that `missing` was listed for.
    listed_for: Option<(Pos, i32, u64)>,
    /// Chunks of the square that were not in the map, from the farthest to the nearest.
    missing: Vec<Pos>,
    /// Last chunks asked for.
    asked: Vec<Pos>,
}

/// The square around each player is loaded (`RUSTCRAFT_OPT_LOADED_SQUARE`; `0`: the chunks sent to
/// the clients alone, to measure what the others cost).
pub(crate) fn loaded_square_on() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_LOADED_SQUARE")
}

impl Server {
    /// Half-side of the square of chunks that must be loaded around a player: those whose blocks
    /// tick and their neighbours, without which none ticks. The game's square is view + 2, larger
    /// when the simulation distance is the shorter one; nothing lives in the difference.
    pub(crate) fn loaded_radius(&self) -> i32 {
        self.block_ticking_radius() + 1
    }

    /// Chunk `p` is in the square kept loaded around a player standing in chunk `center`.
    pub(crate) fn in_loaded_square(&self, center: Pos, p: Pos) -> bool {
        let gap = p.0.abs_diff(center.0).max(p.1.abs_diff(center.1));
        loaded_square_on() && gap <= self.loaded_radius().unsigned_abs()
    }

    /// Chunk `p` is sent to a player in chunk `center` of view distance `view`, touches one that is
    /// (which leaves once its neighbours are there), or is in its loaded square.
    pub(crate) fn wanted_from(&self, center: Pos, view: i32, p: Pos) -> bool {
        in_sent_view(center, view, p)
            || self.in_loaded_square(center, p)
            || loaded_square_on() && chunk_and_neighbours(p).any(|a| in_sent_view(center, view, a))
    }

    /// Loads the next chunks the current player's tickets hold, the nearest first, after those its
    /// client waits for. To be called once per tick, after `send_chunks`.
    pub(crate) fn load_zone(&mut self) {
        if !loaded_square_on() || !self.loads_chunks() || !self.player_stands_here() {
            return;
        }
        // The host's queue is asked for at once and holds what has not arrived yet. A guest's also
        // holds what its connection has not taken: that must not hold back its zone, whose nearest
        // chunks are those of its view.
        let guest = self.lan.as_ref().is_some_and(|l| l.active.is_some());
        if !guest && !self.queue.is_empty() {
            return;
        }
        if let Some(g) = &self.generator
            && self.zone_loading.asked.iter().any(|p| g.pending.contains(p))
        {
            return;
        }
        let (center, radius) = (self.chunk_pos(), self.loaded_radius());
        let listed_for = Some((center, radius, self.chunk_map_swaps));
        if self.zone_loading.listed_for != listed_for {
            self.zone_loading.listed_for = listed_for;
            self.zone_loading.missing = self.missing_in_square(center, radius);
        }
        let zone = &mut self.zone_loading;
        zone.asked.clear();
        while zone.asked.len() < LOT
            && let Some(p) = zone.missing.pop()
        {
            // Asked for by something else since the listing.
            if !self.chunks.contains_key(&p) {
                zone.asked.push(p);
            }
        }
        if zone.asked.is_empty() {
            return;
        }
        let lot = std::mem::take(&mut zone.asked);
        self.ensure_loaded(&lot);
        self.zone_loading.asked = lot;
    }

    /// Chunks of the square of `radius` around `center` that are not in the map, from the farthest
    /// to the nearest.
    fn missing_in_square(&self, (cx, cz): Pos, radius: i32) -> Vec<Pos> {
        let mut missing: Vec<Pos> = (cx - radius..=cx + radius)
            .flat_map(|x| (cz - radius..=cz + radius).map(move |z| (x, z)))
            .filter(|p| !self.chunks.contains_key(p))
            .collect();
        missing.sort_by_key(|&(x, z)| std::cmp::Reverse((x - cx).pow(2) + (z - cz).pow(2)));
        missing
    }

    /// Loaded chunks of this world where something lives: scheduled ticks and block entities, random
    /// ticks, entities (performance log).
    pub(crate) fn living_chunks(&self) -> [usize; 3] {
        let centers = self.sim_centers();
        let loaded = |p: &Pos| self.chunks.get(p).is_some_and(Option::is_some);
        let [mut blocks, mut random, mut entities] = [0; 3];
        for &p in self.chunks.keys().filter(|p| loaded(p)) {
            entities += usize::from(self.entities_tick_in(p));
            let (ticks_blocks, ticks_randomly) =
                (self.chunk_simulated(p, &centers), self.chunk_entity_ticking(p, &centers));
            if (ticks_blocks || ticks_randomly) && chunk_and_neighbours(p).all(|n| loaded(&n)) {
                blocks += usize::from(ticks_blocks);
                random += usize::from(ticks_randomly);
            }
        }
        [blocks, random, entities]
    }
}
