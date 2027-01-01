//! Entity walk of the world tick (§ 1.2, step 11b), in one order for every kind of entity.
//!
//! The game keeps, per world, a single list of the entities that tick, in the order they joined
//! it: an entity joins at the end when it starts ticking (added in a "ticking entities" chunk, or
//! its chunk becomes one), leaves it when it stops (its chunk stops ticking, or it moves into a
//! chunk that does not tick) and joins at the end again when it comes back. The walk visits that
//! list once, every kind together, players included; what joins during the walk waits for the
//! next one.
//!
//! Here every family keeps its own list (falling blocks and TNT, items, orbs, mobs…), each in
//! the order of its entities' ranks: the rank is stamped when an entity enters its list. The walk
//! merges the families by rank (a k-way merge of lists already in order, by runs: no allocation
//! in steady state), visiting each entity through its family's own tick. The phases a family runs
//! for all its entities at once (network tracking before, pickup, removals after) stay around the
//! merged walk; an item's merge is part of its own tick.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::server::Server;

/// Families of entities, each with its own list (`Server::fam_len`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Fam {
    /// Falling blocks and primed TNT (`bs.entities.list`).
    Sim,
    /// The host player: the part of its tick that belongs to the world (mining progress, demo,
    /// menu broadcast, advancements sent: `player_world_tick`).
    Player,
    Item,
    Orb,
    Mob,
    /// Evoker fangs.
    Fang,
    /// Lightning bolts.
    Bolt,
    /// End crystals.
    Crystal,
    /// Ominous item spawners.
    Ominous,
    /// Paintings, frames, armor stands, cushions, leash knots.
    Deco,
    Cart,
    /// Arrows, thrown items, fireballs, bullets, wind charges…
    Proj,
    /// Area effect clouds.
    Cloud,
    /// The host's fishing bobber.
    Hook,
}

pub(crate) const FAMS: [Fam; 14] = [
    Fam::Sim,
    Fam::Player,
    Fam::Item,
    Fam::Orb,
    Fam::Mob,
    Fam::Fang,
    Fam::Bolt,
    Fam::Crystal,
    Fam::Ominous,
    Fam::Deco,
    Fam::Cart,
    Fam::Proj,
    Fam::Cloud,
    Fam::Hook,
];

/// Bit of a family in a walk mask.
pub(crate) const fn bit(f: Fam) -> u16 {
    1 << f as u16
}

/// Every family (the server tick).
pub(crate) const ALL: u16 = (1 << FAMS.len()) - 1;

/// Families still visited when the game is frozen (`tick freeze`): the player, and a mob or a
/// minecart that carries it, even through another passenger (`passengers_carry_player`).
pub(crate) const FROZEN: u16 = bit(Fam::Player) | bit(Fam::Mob) | bit(Fam::Cart);

/// Rank counter. Only the order of two ranks of the same server matters, so a single counter
/// for the process is enough (several servers in parallel tests only leave gaps).
static RANKS: AtomicU64 = AtomicU64::new(0);

/// Rank of an entity entering its list now: after every entity already in a list. Ranks are
/// even; an odd rank (`rank | 1`) marks an entity that left the list (outside a "ticking
/// entities" chunk) and keeps its place among the others until it comes back.
pub(crate) fn next_rank() -> u64 {
    RANKS.fetch_add(2, Ordering::Relaxed) + 2
}

#[cfg(test)]
thread_local! {
    /// Tests: when set, the families visited by the walk of this thread, in order (`Player` when
    /// the host's world part runs, at its rank or by its vehicle).
    pub(crate) static TRACE: std::cell::RefCell<Option<Vec<Fam>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn trace(f: Fam) {
    TRACE.with_borrow_mut(|t| {
        if let Some(t) = t {
            t.push(f);
        }
    });
}

/// What the walk does with an entity it meets at its rank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meet {
    /// In a ticking chunk and in the list: it ticks now.
    Tick,
    /// Outside a ticking chunk: it waits (and leaves the list).
    Wait,
    /// Back in a ticking chunk during the walk (moved into one by another entity): it joins the
    /// end of the list now, and like anything added during the walk ticks from the next one.
    Joined,
}

