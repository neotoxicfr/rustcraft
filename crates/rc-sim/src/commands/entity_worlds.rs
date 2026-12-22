//! Entities of every world for `execute`, like the game's: its entities carry their own world,
//! its selectors search every world unless an option limits them to the source's, and a step
//! reads each entity where it lives. Ours are identifiers read in the world the server works in;
//! one counter numbers the entities of every world (`Server::next_entity`), so an identifier
//! still names one entity across worlds. What this module adds is finding the world holding an
//! entity, searching every open world, and reading each entity found in its own world.
//!
//! A final command other than `tp` still acts on the entities of the world it runs in.

use hashbrown::HashMap;
use rc_proto::nbt::Nbt;

use super::ents::E;
use super::kept_entity_index::KeptEntityIndex;
use super::select::{Sel, parse};
use super::select_candidates::{Record, record_in};
use super::src::{Fail, Src};
use crate::blocks::entities::SimEntity;
use crate::dims::World;
use crate::drops::{ItemEnt, Orb};
use crate::minecart::Carts;
use crate::mobs::Mobs;
use crate::projectiles::Projs;
use crate::server::{DIMENSIONS, Server};
use crate::tr;

/// The entity lists of one world, the active one's or a parked one's: both answer "does this
/// world hold that entity" through the same test.
pub(crate) struct WorldEntityLists<'a> {
    pub(super) mobs: &'a Mobs,
    pub(super) drops: &'a [ItemEnt],
    pub(super) orbs: &'a [Orb],
    pub(super) kept: &'a HashMap<(i32, i32), Vec<(i32, Nbt)>>,
    pub(super) kept_index: &'a KeptEntityIndex,
    pub(super) carts: &'a Carts,
    /// Falling blocks and primed TNT.
    pub(super) sims: &'a [SimEntity],
    pub(super) projs: &'a Projs,
}

impl WorldEntityLists<'_> {
    /// Whether this world holds entity `e`; never the player, who is the server's own.
    pub(crate) fn holds(&self, e: E) -> bool {
        record_in(self, e).is_some()
    }

    /// Whether this world may hold any entity at all: a search of every world does not visit a
    /// world whose lists are all empty.
    fn may_hold_any(&self) -> bool {
        self.mobs.list.slots().iter().any(Option::is_some)
            || !self.drops.is_empty()
            || !self.orbs.is_empty()
            || self.kept.values().any(|list| !list.is_empty())
            || !self.mobs.end.snapshots.is_empty()
            || self.carts.list.iter().any(Option::is_some)
            || self.projs.blast_ent.is_some()
            || self.loose().next().is_some()
    }
}

impl World {
    /// Whether a ticket holds some of this world's chunks loaded while no player stands in it (a
    /// forced chunk, a pearl, a portal arrival, the dragon fight): without one, the game's world
    /// has unloaded every entity, and a search of every world finds none there. The chunks around
    /// each ticket are told apart later ([`Server::chunk_held_by_a_ticket`]).
    fn holds_a_ticket(&self) -> bool {
        !self.forced.is_empty()
            || !self.proj.tickets.is_empty()
            || !self.portal_tickets.is_empty()
            || self.mobs.end.fight.as_ref().is_some_and(|f| f.has_players())
    }

    pub(crate) fn entity_lists(&self) -> WorldEntityLists<'_> {
        WorldEntityLists {
            mobs: &self.mobs,
            drops: &self.drops,
            orbs: &self.orbs,
            kept: &self.entities,
            kept_index: &self.kept_index,
            carts: &self.carts,
            sims: &self.bs.entities.list,
            projs: &self.proj,
        }
    }
}

/// Entities an `execute` argument found, in the game's order, with the world holding each.
pub(crate) enum FoundEntities {
    /// All in one world: `None` for the world the server works in, otherwise that open world.
    OneWorld(Option<String>, Vec<E>),
    /// Found in several worlds: each entity with the index of its world in `worlds`.
    SeveralWorlds { entities: Vec<(E, u32)>, worlds: Vec<String> },
}

