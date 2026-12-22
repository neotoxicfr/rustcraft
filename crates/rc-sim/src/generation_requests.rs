//! Chunks asked of the generation thread and not started yet.
//!
//! The list is shared: the server adds, reorders and withdraws, the thread takes one batch at a
//! time. Like the game, whose generation follows the tickets of its chunks: the nearest to a player
//! first, a chunk not started given up once no player's view and no ticket holds it any more, the
//! chunks the server's thread waits for ahead of all, and at closing nothing but the work under
//! way finished.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hashbrown::HashSet;

use super::Gen;
use crate::mobs::spawn::PerPlayer;
use crate::server::{Server, in_sent_view};

type Pos = (i32, i32);

/// Level up to which a ticket keeps a chunk loaded complete, hence generated.
const LOADED_LEVEL: i32 = 33;

/// Switches of the request list, read when a dimension's generator starts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RequestPaths {
    /// Requests sorted by distance to the players when these move, those nothing holds any more given
    /// up (`RUSTCRAFT_OPT_GENERATION_FOLLOWS_PLAYERS`; `0`: every request made, in the order received).
    pub(crate) follow_players: bool,
    /// The chunks the server's thread waits for pass ahead, in batches of their own
    /// (`RUSTCRAFT_OPT_GENERATION_AWAITED_FIRST`; `0`: behind every earlier request).
    pub(crate) awaited_first: bool,
    /// Closing the world gives up the requests not started (`RUSTCRAFT_OPT_GENERATION_ABANDONED_AT_CLOSE`;
    /// `0`: all of them made before the world closes).
    pub(crate) abandoned_at_close: bool,
    /// The 3 × 3 chunks around a player make a batch of their own, smaller hence back sooner
    /// (`RUSTCRAFT_OPT_GENERATION_PLAYER_SQUARE_APART`, off until measured).
    pub(crate) player_square_apart: bool,
}

impl RequestPaths {
    pub(super) fn from_switches() -> RequestPaths {
        RequestPaths {
            follow_players: rc_data::opt_switch!("RUSTCRAFT_OPT_GENERATION_FOLLOWS_PLAYERS"),
            awaited_first: rc_data::opt_switch!("RUSTCRAFT_OPT_GENERATION_AWAITED_FIRST"),
            abandoned_at_close: rc_data::opt_switch!("RUSTCRAFT_OPT_GENERATION_ABANDONED_AT_CLOSE"),
            player_square_apart: rc_data::opt_switch!("RUSTCRAFT_OPT_GENERATION_PLAYER_SQUARE_APART", default_off),
        }
    }
}

#[derive(Default)]
struct Waiting {
    /// Awaited by the server's thread, in the order asked.
    awaited: VecDeque<Pos>,
    /// The others, in the order asked or, once a player moved, by distance.
    others: VecDeque<Pos>,
    /// Chunks of the players of that world, noted when they move.
    players: PerPlayer<Pos>,
    /// `others` no longer goes from the nearest to the farthest.
    unsorted: bool,
}

impl Waiting {
    /// Squared distance of chunk `p` to the nearest player.
    fn distance(players: &[Pos], p: Pos) -> i64 {
        let squared = |a: i32, b: i32| (i64::from(a) - i64::from(b)).pow(2);
        players.iter().map(|c| squared(p.0, c.0) + squared(p.1, c.1)).min().unwrap_or(0)
    }
}

/// The request list, held by the server and by the generation thread.
#[derive(Clone, Default)]
pub(super) struct Requests(Arc<Mutex<Waiting>>);

impl Requests {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn add(&self, list: Vec<Pos>, awaited: bool) {
        let mut w = self.lock();
        if awaited {
            w.awaited.extend(list);
        } else {
            // Alone, a request keeps its own order: it was made from the nearest to the farthest.
            w.unsorted |= !w.others.is_empty();
            w.others.extend(list);
        }
    }

