//! What the living decorations push at the end of their tick, and what pushes them. A mannequin is
//! an ordinary living entity: it pushes everything its box touches (mobs, players, vehicles, other
//! mannequins), under the teams' collision rules and the cramming rule, and moves aside when one of
//! them pushes it. An armor stand is never pushed; it only pushes the plain minecarts right on top
//! of it and slides back by what their rule returns.

use rc_physics::Aabb;
use rc_proto::nbt::Nbt;

use super::living_tick::has_physics;
use super::{DKind, chunk_of, mannequin};
use crate::minecart::CKind;
use crate::mobs::body::PushTeamFilter;
use crate::mobs::mth::dist2;
use crate::nbtio;
use crate::server::Server;

/// Squared distance within which an armor stand pushes a plain minecart.
const STAND_CART_REACH: f64 = 0.2;

fn position(e: &Nbt) -> [f64; 3] {
    nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default()
}

impl Server {
    /// The pushes of living decoration `i`, after its freezing and before its tracking.
    pub(super) fn living_pushes(&mut self, i: usize, stand: bool) {
        if stand { self.stand_pushes_carts(i) } else { self.mannequin_pushes(i) }
    }

    fn stand_pushes_carts(&mut self, i: usize) {
        if self.carts.list.is_empty() {
            return;
        }
        let Some(e) = self.live_nbt(i).filter(|e| has_physics(e, true)) else { return };
        let Some(bbox) = self.deco_box(e) else { return };
        let (pos, id) = (position(e), self.deco.live[i].id);
        let mut returned = [0.0; 3];
        for c in self.carts.list.iter_mut().flatten() {
            if c.removed || c.kind != CKind::Rideable || dist2(pos, c.pos) > STAND_CART_REACH || !c.bbox().intersects(&bbox) {
                continue;
            }
            if !c.carries(id)
                && let Some((xa, za)) = Self::cart_pushed_by(c, pos)
            {
                returned = [returned[0] + xa, 0.0, returned[2] + za];
            }
        }
        if returned != [0.0; 3] {
            self.deco_push_at(i, returned);
        }
    }

    /// Mannequin `i` against everything it touches; `returned` adds up its own share.
    fn mannequin_pushes(&mut self, i: usize) {
        let Some(e) = self.live_nbt(i) else { return };
        let Some(bbox) = self.deco_box(e) else { return };
        let id = self.deco.live[i].id;
        let pushable = self.mannequin_pushable(e) && self.rides.riders(id).is_empty();
        let (pos, uuid) = (position(e), nbtio::uuid(e.get("UUID")).unwrap_or(0));
        // What shares its root vehicle crowds it but is not pushed.
        let root = self.root_of_entity(id);
        let team = self.push_team(Some(uuid));
        let mut riders = 0;
        let mut mobs = Vec::new();
        for (slot, o) in self.mobs.list.slots().iter().enumerate() {
            if let Some(o) = o
                && o.alive()
                && o.may_touch(&bbox)
                && o.bbox().intersects(&bbox)
                && self.mob_pushable(o)
                && self.push_team_allows_mob(team, o)
            {
                mobs.push(slot);
                riders += i32::from(o.mount.vehicle.is_some());
            }
        }
        let mut carts = Vec::new();
        self.carts_touching(&bbox, team, &mut carts);
        let mannequins = self.mannequins_pushed_in(&bbox, team, Some(i));
        let mut players = Vec::new();
        if self.game_mode != 3
            && !self.life.vit.dead
            && self.player_stands_here()
            && self.player_aabb().intersects(&bbox)
            && self.push_team_allows(team, None)
        {
            let apart = self.root_of(self.player_id, self.player_seat_or_vehicle()) != root;
            players.push((self.installed_seat(), self.pos, apart));
            riders += i32::from(self.player_riding_any());
        }
        for (seat, c) in self.kept_players() {
            if c.game_mode != 3
                && !c.vit.dead
                && self.stands_here(&c.client_world)
                && crate::mobs::guest_box(c).intersects(&bbox)
                && self.push_team_allows_player(team, &c.name)
            {
                players.push((seat, c.pos, self.root_of(c.player_id, c.vehicle_id()) != root));
                riders += i32::from(c.vehicle_id().is_some());
            }
        }
        let touched = (mobs.len() + carts.len() + mannequins.len() + players.len()) as i32;
        if touched == 0 {
            return;
        }
        let max = self.mob_rule_int("minecraft:max_entity_cramming", 24);
        if max > 0 && touched > max - 1 && self.mobs.rng.next_int_bound(4) == 0 && touched - riders > max - 1 {
            self.mannequin_hurt(id, "minecraft:cramming", 6.0, None, None);
        }
        // The general push moves it only if it can be pushed; a minecart's own rule always does.
        let (mut general, mut from_carts) = ([0.0; 2], [0.0; 2]);
        let add = |sum: &mut [f64; 2], given: Option<(f64, f64)>| {
            if let Some((xa, za)) = given {
                *sum = [sum[0] + xa, sum[1] + za];
            }
        };
        for slot in mobs {
            let Some(o) = self.mobs.list.slots()[slot].as_ref() else { continue };
            let apart = self.root_of(o.id, o.mount.vehicle) != root;
            if !apart || o.sleeping_in().is_some() || crate::mobs::illagers::no_physics(o) {
                continue;
            }
            let given = Self::entity_push_amount(o.pos(), pos);
            let (id, carries) = (o.id, !o.mount.passengers.is_empty());
            if let Some((xa, za)) = given
                && !carries
                && let Some(o) = self.mobs.get_mut(id)
            {
                o.vel[0] -= xa;
                o.vel[2] -= za;
                o.needs_sync = true;
            }
            add(&mut general, given);
        }
        for slot in carts {
            let Some(vehicle) = self.carts.list[slot].as_ref().map(|c| self.root_of_entity(c.id)) else { continue };
            let Some(c) = self.carts.list[slot].as_mut() else { continue };
            if !c.kind.is_boat() {
                // A minecart's own rule only leaves out who sits in it.
                if !c.carries(id) {
                    add(&mut from_carts, Self::cart_pushed_by(c, pos));
                }
            } else if vehicle != root && pos[1] <= c.pos[1] {
                add(&mut general, Self::entity_push_amount(c.pos, pos));
                crate::boat::physics::boat_moves_aside(c, pos);
            }
        }
        let installed = self.installed_seat();
        for (seat, player, _) in players.into_iter().filter(|p| p.2) {
            let given = Self::entity_push_amount(player, pos);
            // Its own share, in the velocity the server keeps for that player.
            if let Some((xa, za)) = given {
                self.switch_installed_player(seat);
                self.player_pushed_apart(-xa, -za);
            }
            add(&mut general, given);
        }
        self.switch_installed_player(installed);
        for j in mannequins {
            if self.root_of_entity(self.deco.live[j].id) == root {
                continue;
            }
            add(&mut general, self.mannequin_pushed_by(j, pos));
        }
        if !pushable {
            general = [0.0; 2];
        }
        let own = [general[0] + from_carts[0], 0.0, general[1] + from_carts[1]];
        if own != [0.0; 3] {
            self.deco_push_at(i, own);
        }
    }

