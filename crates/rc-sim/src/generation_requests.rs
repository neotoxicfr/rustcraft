//! Chunks asked of the generation thread and not started yet.
//!
//! The list is shared: the server adds, reorders and withdraws, the thread takes one batch at a
//! time. Like the game, whose generation follows the tickets of its chunks: the chunks the server's
//! thread waits for ahead of all; then those a ticket of their own holds (forced chunk, portal
//! arrival, flying pearl, dragon fight), which in the game start at once while the players' views go
//! through a queue sorted by distance, a few chunks at a time; then the views, by square rings from
//! the nearest to a player. A chunk not started is given up once no player's view and no ticket holds it any
//! more, and at closing nothing but the work under way is finished.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hashbrown::HashSet;

use super::Gen;
use crate::mobs::spawn::PerPlayer;
use crate::server::{Server, in_sent_view};

type Pos = (i32, i32);

/// Level up to which a ticket keeps a chunk loaded complete, hence generated.
const LOADED_LEVEL: i32 = 33;

/// Making a chunk relies on those up to this many chunks away on each axis: 8 for the structure
/// starts, then 1 each for the terrain, the decoration and the light.
const WORK_RADIUS: u32 = 11;

/// Switches of the request list, read when a dimension's generator starts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RequestPaths {
    /// Requests held by a ticket first, the others sorted by distance to the players when these move,
    /// those nothing holds any more given up (`RUSTCRAFT_OPT_GENERATION_FOLLOWS_PLAYERS`; `0`: every
    /// request made, in the order received).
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

/// What keeps a request in the list, from the first served to the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rank {
    /// The server's thread waits for the chunk.
    Awaited,
    /// A ticket other than a player's view holds it.
    Ticket,
    /// A player's view alone, or nothing known.
    View,
}

#[derive(Default)]
struct Waiting {
    /// Awaited by the server's thread, in the order asked.
    awaited: VecDeque<Pos>,
    /// Held by a ticket, in the order asked: however far from the players and however fast these
    /// move, each one's turn comes.
    ticketed: VecDeque<Pos>,
    /// The others, in the order asked or, once the players are known, by distance.
    others: VecDeque<Pos>,
    /// Chunks of the players of that world, noted when they move.
    players: PerPlayer<Pos>,
    /// `others` no longer goes from the nearest to the farthest.
    unsorted: bool,
    /// Every batch taken, in order.
    #[cfg(test)]
    taken: Vec<Vec<Pos>>,
}

impl Waiting {
    /// Square ring of chunk `p` around the nearest player.
    fn ring(players: &[Pos], p: Pos) -> u32 {
        players.iter().map(|c| p.0.abs_diff(c.0).max(p.1.abs_diff(c.1))).min().unwrap_or(0)
    }

    /// The next chunks to make, `most` at most, out of the list.
    fn take_batch(&mut self, most: usize, paths: RequestPaths) -> Vec<Pos> {
        if !self.awaited.is_empty() {
            // Never filled up with other chunks: the server's thread waits for the whole batch.
            let n = self.awaited.len().min(most);
            return self.awaited.drain(..n).collect();
        }
        let ticketed = self.ticketed.len().min(most);
        let mut batch: Vec<Pos> = self.ticketed.drain(..ticketed).collect();
        let players = &self.players;
        if batch.len() < most && std::mem::take(&mut self.unsorted) && !players.is_empty() {
            // Stable: within a ring, the order asked.
            self.others.make_contiguous().sort_by_cached_key(|&p| Waiting::ring(players, p));
        }
        let mut n = self.others.len().min(most - ticketed);
        if paths.player_square_apart && !players.is_empty() {
            let square = self.others.iter().take(n).take_while(|&&p| Waiting::ring(players, p) <= 1).count();
            if square > 0 {
                n = square;
            }
        }
        batch.extend(self.others.drain(..n));
        batch
    }
}

/// The requests of `from` that `chosen` accepts go to the end of `to`, in the order they were in.
fn move_requests(from: &mut VecDeque<Pos>, to: &mut VecDeque<Pos>, chosen: impl Fn(Pos) -> bool) {
    from.retain(|&p| {
        let moved = chosen(p);
        if moved {
            to.push_back(p);
        }
        !moved
    });
}

/// The request list, held by the server and by the generation thread.
#[derive(Clone, Default)]
pub(super) struct Requests(Arc<Mutex<Waiting>>);

impl Requests {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn add(&self, list: Vec<Pos>, rank: Rank) {
        let mut w = self.lock();
        match rank {
            Rank::Awaited => w.awaited.extend(list),
            Rank::Ticket => w.ticketed.extend(list),
            Rank::View => {
                w.unsorted = true;
                w.others.extend(list);
            }
        }
    }

    /// The chunks of `list` still waiting pass among the awaited ones, in the order they were in.
    fn pass_ahead(&self, list: &[Pos]) {
        let list: HashSet<Pos> = list.iter().copied().collect();
        let w = &mut *self.lock();
        for queue in [&mut w.ticketed, &mut w.others] {
            move_requests(queue, &mut w.awaited, |p| list.contains(&p));
        }
    }

    /// The chunks a view asked for that `ticketed` accepts pass among those held by a ticket.
    fn pass_to_tickets(&self, ticketed: impl Fn(Pos) -> bool) {
        let w = &mut *self.lock();
        move_requests(&mut w.others, &mut w.ticketed, ticketed);
    }