#[derive(Debug, Default)]
pub(crate) struct Walk {
    /// A walk is in progress (`snap` is valid).
    on: bool,
    /// Length of each family's list at the start of the walk: what is added afterwards waits for
    /// the next walk.
    snap: [u32; FAMS.len()],
    /// Entities of this world that left the list (family, odd rank), for `walk_rejoin`; kept
    /// with the world (`dims::World::left`).
    pub(crate) left: Vec<(Fam, u64)>,
    /// Families where an entity got a new rank (list sorted again at the end of the walk).
    resort: u16,
    /// Rank of the host player in its world's list (renewed at respawn and dimension change).
    pub(crate) player: u64,
    /// Placeholders put in the slot of the item or orb being ticked (the list stays in place).
    pub(crate) spare_item: Option<crate::drops::ItemEnt>,
    pub(crate) spare_orb: Option<crate::drops::Orb>,
    /// Players the orb being moved may follow (`drops::orb_followers`), a buffer reused by every orb.
    pub(crate) orb_followers: Vec<rc_physics::body::Follow>,
    /// Orb merge buckets built for this walk (`drops::orb_buckets`).
    pub(crate) buckets_built: bool,
    /// Merge candidates of the item run in progress (`drops::ItemGrid`).
    pub(crate) item_grid: crate::drops::ItemGrid,
    /// Physics bodies of the items and orbs removed after a walk, given to the next ones born
    /// (`RUSTCRAFT_OPT_BODY_POOL`). Their boxes are what is kept: an item holds its body boxed.
    #[allow(clippy::vec_box)]
    pub(crate) spare_bodies: Vec<Box<rc_physics::body::Body>>,
    /// Families of a parked world already swept out of the list (`walk_park_sweep`); kept with
    /// the world, cleared when the player leaves it.
    pub(crate) swept: u16,
    /// Families a parked world's own walk visits (`tick_parked_entities`), 0 otherwise.
    pub(crate) parked: u16,
}

impl Walk {
    /// A walk is in progress: an entity added now waits for the next one.
    pub(crate) fn on(&self) -> bool {
        self.on
    }
}

impl Server {
    /// Start of an entity walk, if none is in progress: snapshot of the lists. True when started
    /// here (the caller then ends it with [`Server::walk_end`]).
    pub(crate) fn walk_begin(&mut self) -> bool {
        if self.walk.on {
            return false;
        }
        // Normally done at the chunk source's step of the world tick; again here for the walks
        // without one (frozen game, parked worlds, a chunk ticking since then).
        self.walk_rejoin();
        for (k, &f) in FAMS.iter().enumerate() {
            self.walk.snap[k] = self.fam_len(f) as u32;
        }
        self.walk.on = true;
        self.walk.buckets_built = false;
        true
    }

    /// End of the walk started by `walk_begin` (`own`): lists where an entity was given a new
    /// rank are put back in rank order.
    pub(crate) fn walk_end(&mut self, own: bool) {
        if !own {
            return;
        }
        let resort = std::mem::take(&mut self.walk.resort);
        if resort != 0 {
            self.fam_resort(resort);
        }
        self.walk.on = false;
    }

    /// Meeting of an entity of family `f` by the walk; `ticking`: its chunk is "ticking
    /// entities". Outside such a chunk it leaves the list (odd rank, noted for `walk_rejoin`);
    /// back in one without that pass (moved in during the walk), it joins the end of the list
    /// now (new rank) and waits for the next walk.
    pub(crate) fn meet(&mut self, rank: &mut u64, ticking: bool, f: Fam) -> Meet {
        if !ticking {
            if *rank & 1 == 0 {
                *rank |= 1;
                self.walk.left.push((f, *rank));
            }
            return Meet::Wait;
        }
        if *rank & 1 == 0 {
            return Meet::Tick;
        }
        *rank = next_rank();
        self.walk.resort |= bit(f);
        if self.walk.on { Meet::Joined } else { Meet::Tick }
    }