    /// The chunks of `list` still waiting pass among the awaited ones, in the order they were in.
    fn pass_ahead(&self, list: &[Pos]) {
        let list: HashSet<Pos> = list.iter().copied().collect();
        let w = &mut *self.lock();
        let (awaited, others) = (&mut w.awaited, &mut w.others);
        others.retain(|p| {
            let ahead = list.contains(p);
            if ahead {
                awaited.push_back(*p);
            }
            !ahead
        });
    }

    /// The players now stand in chunks `players`: the requests `held` refuses leave the list
    /// (returned), the others will be taken from the nearest to a player to the farthest.
    fn follow(&self, players: PerPlayer<Pos>, held: impl Fn(Pos) -> bool) -> Vec<Pos> {
        let mut w = self.lock();
        let mut given_up = Vec::new();
        w.others.retain(|&p| {
            let kept = held(p);
            if !kept {
                given_up.push(p);
            }
            kept
        });
        w.players = players;
        w.unsorted = !w.others.is_empty();
        given_up
    }

    /// The next chunks to make, `most` at most; empty: nothing waits.
    pub(super) fn next_batch(&self, most: usize, paths: RequestPaths) -> Vec<Pos> {
        let w = &mut *self.lock();
        if !w.awaited.is_empty() {
            // Never filled up with other chunks: the server's thread waits for the whole batch.
            let n = w.awaited.len().min(most);
            return w.awaited.drain(..n).collect();
        }
        let players = &w.players;
        if std::mem::take(&mut w.unsorted) && !players.is_empty() {
            // Stable: at equal distance, the order asked.
            w.others.make_contiguous().sort_by_cached_key(|&p| Waiting::distance(players, p));
        }
        let mut n = w.others.len().min(most);
        if paths.player_square_apart && !players.is_empty() {
            let square = w.others.iter().take(n).take_while(|&&p| Waiting::distance(players, p) <= 2).count();
            if square > 0 {
                n = square;
            }
        }
        w.others.drain(..n).collect()
    }

    /// Every request not started is given up; returns their number.
    fn clear(&self) -> usize {
        let w = &mut *self.lock();
        let n = w.awaited.len() + w.others.len();
        w.awaited.clear();
        w.others.clear();
        n
    }

    fn is_empty(&self) -> bool {
        let w = self.lock();
        w.awaited.is_empty() && w.others.is_empty()
    }
}

impl Gen {
    /// A chunk whose request was given up before it started, and not made since.
    pub(crate) fn gave_up(&self, p: Pos) -> bool {
        self.given_up.contains(&p)
    }

    /// Closing: the requests not started are given up and the thread told to end, without waiting for
    /// it (`Gen::stop` does); returns their number.
    fn abandon(&mut self) -> usize {
        if !self.paths.abandoned_at_close {
            return 0;
        }
        self.tx = None;
        self.requests.clear()
    }
}

impl Server {
    /// Chunks loaded like `ensure_loaded`, those to generate ahead of every other request: the
    /// server's thread waits for them, or something needs them before the view.
    pub(crate) fn request_ahead(&mut self, list: &[Pos]) {
        if let Some(g) = self.generator.as_mut().filter(|g| g.paths.awaited_first) {
            if list.iter().any(|p| g.pending.contains(p)) {
                g.requests.pass_ahead(list);
            }
            g.requesting_awaited = true;
        }
        self.ensure_loaded(list);
        if let Some(g) = &mut self.generator {
            g.requesting_awaited = false;
        }
    }

    /// The players of the world the server works in who load chunks, the host or a guest installed
    /// or not: chunk they stand in, view distance.
    fn loading_views(&self) -> PerPlayer<(Pos, i32)> {
        let mut views = PerPlayer::new();
        // The world each client shows, not `stands_here`, which says nobody does during a muted visit.
        if self.current_player_holds_tickets() && self.client_world == self.dim.name {
            views.push((self.chunk_pos(), self.view));
        }
        let others = self.kept_players().map(|(_, c)| c);
        views.extend(
            others
                .filter(|c| c.client_world == self.dim.name && self.holds_tickets(c.game_mode, &c.vit))
                .map(|c| (((c.pos[0].floor() as i32) >> 4, (c.pos[2].floor() as i32) >> 4), c.view)),
        );
        views
    }