    /// The players now stand in chunks `players`: the requests nothing holds (`held`: none) leave the
    /// list (returned); the others wait at the rank of what holds them, those of the views to be
    /// taken from the nearest to a player to the farthest.
    fn follow(&self, players: PerPlayer<Pos>, held: impl Fn(Pos) -> Option<Rank>) -> Vec<Pos> {
        let w = &mut *self.lock();
        let mut given_up = Vec::new();
        // Those already held by a ticket first: they keep their turn.
        for p in std::mem::take(&mut w.ticketed).into_iter().chain(std::mem::take(&mut w.others)) {
            match held(p) {
                Some(Rank::View) => w.others.push_back(p),
                Some(_) => w.ticketed.push_back(p),
                None => given_up.push(p),
            }
        }
        w.players = players;
        w.unsorted = !w.others.is_empty();
        given_up
    }

    /// The next chunks to make, `most` at most; empty: nothing waits.
    pub(super) fn next_batch(&self, most: usize, paths: RequestPaths) -> Vec<Pos> {
        let w = &mut *self.lock();
        let batch = w.take_batch(most, paths);
        #[cfg(test)]
        if !batch.is_empty() {
            w.taken.push(batch.clone());
        }
        batch
    }

    /// Every request not started is given up; returns their number.
    fn clear(&self) -> usize {
        let w = &mut *self.lock();
        [&mut w.awaited, &mut w.ticketed, &mut w.others].map(|q| q.drain(..).count()).iter().sum()
    }

    fn is_empty(&self) -> bool {
        let w = self.lock();
        w.awaited.is_empty() && w.ticketed.is_empty() && w.others.is_empty()
    }
}

impl Gen {
    /// A chunk whose request was given up before it started, and not made since.
    pub(crate) fn gave_up(&self, p: Pos) -> bool {
        self.given_up.contains(&p)
    }

    /// Chunks are being made, or a ticket had them asked for, whose making relies on chunk `c`: in the
    /// game a ticket at `c` does not count down meanwhile, so it never ends before its own chunks are
    /// made. Those only a view asked for do not count until they start, as in the game, where they
    /// have no ticket yet.
    pub(crate) fn works_around(&self, c: Pos) -> bool {
        let near = |p: &&Pos| p.0.abs_diff(c.0).max(p.1.abs_diff(c.1)) <= WORK_RADIUS;
        let asked = self.pending.iter().filter(near).count();
        // Every waiting request is pending, and the thread can only take some of them meanwhile. The
        // old path does not tell the tickets' from the views': all count.
        let not_started = || self.requests.lock().others.iter().filter(near).count();
        asked > 0 && (!self.paths.follow_players || asked > not_started())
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

    /// Asks the generator for the chunks of `list`, absent from the disk: those a ticket holds pass
    /// before the views.
    pub(crate) fn want_generated(&mut self, list: Vec<Pos>) {
        let Some(g) = &self.generator else { return };
        let (ticketed, rest): (Vec<Pos>, Vec<Pos>) = if g.paths.follow_players && !g.requesting_awaited {
            list.into_iter().partition(|&p| self.held_by_a_ticket(p))
        } else {
            (Vec::new(), list)
        };
        let Some(g) = &mut self.generator else { return };
        g.want_ranked(ticketed, Rank::Ticket);
        g.want(rest);
    }

    /// A ticket was just placed: the chunks it holds that a view asked for earlier no longer wait for
    /// the rest of that view.
    pub(crate) fn generation_follows_tickets(&self) {
        if let Some(g) = self.generator.as_ref().filter(|g| g.paths.follow_players) {
            g.requests.pass_to_tickets(|p| self.held_by_a_ticket(p));
        }
    }

    /// The players of the world the server works in who load chunks, the host or a guest installed
    /// or not: chunk they stand in, view distance.
    fn loading_views(&self) -> PerPlayer<(Pos, i32)> {
        let mut views = PerPlayer::new();
        // The world each client shows, not `stands_here`, which says nobody does during a muted visit.
        if self.current_player_holds_tickets() && self.client_world == self.dim.name {
            // Hidden from the tick of a world a command brought it to: its real place.
            let pos = self.dims.hidden_player.as_ref().map_or(self.pos, |h| h.pos);
            views.push((((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4), self.view));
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
    /// arrival or a flying pearl (their ticket placed this very tick included), the dragon fight.
    fn held_by_a_ticket(&self, p: Pos) -> bool {
        self.forced_near(p, 2)
            || self.portal_tickets.keeps_loaded(p)
            || self.proj.pearl_keeps_loaded(p)
            || self.ticket_level(p) <= LOADED_LEVEL
    }

    /// A player of this world changed chunk, view distance, game mode or world, or left, or a forced
    /// chunk or the dragon fight ended: the requests not started that no player sees nor keeps
    /// loaded any more (`zone_loading.rs`) and no ticket holds are given up, those a ticket holds
    /// come first, the others are taken by distance to the players. A chunk already started is
    /// finished.
    pub(crate) fn generation_follows_players(&mut self) {
        let Some(g) = self.generator.as_ref().filter(|g| g.paths.follow_players) else { return };
        let views = self.loading_views();
        let given_up = g.requests.follow(views.iter().map(|v| v.0).collect(), |p| {
            if self.held_by_a_ticket(p) {
                return Some(Rank::Ticket);
            }
            let wanted =
                |&(center, view): &(Pos, i32)| in_sent_view(center, view, p) || self.in_loaded_square(center, p);
            views.iter().any(wanted).then_some(Rank::View)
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

    /// Like [`Server::generation_follows_players`] in every world: what changed concerns players
    /// wherever they stand.
    pub(crate) fn generation_follows_players_everywhere(&mut self) {
        let parked = self.dims.parked.iter().map(|w| w.dim.name.clone());
        let worlds: Vec<String> = parked.chain([self.dim.name.clone()]).collect();
        for name in worlds {
            self.generation_follows_players_left_in(&name);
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
            self.want_generated(again);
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