    /// Entities that left the list whose chunk ticks entities again join its end, at the chunk
    /// source's step of the world tick like the game's (before the entity walk and what is born
    /// in it): chunk by chunk, each chunk's sections in the game's order (heights from 0 up,
    /// then the negative ones), then in their former order. Between chunks the game follows the
    /// order of its chunk updates, which nothing reproduces: here, that of their oldest entity.
    /// Lists re-sorted at once. Nothing to do (the usual case): one test.
    pub(crate) fn walk_rejoin(&mut self) {
        if self.walk.left.is_empty() || self.walk.on {
            return;
        }
        let mut left = std::mem::take(&mut self.walk.left);
        // (family, slot, former rank, chunk, section key).
        type Back = (Fam, usize, u64, (i32, i32), i64);
        let mut back: Vec<Back> = Vec::new();
        let mut kept = 0;
        for j in 0..left.len() {
            let (f, r) = left[j];
            // Gone (removed, or back by `meet`): forgotten.
            let Some(i) = self.fam_find(f, r) else { continue };
            let Some(pos) = self.fam_pos(f, i) else { continue };
            if self.fam_ticks_at(f, pos) {
                let c = ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
                back.push((f, i, r, c, i64::from((pos[1].floor() as i32) >> 4) & 0xF_FFFF));
            } else {
                left[kept] = (f, r);
                kept += 1;
            }
        }
        left.truncate(kept);
        self.walk.left = left;
        if back.is_empty() {
            return;
        }
        back.sort_unstable_by_key(|b| b.2);
        if rejoin_chunk_table() {
            // Each chunk's place in the order looked up once per entity, not at every comparison.
            let mut place: hashbrown::HashMap<(i32, i32), usize> = hashbrown::HashMap::new();
            for b in &back {
                let next = place.len();
                place.entry(b.3).or_insert(next);
            }
            back.sort_by_cached_key(|b| (place[&b.3], b.4, b.2));
        } else {
            let mut chunks: Vec<(i32, i32)> = Vec::new();
            for b in &back {
                if !chunks.contains(&b.3) {
                    chunks.push(b.3);
                }
            }
            back.sort_by_key(|b| (chunks.iter().position(|&c| c == b.3), b.4, b.2));
        }
        let mut mask = 0;
        for &(f, i, ..) in &back {
            if let Some(r) = self.fam_rank_mut(f, i) {
                *r = next_rank();
                mask |= bit(f);
            }
        }
        self.fam_resort(mask);
    }

    /// Slot of the entity of rank `r` in a family's list (in rank order), if still there.
    fn fam_find(&self, f: Fam, r: u64) -> Option<usize> {
        let (mut lo, mut hi) = (0, self.fam_len(f));
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.fam_rank(f, mid).is_some_and(|x| x < r) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        (self.fam_rank(f, lo) == Some(r)).then_some(lo)
    }

    /// Position by which the entity of slot `i` ticks or waits (`None`: no such slot, or a family
    /// that never leaves the list). Mutable: a decoration's chunk hint is refreshed.
    fn fam_pos(&mut self, f: Fam, i: usize) -> Option<[f64; 3]> {
        Some(match f {
            Fam::Sim => self.bs.entities.list.get(i)?.pos,
            Fam::Item => self.life.drops.get(i)?.pos,
            Fam::Orb => self.life.orbs.get(i)?.pos,
            Fam::Mob => self.mobs.list.get(i)?.pos(),
            Fam::Fang => self.mobs.ill.fangs.get(i)?.pos,
            Fam::Bolt => self.mobs.mounts.bolts.get(i)?.pos,
            Fam::Crystal => self.mobs.end.crystals.get(i)?.pos,
            Fam::Ominous => self.ominous_pos(i)?,
            Fam::Deco if i < self.deco_live_len() => self.live_pos(i)?,
            Fam::Deco => return None,
            Fam::Cart => self.carts.list.get(i)?.as_ref()?.pos,
            Fam::Proj => self.proj.list.get(i)?.pos,
            Fam::Cloud => self.proj.clouds.get(i)?.pos,
            Fam::Player | Fam::Hook => return None,
        })
    }