    /// Whether a push moves the mannequin of compound `e`: alive, not on a climbable block, in a
    /// chunk whose entities tick (elsewhere the pushes would add up).
    pub(super) fn mannequin_pushable(&self, e: &Nbt) -> bool {
        let pos = position(e);
        mannequin::health(e) > 0.0 && !self.climbs_at(crate::mobs::mth::block_of(pos)) && self.entities_tick_in(chunk_of(pos))
    }

    /// The mannequins (registry entries, `except` left out) whose box touches `bbox` and that take
    /// the push of an entity of team filter `team`. Nothing to look for in a world without any.
    pub(crate) fn mannequins_pushed_in(&self, bbox: &Aabb, team: PushTeamFilter, except: Option<usize>) -> Vec<usize> {
        if self.deco.mannequins == 0 {
            return Vec::new();
        }
        let takes_push = |i: usize| {
            let l = &self.deco.live[i];
            !l.removed
                && l.kind == DKind::Mannequin
                && self.live_nbt(i).is_some_and(|e| {
                    self.deco_box(e).is_some_and(|b| b.intersects(bbox))
                        && self.mannequin_pushable(e)
                        && self.push_team_allows(team, nbtio::uuid(e.get("UUID")))
                })
        };
        (0..self.deco.live.len()).filter(|&i| Some(i) != except && takes_push(i)).collect()
    }

    /// The general push of an entity at `other` on mannequin `i`, found by
    /// [`Server::mannequins_pushed_in`]: it moves aside; returns the share of the one who pushes
    /// (`None`: too close to have a direction).
    pub(crate) fn mannequin_pushed_by(&mut self, i: usize, other: [f64; 3]) -> Option<(f64, f64)> {
        let (xa, za) = Self::entity_push_amount(position(self.live_nbt(i)?), other)?;
        if self.rides.riders(self.deco.live[i].id).is_empty() {
            self.deco_push_at(i, [-xa, 0.0, -za]);
        }
        Some((xa, za))
    }

    /// Position and identifier of mannequin `i` of the registry.
    pub(crate) fn mannequin_place(&self, i: usize) -> ([f64; 3], i32) {
        (self.live_nbt(i).map(position).unwrap_or_default(), self.deco.live[i].id)
    }
}