impl FoundEntities {
    pub(crate) fn len(&self) -> usize {
        match self {
            FoundEntities::OneWorld(_, list) => list.len(),
            FoundEntities::SeveralWorlds { entities, .. } => entities.len(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The first entity found.
    pub(crate) fn first(&self) -> Option<E> {
        match self {
            FoundEntities::OneWorld(_, list) => list.first().copied(),
            FoundEntities::SeveralWorlds { entities, .. } => entities.first().map(|(e, _)| *e),
        }
    }

    /// Keeps the first entity alone (an argument that names one entity).
    fn keep_first(&mut self) {
        match self {
            FoundEntities::OneWorld(_, list) => list.truncate(1),
            FoundEntities::SeveralWorlds { entities, .. } => entities.truncate(1),
        }
    }
}

/// Rank of a world in the game's order of worlds: overworld, Nether, End, then the others by
/// name (the order the world settings list them in, `GenSettings::dimension_names`).
fn game_rank(world: &str) -> (usize, &str) {
    (DIMENSIONS.iter().position(|d| *d == world).unwrap_or(DIMENSIONS.len()), world)
}

impl Server {
    /// The active world's entity lists.
    pub(crate) fn entity_lists(&self) -> WorldEntityLists<'_> {
        WorldEntityLists {
            mobs: &self.mobs,
            drops: &self.life.drops,
            orbs: &self.life.orbs,
            kept: &self.entities,
            kept_index: &self.kept_index,
            carts: &self.carts,
            sims: &self.bs.entities.list,
            projs: &self.proj,
        }
    }

    /// The open world holding `e` when it is not the one the server works in: the parked world
    /// whose lists hold it, or for a player the world its client shows (the host's, a LAN
    /// guest's) while the server works in another one. `None`: the world the server works in (or
    /// no world at all).
    pub(crate) fn other_world_holding(&self, e: E) -> Option<&str> {
        match e {
            E::Player => return self.players_world_while_away(),
            // A guest stands in its own world, whichever one the host is in.
            E::OtherPlayer(id) => {
                return self.other_player(id).map(|c| c.client_world.as_str()).filter(|w| *w != self.dim.name);
            }
            _ => {}
        }
        // No other world open: nothing to look for, and no list walked for it.
        if self.dims.parked.is_empty() || self.ent_exists(e) {
            return None;
        }
        self.parked_world_holding(e)
    }

    /// The parked world whose lists hold `e` (never the player).
    fn parked_world_holding(&self, e: E) -> Option<&str> {
        self.dims.parked.iter().find(|w| w.entity_lists().holds(e)).map(|w| w.dim.name.as_str())
    }

    /// Whether chunk `c` of the world the server works in keeps its entities loaded while no
    /// player stands in that world, as the game's tickets hold it at the full-chunk level: a
    /// forced chunk (entity-ticking level) the chunks up to 2 away, a pearl or the dragon fight
    /// theirs. Our parked worlds keep every chunk read in memory; the game's unload the others.
    pub(crate) fn chunk_held_by_a_ticket(&self, c: (i32, i32)) -> bool {
        use crate::mobs::spawn::{ENTITY_TICKING, FULL};
        let forced_reach = FULL - ENTITY_TICKING;
        self.cmd.forced.iter().any(|f| (f.0 - c.0).abs().max((f.1 - c.1).abs()) <= forced_reach)
            || self.ticket_level(c) <= FULL
    }

    /// Runs `read` in the world holding `e` (the world the server works in when it holds it).
    pub(crate) fn in_entity_world<T>(&mut self, e: E, read: impl FnOnce(&mut Server) -> T) -> T {
        match self.other_world_holding(e).map(str::to_owned) {
            Some(world) => self.in_world(&world, read),
            None => read(self),
        }
    }

    /// `read` for each found entity, in the found order, each read in the world holding it: one
    /// visit per world, not one per entity.
    pub(crate) fn read_found<T>(&mut self, found: &FoundEntities, mut read: impl FnMut(&mut Server, E) -> T) -> Vec<T> {
        match found {
            FoundEntities::OneWorld(None, list) => list.iter().map(|&e| read(self, e)).collect(),
            FoundEntities::OneWorld(Some(world), list) => {
                self.in_world(world, |sv| list.iter().map(|&e| read(sv, e)).collect())
            }
            FoundEntities::SeveralWorlds { entities, worlds } => {
                let mut out: Vec<Option<T>> = std::iter::repeat_with(|| None).take(entities.len()).collect();
                for (index, world) in worlds.iter().enumerate() {
                    // A world searched whose entities the sort or the limit left out is not visited.
                    if !entities.iter().any(|&(_, w)| w as usize == index) {
                        continue;
                    }
                    self.in_world(world, |sv| {
                        for (slot, &(e, w)) in out.iter_mut().zip(entities) {
                            if w as usize == index {
                                *slot = Some(read(sv, e));
                            }
                        }
                    });
                }
                out.into_iter().flatten().collect()
            }
        }
    }

    /// Entities of an entity argument of an `execute` step, an empty list allowed.
    pub(crate) fn step_entities(&mut self, src: &Src, text: &str) -> FoundEntities {
        self.step_search(src, text, false).unwrap_or(FoundEntities::OneWorld(None, Vec::new()))
    }

    /// Whether an entity argument of an `execute` condition finds an entity.
    pub(crate) fn step_finds_any(&mut self, src: &Src, text: &str) -> bool {
        self.step_search(src, text, true).is_some_and(|found| !found.is_empty())
    }

    /// Entities of an entity argument of an `execute` step; none is an error.
    pub(crate) fn step_entities_required(&mut self, src: &Src, text: &str) -> Result<FoundEntities, Fail> {
        let Some(found) = self.step_search(src, text, false) else { return Err(Fail(tr!("argument.entity.invalid"))) };
        if found.is_empty() {
            return Err(Fail(tr!("argument.entity.notfound.entity")));
        }
        Ok(found)
    }

    /// [`Server::select_across_worlds`] of an argument's text (`None`: not a selector).
    fn step_search(&mut self, src: &Src, text: &str, first_only: bool) -> Option<FoundEntities> {
        // A plain `@s` (the commonest argument, met once per source) names the source's entity if
        // it still exists: found through the lists of the world holding it, without parsing the
        // text or visiting that world.
        if text == "@s" {
            return Some(self.own_entity(src));
        }
        Some(self.select_across_worlds(&parse(text)?, src, first_only))
    }

    /// The source's entity, if it exists in an open world (a plain `@s`).
    fn own_entity(&self, src: &Src) -> FoundEntities {
        let nothing = FoundEntities::OneWorld(None, Vec::new());
        let Some(e) = src.entity else { return nothing };
        let world = match e {
            E::Player => self.players_world_while_away(),
            E::OtherPlayer(_) if !self.ent_exists(e) => return nothing,
            E::OtherPlayer(_) => self.other_world_holding(e),
            _ if self.ent_exists(e) => None,
            _ => match self.parked_world_holding(e) {
                Some(world) => Some(world),
                None => return nothing,
            },
        };
        FoundEntities::OneWorld(world.map(str::to_owned), vec![e])
    }

    /// The one entity an argument of an `execute` step names (`store … entity`, `if data entity`).
    pub(crate) fn step_entity(&mut self, src: &Src, text: &str) -> Result<FoundEntities, Fail> {
        let mut found = self.step_entities_required(src, text)?;
        found.keep_first();
        Ok(found)
    }

    /// Score holders of an `execute` step: a selector's entities named where they live; `*`, a
    /// name or a UUID as for any command.
    pub(crate) fn step_score_holders(&mut self, src: &Src, text: &str) -> Result<Vec<String>, Fail> {
        if !text.starts_with('@') {
            return self.arg_score_holders(src, text);
        }
        if text == "@s"
            && let Some(name) = self.own_score_holder_elsewhere(src)
        {
            return Ok(vec![name]);
        }
        let found = self.step_entities(src, text);
        if found.is_empty() {
            return Err(Fail(tr!("argument.entity.notfound.entity")));
        }
        Ok(self.read_found(&found, |sv, e| sv.ent_score_name(e)))
    }

    /// `read` of the source's entity when a parked world holds it, done on its record in that
    /// world's lists (the selectors' records) rather than in a visit, which costs two world
    /// exchanges per source; with that world's name. `None`: the player, or an entity standing in
    /// the world the server works in, or nowhere, or the switch `RUSTCRAFT_OPT_OWN_RECORD_IN_PLACE`
    /// off: the caller then visits the world.
    fn read_own_record_elsewhere<T>(
        &self,
        src: &Src,
        read: impl FnOnce(&Server, Record<'_>) -> T,
    ) -> Option<(T, String)> {
        if !self.cmd.paths.own_record_in_place {
            return None;
        }
        let e = src.entity.filter(|e| *e != E::Player)?;
        if self.dims.parked.is_empty() || self.ent_exists(e) {
            return None;
        }
        let (record, world) =
            self.dims.parked.iter().find_map(|w| Some((record_in(&w.entity_lists(), e)?, w.dim.name.as_str())))?;
        Some((read(self, record), world.to_owned()))
    }

    /// Score holder name of the source's entity standing in a parked world, read in place.
    fn own_score_holder_elsewhere(&mut self, src: &Src) -> Option<String> {
        let (name, _) = self.read_own_record_elsewhere(src, |sv, r| crate::nbtio::uuid_text(sv.record_uuid(r)))?;
        #[cfg(test)]
        if crate::mobs::index::verify()
            && let Some(e) = src.entity
        {
            let visited = self.in_entity_world(e, |sv| sv.ent_score_name(e));
            assert_eq!(name, visited, "score holder read in place differs from the one read in its world");
        }
        Some(name)
    }

    /// Where the source's entity standing in a parked world stands (`execute at @s`): position,
    /// rotation (pitch, yaw) and world, read in place.
    pub(crate) fn own_place_elsewhere(&mut self, src: &Src) -> Option<([f64; 3], [f32; 2], String)> {
        let ((pos, [yaw, pitch]), world) =
            self.read_own_record_elsewhere(src, |sv, r| (sv.record_pos(r), sv.record_rot(r)))?;
        #[cfg(test)]
        if crate::mobs::index::verify()
            && let Some(e) = src.entity
        {
            let visited = self.in_entity_world(e, |sv| (sv.e_pos(e), sv.ent_rot(e), sv.dim.name.clone()));
            assert_eq!((pos, [yaw, pitch], world.clone()), visited, "place read in place differs from its world's");
        }
        Some((pos, [pitch, yaw], world))
    }

    /// The game's search of a selector: a player name or the player list from every world (a
    /// world-limited one keeps the players standing in the source's world), a UUID in every
    /// world, `@s` where the source's entity lives whatever its options, a world-limited
    /// selector in the source's world, any other in every world. `first_only`: the caller only
    /// asks whether one matches.
    pub(crate) fn select_across_worlds(&mut self, s: &Sel, src: &Src, first_only: bool) -> FoundEntities {
        if s.name.is_some() || s.players_only {
            let found = self.select_up_to(s, src, first_only);
            return FoundEntities::OneWorld(self.players_world_while_away().map(str::to_owned), found);
        }
        if let Some(u) = s.uuid {
            return self.find_uuid_in_every_world(u);
        }
        let world = if s.current {
            src.entity.and_then(|e| self.other_world_holding(e)).map(str::to_owned)
        } else if s.world_limited {
            (src.dim != self.dim.name).then(|| src.dim.clone())
        } else {
            return self.select_in_every_world(s, src, first_only);
        };
        let found = match &world {
            Some(w) => self.in_world(w, |sv| sv.search_loaded_here(s, src, first_only)),
            None => self.search_loaded_here(s, src, first_only),
        };
        FoundEntities::OneWorld(world, found)
    }

    /// `@s` or a world-limited selector, searched in the world the server works in (the source's,
    /// visited or not). In a world nobody stands in, a world-limited selector only counts the
    /// entities of the chunks a ticket holds, as in a search of every world (the game's world has
    /// unloaded the others), chosen before the sort and the limit. `@s` tests the source's entity
    /// alone, wherever it is, even with an option that limits a search to one world.
    fn search_loaded_here(&mut self, s: &Sel, src: &Src, first_only: bool) -> Vec<E> {
        if s.current || self.someone_stands_in(&self.dim.name) {
            return self.search_here(s, src, first_only);
        }
        let base = super::select::selector_base(s, src);
        let stop_at_first = first_only && self.cmd.paths.execute_if_entity_first_match;
        let budget = super::select_candidates::match_budget(s, stop_at_first);
        let matches = self.matches_before_sort(s, src, base, budget);
        self.order_and_limit(s, matches)
    }

    /// The entity carrying UUID `u`, among the entities the game would have loaded: the world the
    /// server works in first (no exchange), then the other worlds a search of every world visits,
    /// in the game's order (a UUID names one entity, so the order only costs visits). A parked
    /// world without a ticket is not visited, like for any search of every world.
    fn find_uuid_in_every_world(&mut self, u: u128) -> FoundEntities {
        if let Some(e) = self.loaded_entity_by_uuid(u) {
            let world = if e == E::Player { self.players_world_while_away().map(str::to_owned) } else { None };
            return FoundEntities::OneWorld(world, vec![e]);
        }
        if self.dims.parked.is_empty() {
            return FoundEntities::OneWorld(None, Vec::new());
        }
        for world in self.worlds_to_search() {
            if world == self.dim.name {
                continue;
            }
            if let Some(e) = self.in_world(&world, |sv| sv.loaded_entity_by_uuid(u)) {
                return FoundEntities::OneWorld(Some(world), vec![e]);
            }
        }
        FoundEntities::OneWorld(None, Vec::new())
    }

    /// The entity of the world the server works in carrying UUID `u`, if the game would have it
    /// loaded: in a world nobody stands in (a LAN guest counts), only in a chunk a ticket holds (the
    /// same rule as the selectors searching every world). The player stands in their own world.
    fn loaded_entity_by_uuid(&self, u: u128) -> Option<E> {
        let e = self.ent_by_uuid(u)?;
        let loaded = e.is_player()
            || self.someone_stands_in(&self.dim.name)
            || self.chunk_held_by_a_ticket(crate::decoration::chunk_of(self.e_pos(e)));
        loaded.then_some(e)
    }

    /// A selector that no option limits to one world, searched in every open world in the game's
    /// order, then sorted and limited once over all of them, like the game: an arbitrary order
    /// stops at the limit (the overworld's entities first), `@n` takes the nearest coordinates
    /// whatever the world.
    fn select_in_every_world(&mut self, s: &Sel, src: &Src, first_only: bool) -> FoundEntities {
        let worlds = if self.dims.parked.is_empty() { Vec::new() } else { self.worlds_to_search() };
        // One world holding entities: its search, as before.
        if worlds.len() <= 1 {
            return FoundEntities::OneWorld(None, self.search_here(s, src, first_only));
        }
        let base = super::select::selector_base(s, src);
        let stop_at_first = first_only && self.cmd.paths.execute_if_entity_first_match;
        let budget = super::select_candidates::match_budget(s, stop_at_first);
        let mut matches = Vec::new();
        for (index, world) in worlds.iter().enumerate() {
            if matches.len() >= budget {
                break;
            }
            let left = budget - matches.len();
            let part = self.in_world(world, |sv| sv.matches_before_sort(s, src, base, left));
            matches.extend(part.into_iter().map(|(e, d2)| ((e, index as u32), d2)));
        }
        let entities = self.order_and_limit(s, matches);
        FoundEntities::SeveralWorlds { entities, worlds }
    }

    /// The open worlds a search of every world visits, in the game's order: the world the
    /// server works in, the worlds a player stands in (the current one's, a LAN guest's), and
    /// each parked world that may hold a loaded entity (one with no entity, or with no ticket
    /// holding a chunk, costs no visit).
    fn worlds_to_search(&self) -> Vec<String> {
        let mut worlds: Vec<&str> = Vec::with_capacity(1 + self.dims.parked.len());
        worlds.push(&self.dim.name);
        for w in &self.dims.parked {
            if self.someone_stands_in(&w.dim.name) || (w.holds_a_ticket() && w.entity_lists().may_hold_any()) {
                worlds.push(&w.dim.name);
            }
        }
        worlds.sort_by(|a, b| game_rank(a).cmp(&game_rank(b)));
        worlds.into_iter().map(str::to_owned).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::probe::Probe;
    use crate::dims::NETHER;
    use crate::other_dimension_send_tests::{new_world, run};

    /// The value a server command returns, 0 when it fails (`execute if` finding nothing).
    fn count(p: &mut Probe, text: &str) -> i32 {
        let src = p.s.server_source();
        let (done, value) = p.s.perform(src, text);
        if done { value } else { 0 }
    }

    const NEAR_UUID: &str = "00000001-0000-0002-0000-000300000004";
    const FAR_UUID: &str = "00000005-0000-0006-0000-000700000008";

    /// An open Nether holding two pigs, none in a chunk any ticket holds: one at chunk (0, 0), one
    /// ten chunks away (UUIDs [`NEAR_UUID`] and [`FAR_UUID`]).
    fn nether_with_two_unheld_pigs(tag: &str) -> (Probe, std::path::PathBuf) {
        let (mut p, dir) = new_world(tag);
        run(&mut p, "execute in minecraft:the_nether run forceload query");
        p.s.in_world(NETHER, |s| s.load_now(&[(0, 0), (10, 0)]));
        let pig = |at: u32, uuid: &str| {
            format!(
                "execute in minecraft:the_nether run summon minecraft:pig {at} 70 0 {{NoAI:1b,NoGravity:1b,UUID:{uuid}}}"
            )
        };
        run(&mut p, &pig(2, "[I;1,2,3,4]"));
        run(&mut p, &pig(162, "[I;5,6,7,8]"));
        (p, dir)
    }

    /// A world only a portal arrival's ticket holds is searched (by selector and by UUID), and only
    /// the chunks around the ticket count. Before: the world was left out of the search as having
    /// no ticket, and the pig that came through the portal could not be found.
    #[test]
    fn a_portal_ticket_alone_keeps_a_world_in_the_search() {
        let (mut p, _dir) = nether_with_two_unheld_pigs("portal-ticket-search");
        assert_eq!(count(&mut p, "execute if entity @e[type=minecraft:pig]"), 0, "setup: no ticket yet");
        p.s.in_world(NETHER, |s| {
            s.portal_tickets.place((0, 0));
            s.portal_tickets.apply();
        });
        assert_eq!(count(&mut p, "execute if entity @e[type=minecraft:pig]"), 1, "the chunk the ticket holds");
        assert_eq!(count(&mut p, &format!("execute if entity {NEAR_UUID}")), 1, "by UUID, near the ticket");
        assert_eq!(count(&mut p, &format!("execute if entity {FAR_UUID}")), 0, "by UUID, far from it");
    }

    /// A selector limited to the source's world finds, in a world nobody stands in, only the
    /// entities of the chunks a ticket holds, like a search of every world. Before: the pig of a
    /// chunk nothing holds (kept in memory by our parked world, unloaded in the game) was found.
    #[test]
    fn a_world_limited_selector_skips_the_chunks_nothing_holds() {
        let (mut p, _dir) = nether_with_two_unheld_pigs("limited-held-chunks");
        let near_far =
            "execute in minecraft:the_nether positioned 162 70 0 if entity @e[type=minecraft:pig,distance=..5]";
        assert_eq!(count(&mut p, near_far), 0, "a chunk nothing holds");
        run(&mut p, "execute in minecraft:the_nether run forceload add 160 0");
        assert_eq!(count(&mut p, near_far), 1, "once forced");
        // The sort and the limit apply to what a ticket holds: the near pig is not held.
        let nearest = "execute in minecraft:the_nether positioned 0 70 0 if entity @e[type=minecraft:pig,sort=nearest,limit=1,distance=..200]";
        assert_eq!(count(&mut p, nearest), 1, "the held pig is taken");
        run(&mut p, "execute in minecraft:the_nether run forceload remove all");
        assert_eq!(count(&mut p, nearest), 0, "nothing held");
    }

    /// The same rule when the server already works in the world nobody stands in, as for the lines
    /// of a function run there or a command block of a forced chunk. Before: the rule only applied
    /// to a world visited for the search, so the answer depended on where the line was run from.
    #[test]
    fn the_chunks_nothing_holds_are_skipped_from_within_their_world() {
        let (mut p, dir) = nether_with_two_unheld_pigs("limited-held-from-within");
        let pack = dir.join("datapacks").join("t");
        let functions = pack.join("data").join("t").join("function");
        std::fs::create_dir_all(&functions).expect("pack folder");
        std::fs::write(pack.join("pack.mcmeta"), r#"{"pack":{"min_format":121,"max_format":121,"description":"t"}}"#)
            .expect("pack");
        let within = |p: &mut Probe, text: &str| {
            let mut src = p.s.server_source();
            src.dim = NETHER.to_owned();
            p.s.in_world(NETHER, |s| {
                let (done, value) = s.perform(src, text);
                if done { value } else { 0 }
            })
        };
        let near_far = "execute positioned 162 70 0 if entity @e[type=minecraft:pig,distance=..5]";
        assert_eq!(within(&mut p, near_far), 0, "a chunk nothing holds");
        run(&mut p, "execute in minecraft:the_nether run forceload add 160 0");
        assert_eq!(within(&mut p, near_far), 1, "once forced");
        let nearest = "execute positioned 0 70 0 if entity @e[type=minecraft:pig,sort=nearest,limit=1,distance=..5]";
        assert_eq!(within(&mut p, nearest), 0, "the pig beside is in a chunk nothing holds");
        // The same lines through a function, which runs in the world the chain names.
        for (name, line) in [("far", near_far), ("nearest", nearest)] {
            std::fs::write(functions.join(format!("{name}.mcfunction")), format!("return run {line}\n")).expect("pack");
        }
        run(&mut p, "reload");
        assert_eq!(count(&mut p, "execute in minecraft:the_nether run function t:far"), 1, "function, forced");
        assert_eq!(count(&mut p, "execute in minecraft:the_nether run function t:nearest"), 0, "function, not held");
    }

    /// `@s` with a position option tests the source's entity alone, never another entity that
    /// would pass, and whether or not a ticket holds its chunk. Before: in a world nobody stands
    /// in, such an `@s` searched the whole world and gave another entity.
    #[test]
    fn at_s_with_a_position_tests_the_source_alone() {
        let (mut p, _dir) = nether_with_two_unheld_pigs("at-s-position");
        run(&mut p, "execute in minecraft:the_nether run forceload add 160 0");
        run(
            &mut p,
            "execute in minecraft:the_nether run summon minecraft:pig 164 70 0 {NoAI:1b,NoGravity:1b,Tags:[\"beside\"]}",
        );
        // From beside the pig at x = 164: the one at x = 162 is not within 1 block, the other is.
        let from = "execute in minecraft:the_nether positioned 164 70 0";
        let far = format!("{from} as {FAR_UUID}");
        for candidate_view in [true, false] {
            p.s.cmd.paths.selector_candidate_view = candidate_view;
            assert_eq!(count(&mut p, &format!("{far} if entity @s[distance=..1]")), 0, "another pig is within 1");
            assert_eq!(count(&mut p, &format!("{far} if entity @s[distance=..5]")), 1, "itself within 5");
            let kept = format!("{far} as @s[distance=..5] if entity @s[tag=!beside]");
            assert_eq!(count(&mut p, &kept), 1, "`as` keeps the source");
            let boxed = format!("{far} if entity @s[dx=0,dy=0,dz=0]");
            assert_eq!(count(&mut p, &boxed), 0, "the box holds another pig");
        }
        p.s.cmd.paths.selector_candidate_view = true;
        // Just summoned in a chunk nothing holds: the source's entity all the same.
        let summoned =
            "execute in minecraft:the_nether positioned 2 70 0 summon minecraft:pig if entity @s[distance=..2]";
        assert_eq!(count(&mut p, summoned), 1, "a source no ticket holds");
    }

    /// `@s` of a LAN guest standing in another world than the host's, on a mount of that world:
    /// the mount is read there. Before: the guest counted as standing in the host's world, and the
    /// horse of the Nether was read in the overworld (its name unknown).
    #[test]
    fn a_guest_in_another_world_reads_its_vehicle_there() {
        let (mut p, _dir) = new_world("guest-vehicle-world");
        let (_guest, _keep) =
            crate::mobs::tests_spawn_paths::add_guest_with_packets(&mut p.s, "Guest", [0.5, -60.0, 0.5]);
        p.s.in_world(NETHER, |s| s.load_now(&[(0, 0)]));
        run(
            &mut p,
            "execute in minecraft:the_nether run summon minecraft:horse 2 100 2 {NoAI:1b,NoGravity:1b,CustomName:\"Bob\"}",
        );
        let horse = p.s.in_world(NETHER, |s| {
            let sel = parse("@e[type=minecraft:horse]").expect("selector");
            let src = s.server_source();
            s.select(&sel, &src)
        });
        let [E::Mob(horse)] = horse[..] else { panic!("one horse expected: {horse:?}") };
        let ctx = p.s.lan.as_mut().and_then(|l| l.guests[0].ctx.as_deref_mut()).expect("guest state");
        ctx.client_world = NETHER.to_owned();
        ctx.pos = [0.5, 100.0, 0.5];
        ctx.ride.vehicle = Some(horse);
        assert_eq!(p.s.other_world_holding(E::OtherPlayer(ctx_id(&p))), Some(NETHER), "the guest's world");
        let _ = p.take_events();
        let said = run(&mut p, "execute as Guest on vehicle run say test");
        let said = format!("{said:?}");
        assert!(said.contains("Bob"), "the vehicle named where it stands: {said}");
        p.s.lan_close();
    }

    fn ctx_id(p: &Probe) -> i32 {
        p.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_deref()).expect("guest state").player_id
    }

    /// A lightning bolt summoned by the chain is the source's entity: `@s` finds it while it
    /// lives, in the world it was summoned in, with or without options and by both searches.
    /// Before: the lists searched held no bolt and the chain stopped.
    #[test]
    fn a_summoned_bolt_is_found_by_at_s() {
        let (mut p, _dir) = new_world("bolt-at-s");
        run(&mut p, "execute in minecraft:the_nether run forceload query");
        let selectors = [
            ("@s", 1),
            ("@s[type=minecraft:lightning_bolt]", 1),
            ("@s[type=!minecraft:lightning_bolt]", 0),
            ("@s[distance=..5]", 1),
            ("@s[distance=5..]", 0),
            ("@s[x=1,y=69,z=1,dx=1,dy=1,dz=1]", 1),
            ("@s[tag=]", 1),
            ("@s[name=nobody]", 0),
        ];
        for candidate_view in [true, false] {
            p.s.cmd.paths.selector_candidate_view = candidate_view;
            for world in ["overworld", "the_nether"] {
                for (selector, found) in selectors {
                    let text = format!(
                        "execute in minecraft:{world} positioned 2 70 2 summon minecraft:lightning_bolt if entity {selector}"
                    );
                    assert_eq!(count(&mut p, &text), found, "candidate view {candidate_view}: {text}");
                }
                // Where it stands, read in place in a parked world or by a visit.
                let text = format!(
                    "execute in minecraft:{world} positioned 2 70 2 summon minecraft:lightning_bolt \
                     positioned 90 70 90 at @s if entity @s[distance=..1]"
                );
                assert_eq!(count(&mut p, &text), 1, "{text}");
            }
        }
    }

    /// The source's entity of a parked world read in place gives what a visit of that world gives,
    /// with fewer world exchanges (`RUSTCRAFT_OPT_OWN_RECORD_IN_PLACE`).
    #[test]
    fn reading_the_own_entity_in_place_matches_a_visit_of_its_world() {
        let (mut p, _dir) = new_world("own-record-in-place");
        run(&mut p, "execute in minecraft:the_nether run forceload add 0 0");
        p.s.in_world(NETHER, |s| s.load_now(&[(0, 0)]));
        run(&mut p, "scoreboard objectives add o dummy");
        run(
            &mut p,
            "execute in minecraft:the_nether run summon minecraft:pig 2 70 0 {NoAI:1b,NoGravity:1b,Tags:[\"nether\"]}",
        );
        run(&mut p, "execute in minecraft:the_nether run scoreboard players set @e[tag=nether] o 5");
        let commands = [
            "execute as @e[tag=nether] if score @s o matches 5",
            "execute as @e[tag=nether] at @s if entity @e[tag=nether,distance=..1]",
            "execute as @e[tag=nether] at @s positioned ~ ~1 ~ if entity @e[tag=nether,distance=..1.5]",
        ];
        // The in-place read checks itself against a visit of the world while tests run, which
        // costs the exchanges it saves: the same answers first, the exchanges counted unchecked.
        for checked in [true, false] {
            crate::mobs::index::set_verify(checked);
            for text in commands {
                let mut results = Vec::new();
                for in_place in [true, false] {
                    p.s.cmd.paths.own_record_in_place = in_place;
                    let before = p.s.chunk_map_swaps;
                    let found = count(&mut p, text);
                    results.push((found, p.s.chunk_map_swaps - before));
                }
                assert_eq!((results[0].0, results[1].0), (1, 1), "{text}: found in place, by a visit");
                if !checked {
                    assert!(results[0].1 < results[1].1, "{text}: exchanges in place, by a visit: {results:?}");
                }
            }
        }
        crate::mobs::index::set_verify(true);
    }

    /// The index of a world in a search that found entities in several is not cut at 256 worlds:
    /// the entities of worlds 0 and 300 of a list are each read in their own.
    #[test]
    fn a_search_names_more_than_256_worlds() {
        let (mut p, _dir) = new_world("many-worlds");
        let home = p.s.dim.name.clone();
        let found = FoundEntities::SeveralWorlds {
            entities: vec![(E::Player, 300), (E::Player, 0), (E::Player, 256)],
            worlds: vec![home; 301],
        };
        let mut reads = 0;
        let out = p.s.read_found(&found, |_, _| {
            reads += 1;
            reads
        });
        // Each world is visited once, in index order; the results come back in the found order.
        assert_eq!(out, vec![3, 1, 2], "an entity of a world past 255 not read, or read in another world");
    }
}