    /// An entity of family `f` at `pos` ticks: its chunk ticks entities (a decoration's 3 × 3
    /// chunks loaded too). In a parked world, a loaded chunk is enough for the families its own
    /// walk visits (pearl ticket: `entity_ticks_at`); the others tick only where a chunk ticks
    /// entities without the player (forced chunk, pearl or portal ticket).
    fn fam_ticks_at(&self, f: Fam, pos: [f64; 3]) -> bool {
        if f == Fam::Deco {
            return self.deco_ticks_at(pos);
        }
        if self.dims.home.is_some() && self.walk.parked & bit(f) == 0 {
            let c = ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
            return self.entities_tick_in(c) && matches!(self.chunks.get(&c), Some(Some(_)));
        }
        self.entity_ticks_at(pos)
    }

    /// Tick of a parked world, player absent (its position moved away): the entities of the
    /// families of `mask` (not visited by its own walk) whose chunk no longer ticks entities
    /// leave the list, as in the game on that world's first tick without the player's ticket;
    /// they come back after the player when it returns (`walk_rejoin`, chunk by chunk). Not done
    /// when the player leaves: back before that tick, nothing has left the list.
    pub(crate) fn walk_park_sweep(&mut self, mask: u16) {
        for &f in &FAMS {
            if mask & bit(f) == 0 {
                continue;
            }
            for i in 0..self.fam_len(f) {
                let Some(pos) = self.fam_pos(f, i) else { continue };
                if self.fam_ticks_at(f, pos) {
                    continue;
                }
                let Some(mut r) = self.fam_rank(f, i) else { continue };
                self.meet(&mut r, false, f);
                if let Some(slot) = self.fam_rank_mut(f, i) {
                    *slot = r;
                }
            }
        }
    }

    /// Rank of the entity of slot `i`, to change it.
    fn fam_rank_mut(&mut self, f: Fam, i: usize) -> Option<&mut u64> {
        Some(match f {
            Fam::Sim => &mut self.bs.entities.list.get_mut(i)?.rank,
            Fam::Item => &mut self.life.drops.get_mut(i)?.rank,
            Fam::Orb => &mut self.life.orbs.get_mut(i)?.rank,
            Fam::Mob => &mut self.mobs.list.get_mut(i)?.rank,
            Fam::Fang => &mut self.mobs.ill.fangs.get_mut(i)?.rank,
            Fam::Bolt => &mut self.mobs.mounts.bolts.get_mut(i)?.rank,
            Fam::Crystal => &mut self.mobs.end.crystals.get_mut(i)?.rank,
            Fam::Ominous => self.ominous_rank_mut(i)?,
            Fam::Deco => self.deco_rank_mut(i)?,
            Fam::Cart => &mut self.carts.list.get_mut(i)?.as_mut()?.rank,
            Fam::Proj => &mut self.proj.list.get_mut(i)?.rank,
            Fam::Cloud => &mut self.proj.clouds.get_mut(i)?.rank,
            Fam::Player | Fam::Hook => return None,
        })
    }