    /// Something other than a player's view keeps chunk `p` loaded: a forced chunk, a portal's
    /// arrival (its ticket placed this very tick included), a flying pearl, the dragon fight.
    fn held_by_a_ticket(&self, p: Pos) -> bool {
        self.forced_near(p, 2) || self.portal_tickets.keeps_loaded(p) || self.ticket_level(p) <= LOADED_LEVEL
    }

    /// A player of this world changed chunk, view distance or world, or left: the requests not started
    /// that nobody sees any more and no ticket holds are given up, the others are taken by distance to
    /// the players. A chunk already started is finished.
    pub(crate) fn generation_follows_players(&mut self) {
        let Some(g) = self.generator.as_ref().filter(|g| g.paths.follow_players) else { return };
        let views = self.loading_views();
        let given_up = g.requests.follow(views.iter().map(|v| v.0).collect(), |p| {
            views.iter().any(|&(center, view)| in_sent_view(center, view, p)) || self.held_by_a_ticket(p)
        });
        if given_up.is_empty() {
            return;
        }
        // Out of the map too: a chunk left there would pass for missing, never asked for again.
        for p in &given_up {
            self.chunks.remove(p);
        }
        self.chunk_map_swaps += 1;
        if let Some(g) = &mut self.generator {
            for p in given_up {
                g.pending.remove(&p);
                g.given_up.insert(p);
            }
        }
    }

    /// Like [`Server::generation_follows_players`] for world `name`, which a player just left.
    pub(crate) fn generation_follows_players_left_in(&mut self, name: &str) {
        let generator = if self.dim.name == name {
            self.generator.as_ref()
        } else {
            self.dims.parked.iter().find(|w| w.dim.name == name).and_then(|w| w.generator.as_ref())
        };
        // Most of the time nothing waits there: the worlds are not swapped for that.
        if generator.is_some_and(|g| g.paths.follow_players && !g.requests.is_empty()) {
            self.in_world(name, Server::generation_follows_players);
        }
    }

    /// The chunks of `list` to read from disk: neither loaded nor requested. Those given up before
    /// their generation started are not among them, they go back to the generator as they are: their
    /// files were read the first time and their entities live since, a second read would double them.
    pub(crate) fn chunks_to_read(&mut self, list: &[Pos]) -> Vec<Pos> {
        let (mut to_read, mut again) = (Vec::new(), Vec::new());
        for &p in list {
            if self.chunks.contains_key(&p) {
                continue;
            }
            if self.generator.as_mut().is_some_and(|g| g.given_up.remove(&p)) {
                self.chunks.insert(p, None);
                again.push(p);
            } else {
                to_read.push(p);
            }
        }
        if !again.is_empty() {
            // Before the request, like the first time (`adopt_read`).
            self.send_block_changes_to_generator();
            if let Some(g) = &mut self.generator {
                g.want(again);
            }
        }
        to_read
    }

    /// The generator is gone (stopped, or impossible): the chunks it had given up count as
    /// missing, like those it never returned.
    pub(super) fn forget_generator(&mut self) {
        for p in self.generator.take().into_iter().flat_map(|g| g.given_up) {
            self.chunks.entry(p).or_insert(None);
        }
        if crate::mem_stats::enabled() {
            crate::mem_stats::forget_gen(&self.dim.name);
        }
    }

    /// Closing, like the game, which lets go of every chunk before it waits for the work under
    /// way: the requests not started are given up in every world at once, so that no generator goes
    /// on while another ends. Returns their number.
    pub(crate) fn abandon_generation(&mut self) -> usize {
        let parked = self.dims.parked.iter_mut().filter_map(|w| w.generator.as_mut());
        parked.chain(self.generator.as_mut()).map(Gen::abandon).sum()
    }
}

#[cfg(test)]
#[path = "generation_requests_tests.rs"]
mod tests;