    /// The merged walk over the families of `mask`, by rank: each step picks the family whose
    /// next entity has the smallest rank and ticks its entities while they stay ahead of every
    /// other family's next one. Only the families of `mask` that have entities are kept, with
    /// the rank of their next entity: a step reads the rank of the family that moved, never the
    /// others' (a mob's rank sits behind a pointer). Stops if the world changes under it (player
    /// sent to another dimension by a command run during the walk).
    pub(crate) fn walk_run(&mut self, mask: u16) {
        let world = self.dim.name.as_ptr();
        // Riders of the pairs kept by `rides` are left out at their own rank; frozen, the walk visits
        // their families for the vehicles that carry a player alone.
        let frozen_rides = mask & !FROZEN != 0 && !self.cmd.ticking.runs();
        let riding = !self.rides.is_empty() && (frozen_rides || self.rides.walked());
        // (family, next slot, end of the snapshot, rank of the next slot).
        let mut heads = [(Fam::Sim, 0u32, 0u32, 0u64); FAMS.len()];
        let mut n = 0;
        for (k, &f) in FAMS.iter().enumerate() {
            let end = self.walk.snap[k];
            if mask & bit(f) != 0
                && end > 0
                && let Some(r) = self.fam_rank(f, 0)
            {
                heads[n] = (f, 0, end, r);
                n += 1;
            }
        }
        while n > 0 {
            // Smallest next rank, and the smallest among the other families.
            let (mut best, mut limit) = (0, u64::MAX);
            for j in 1..n {
                let r = heads[j].3;
                if r < heads[best].3 {
                    limit = heads[best].3;
                    best = j;
                } else if r < limit {
                    limit = r;
                }
            }
            let (f, start, end, _) = heads[best];
            // Items and orbs tick a whole run at once (`item_run`); the others one by one.
            let i = match f {
                Fam::Item if !riding => self.item_run(start as usize, end as usize, limit) as u32,
                Fam::Orb if !riding => self.orb_run(start as usize, end as usize, limit) as u32,
                _ => {
                    let mut i = start;
                    loop {
                        // A first ride may begin during the walk (a boat rolled into a minecart).
                        if riding || self.rides.walked() {
                            self.visit_with_riders(f, i as usize);
                        } else {
                            self.fam_visit(f, i as usize);
                        }
                        self.players_follow();
                        self.run_enchantment_functions();
                        i += 1;
                        let ahead = |s: &Server, i: u32| s.fam_rank(f, i as usize).is_some_and(|r| r < limit);
                        if i >= end || self.dim.name.as_ptr() != world || !ahead(self, i) {
                            break i;
                        }
                    }
                }
            };
            if self.dim.name.as_ptr() != world {
                return;
            }
            let next = if i < end { self.fam_rank(f, i as usize) } else { None };
            match next {
                Some(r) => heads[best] = (f, i, end, r),
                None => {
                    n -= 1;
                    heads[best] = heads[n];
                }
            }
        }
    }

    /// One family alone, as its own walk if none is in progress (block probes, tests, parked
    /// worlds): its phases before, its entities, its phases after.
    #[cfg(test)]
    pub(crate) fn walk_alone(&mut self, mask: u16, pre: impl FnOnce(&mut Server), post: impl FnOnce(&mut Server)) {
        let own = self.walk_begin();
        pre(self);
        self.walk_run(mask);
        post(self);
        self.walk_end(own);
    }

    /// Length of a family's list.
    fn fam_len(&self, f: Fam) -> usize {
        match f {
            Fam::Sim => self.bs.entities.list.len(),
            Fam::Player => 1,
            Fam::Item => self.life.drops.len(),
            Fam::Orb => self.life.orbs.len(),
            Fam::Mob => self.mobs.list.len(),
            Fam::Fang => self.mobs.ill.fangs.len(),
            Fam::Bolt => self.mobs.mounts.bolts.len(),
            Fam::Crystal => self.mobs.end.crystals.len(),
            Fam::Ominous => self.ominous_len(),
            Fam::Deco => self.deco_live_len(),
            Fam::Cart => self.carts.list.len(),
            Fam::Proj => self.proj.list.len(),
            Fam::Cloud => self.proj.clouds.len(),
            Fam::Hook => self.proj.hooks.len(),
        }
    }

    /// Rank of the entity in slot `i` of a family (`None`: no such slot); an empty slot (entity
    /// taken out) counts as the very first.
    #[inline]
    pub(crate) fn fam_rank(&self, f: Fam, i: usize) -> Option<u64> {
        Some(match f {
            Fam::Sim => self.bs.entities.list.get(i)?.rank,
            Fam::Player => self.walk.player,
            Fam::Item => self.life.drops.get(i)?.rank,
            Fam::Orb => self.life.orbs.get(i)?.rank,
            Fam::Mob => self.mobs.list.get(i).map_or(0, |m| m.rank),
            Fam::Fang => self.mobs.ill.fangs.get(i)?.rank,
            Fam::Bolt => self.mobs.mounts.bolts.get(i)?.rank,
            Fam::Crystal => self.mobs.end.crystals.get(i)?.rank,
            Fam::Ominous => self.ominous_rank(i)?,
            Fam::Deco => self.deco_rank(i)?,
            Fam::Cart => self.carts.list.get(i)?.as_ref().map_or(0, |c| c.rank),
            Fam::Proj => self.proj.list.get(i)?.rank,
            Fam::Cloud => self.proj.clouds.get(i)?.rank,
            Fam::Hook => self.proj.hooks.get(i)?.as_ref().map_or(0, |h| h.p.rank),
        })
    }

    /// Tick of the entity in slot `i` of a family, at its rank.
    #[inline]
    pub(crate) fn fam_visit(&mut self, f: Fam, i: usize) {
        #[cfg(test)]
        if f != Fam::Player {
            trace(f);
        }
        match f {
            Fam::Sim => self.sim_visit(i),
            Fam::Player => {
                if !self.host_ticked_by_vehicle() {
                    self.player_world_tick();
                }
            }
            Fam::Item => self.item_visit(i),
            Fam::Orb => self.orb_visit(i),
            Fam::Mob => self.mob_visit(i),
            Fam::Fang => self.fang_visit(i),
            Fam::Bolt => self.bolt_visit(i),
            Fam::Crystal => self.crystal_visit(i),
            Fam::Ominous => self.ominous_visit(i),
            Fam::Deco => self.deco_visit(i),
            Fam::Cart => self.cart_visit(i),
            Fam::Proj => self.proj_visit(i),
            Fam::Cloud => self.cloud_visit(i),
            Fam::Hook => self.hook_visit(i),
        }
    }

    /// Lists of `mask` put back in rank order (stable: entities that left the list keep their
    /// place), after a walk where some of their entities joined them again.
    fn fam_resort(&mut self, mask: u16) {
        let has = |f: Fam| mask & bit(f) != 0;
        if has(Fam::Sim) {
            sort_by_rank(&mut self.bs.entities.list, |e| e.rank);
        }
        if has(Fam::Item) {
            sort_by_rank(&mut self.life.drops, |d| d.rank);
        }
        if has(Fam::Orb) {
            sort_by_rank(&mut self.life.orbs, |o| o.rank);
        }
        if has(Fam::Mob) {
            // Index brought up to date now: the walk that follows a return looks mobs up by it.
            self.mobs.sort_by_rank();
        }
        if has(Fam::Fang) {
            sort_by_rank(&mut self.mobs.ill.fangs, |f| f.rank);
        }
        if has(Fam::Bolt) {
            sort_by_rank(&mut self.mobs.mounts.bolts, |b| b.rank);
        }
        if has(Fam::Crystal) {
            sort_by_rank(&mut self.mobs.end.crystals, |c| c.rank);
        }
        if has(Fam::Ominous) {
            self.ominous_resort();
        }
        if has(Fam::Deco) {
            self.deco_resort();
        }
        if has(Fam::Cart) {
            sort_by_rank(&mut self.carts.list, |c| c.as_ref().map_or(0, |c| c.rank));
        }
        if has(Fam::Proj) {
            sort_by_rank(&mut self.proj.list, |p| p.rank);
        }
        if has(Fam::Cloud) {
            sort_by_rank(&mut self.proj.clouds, |c| c.rank);
        }
    }

    /// The host player's own part of the world walk, at its rank: progress of the block being
    /// mined (and the delayed break), the demo messages, its warden warning tracker, then the rest
    /// (`player_world_rest`).
    fn player_world_tick(&mut self) {
        #[cfg(test)]
        trace(Fam::Player);
        self.tick_mining();
        self.demo_tick();
        self.life.vit.warden_tracker.tick(); // F14
        self.player_world_rest();
    }

    /// A player's world part after its mining, demo and warden tracker, in the game's order: its
    /// damage cooldown counts down, its menu's changes are broadcast (`inventory_changed` fires
    /// with them) then the menu is closed if no longer usable, the `tick`, `levitation`, fall
    /// start and lava-on-vehicle triggers, then its advancements and screen effects are sent.
    /// What changes after it in the tick (pickups, the player's own tick) reaches the client on
    /// the next one.
    pub(crate) fn player_world_rest(&mut self) {
        let v = &mut self.life.vit;
        // The dead player removed from the world no longer ticks there.
        if v.cooldown > 0 && !v.removed_after_death() {
            v.cooldown -= 1;
        }
        self.broadcast_menus();
        self.trig_inventory_scan();
        if self.life.menu.is_some() && !self.menu_valid() {
            self.close_menu(true);
        }
        self.spectator_camera_tick();
        self.trig_world_part();
        self.adv_flush(true);
        self.post_effects_tick(); // G3-F08: after the advancements like the game
    }

    /// The host rides a mob or a minecart of this world that has it as a passenger: like any
    /// passenger, it is skipped at its own rank and ticked by its vehicle, after the vehicle's
    /// own tick (`passenger_world_tick`).
    fn host_ticked_by_vehicle(&self) -> bool {
        let me = self.player_passenger();
        let mob = self.mobs.mounts.riding.vehicle.and_then(|v| self.mob_ref(v));
        let cart = self.pcart.vehicle.and_then(|c| self.cart_ref(c));
        mob.is_some_and(|m| !m.removed && m.mount.passengers.contains(&me))
            || cart.is_some_and(|c| !c.removed && c.passengers.contains(&me))
    }

    /// The installed player's world part ticked by its vehicle (ride tick of the player), in the
    /// walk of the world it stands in (the host's, or a guest's own world ticked away from the
    /// host). A LAN guest of the host's world runs its own in its tick (`lan::guest_tick`).
    pub(crate) fn passenger_world_tick(&mut self) {
        let host = self.lan.as_ref().is_none_or(|l| l.active.is_none());
        if (host || !self.works_in_host_world()) && self.player_stands_here() {
            self.player_world_tick();
        }
    }

    /// Entity phase of the server tick: phases run for a whole family before the walk, the
    /// merged walk, then the phases after it. Frozen (`tick freeze`), only the player and what
    /// carries it tick; the player's own phases still run. `with_player` false for a world the
    /// installed player is absent from (only force-loaded chunks tick there, or the player left
    /// it during its tick): the player has none of its own phases there. `end_of_world`, between the
    /// walk and the installed player's own tick: the block entities, then the tracking of the players.
    /// What the walk removed is still in the lists there, marked, as it is for what ticks after it.
    pub(crate) fn tick_entities_with(&mut self, with_player: bool, end_of_world: impl FnOnce(&mut Server)) {
        #[cfg(test)]
        crate::server::phase("entities");
        let runs = self.cmd.ticking.runs();
        // A player's pearl read back from its file (on entry) is there before the walk.
        if with_player {
            self.proj_restore_pearls();
        }
        // Passengers read since the last walk, pairs broken since.
        self.rides_settle(None);
        self.rides_tidy();
        let own = self.walk_begin();
        // Before the walk: who sees whom, frozen too: players go on coming and going; the player's
        // parts that already came before the mobs (hand, memory, parrots, swimming, stingers:
        // `mobs_pre`) and its seat on a cushion.
        self.sim_show_all();
        self.drops_begin();
        if with_player {
            self.mobs_pre();
            self.cushion_seat_tick(); // seated player: it ticks even when the world is frozen
        }
        self.carts_show();
        self.proj_pre(runs);
        // What carries a player is never frozen, whatever it is.
        let others_tick = runs || self.others_carry_player();
        let families = if others_tick { ALL } else { FROZEN };
        self.walk_run(if with_player { families } else { families & !bit(Fam::Player) });
        // After the walk, frozen too: removals, pickups, the player's own phases (item cooldowns and
        // use in `proj_post`).
        if others_tick {
            self.tick_riders_of_still_vehicles();
        }
        end_of_world(self);
        self.sim_post();
        self.drops_post();
        self.forget_taken_modifiers();
        if with_player {
            self.life_player_tick();
        }
        self.mobs_post(runs, with_player);
        self.deco_post();
        self.carts_post(with_player);
        self.proj_post(with_player);
        self.hooks_retain();
        self.rides_tell();
        // What the tick changed goes to the clients (mobs, crystals and the rest: `mobs_post`).
        self.sim_track();
        self.drops_track();
        self.carts_track();
        self.proj_track();
        // Last part of the player's own tick, like the game: its pose for the tick to come.
        if with_player {
            self.update_player_pose();
        }
        self.walk_end(own);
    }

    /// Entity walk of a parked world under a player's pearl ticket alone, player absent: its
    /// projectiles. (A world under a portal ticket ticks in full.)
    pub(crate) fn tick_parked_entities(&mut self) {
        self.walk.parked = PARKED_WALK;
        let own = self.walk_begin();
        self.proj_show();
        self.load_pearl_chunks();
        self.walk_run(self.walk.parked);
        self.proj_retain();
        self.proj_track();
        self.walk_end(own);
        self.walk.parked = 0;
    }
}

/// Families a parked world's walk visits under a pearl ticket: its projectiles.
pub(crate) const PARKED_WALK: u16 = bit(Fam::Proj);

/// Families a parked world sweeps out of the list (`walk_park_sweep`): all but the player and
/// its bobber (neither is kept with a world).
pub(crate) const SWEPT: u16 = ALL & !bit(Fam::Player) & !bit(Fam::Hook);

#[cfg(test)]
thread_local! {
    /// Tests: `RUSTCRAFT_OPT_WALK_RESORT_LINEAR` and `RUSTCRAFT_OPT_WALK_REJOIN_CHUNK_TABLE` for
    /// this thread (both ways of the equivalence proofs), without touching the environment.
    pub(crate) static FORCED_RESORT_LINEAR: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    pub(crate) static FORCED_REJOIN_CHUNK_TABLE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// `RUSTCRAFT_OPT_WALK_RESORT_LINEAR` (default on): a family list goes back in rank order by
/// `put_back_in_rank_order`; `0`: a stable sort of the whole list (which, for a long list,
/// allocates a buffer of half of it). Read once.
fn resort_linear() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED_RESORT_LINEAR.with(std::cell::Cell::get) {
        return on;
    }
    rc_data::opt_switch!("RUSTCRAFT_OPT_WALK_RESORT_LINEAR")
}

/// `RUSTCRAFT_OPT_WALK_REJOIN_CHUNK_TABLE` (default on): `walk_rejoin` looks each chunk's place
/// up in a table built once; `0`: searched in the list of chunks at every comparison. Read once.
fn rejoin_chunk_table() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED_REJOIN_CHUNK_TABLE.with(std::cell::Cell::get) {
        return on;
    }
    rc_data::opt_switch!("RUSTCRAFT_OPT_WALK_REJOIN_CHUNK_TABLE")
}

/// A family list put back in rank order after some of its entities got a new rank.
pub(crate) fn sort_by_rank<T>(list: &mut [T], rank: impl Fn(&T) -> u64) {
    if resort_linear() {
        put_back_in_rank_order(list, rank);
    } else {
        list.sort_by_key(rank);
    }
}

/// The order of a stable sort by rank, in two passes plus the sort of the entities that moved,
/// without allocating. `first_moved` is the smallest rank followed somewhere by a smaller one:
/// the ranks below it are already in order (of two out of order, the larger would be such a
/// rank), so they only slide forward, keeping their order; the others (the entities given a new
/// rank and those born after them) gather at the end and are sorted alone. Ranks are unique (one
/// counter) except empty slots (0), which always stay in front: the end needs no stable sort.
pub(crate) fn put_back_in_rank_order<T>(list: &mut [T], rank: impl Fn(&T) -> u64) {
    let (mut smallest_after, mut first_moved) = (u64::MAX, u64::MAX);
    for e in list.iter().rev() {
        let r = rank(e);
        if r > smallest_after {
            first_moved = first_moved.min(r);
        }
        smallest_after = smallest_after.min(r);
    }
    if first_moved == u64::MAX {
        return;
    }
    let mut kept = 0;
    for k in 0..list.len() {
        if rank(&list[k]) < first_moved {
            list.swap(kept, k);
            kept += 1;
        }
    }
    list[kept..].sort_unstable_by_key(rank);
}
