//! The player a mob deals with in a game open to the local network.
//!
//! A mob's code names "the player" (`Ent::Player`): the player installed while it ticks, the one
//! the entity walk installed (the host in its own world). A mob that picked another player of its
//! world (a target search, a hit from them) is bound to that player by entity id and ticks with
//! that player installed, so everything it does with "the player" (chase, attack, stare, anger,
//! the credit of its death) concerns them, like the game's mobs whose target is any player.
//! Unbound (always in singleplayer), it keeps the walk's player.

use super::mob::{Ent, Mob};
use crate::server::Server;

/// A living player standing in the world the server works in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlayerHere {
    /// Seat for `switch_installed_player` (`None`: the host).
    pub seat: Option<usize>,
    pub id: i32,
    /// Profile, what a world's boss bar registers.
    pub uuid: u128,
    pub pos: [f64; 3],
    pub game_mode: i32,
}

/// The players standing in a world: the host and the seven guest seats at most.
pub(crate) type PlayersHere = smallvec::SmallVec<[PlayerHere; 8]>;

impl Mob {
    /// Entity id of the player this mob deals with (`None`: the walk's player).
    pub(crate) fn bound_player(&self) -> Option<i32> {
        self.bound_player_id.map(std::num::NonZeroI32::get)
    }

    /// The mob now deals with the player of entity `id`.
    pub(crate) fn bind_to_player(&mut self, id: i32) {
        self.bound_player_id = std::num::NonZeroI32::new(id);
    }

    /// The bound player is not in the mob's world (gone to another world, out of the game, or
    /// dead): the mob stops chasing them, instead of turning on the player installed instead.
    /// It stays bound to them while that matters: a neutral mob's anger at them lasts its time,
    /// as in the game, where it names that player wherever they are (back within it, they are
    /// attacked again); a running target objective stops at its next test instead of going on
    /// with the player installed, and so does the charge of a nautilus. Then it forgets them.
    pub(crate) fn bound_player_absent(&mut self, now: i64) {
        self.stop_chasing_the_player();
        let angry_at_them = self.anger_target == Some(Ent::Player) && self.anger_end > 0 && self.anger_end > now;
        let in_nautilus_brain = self.sea.brain.as_ref().is_some_and(|b| b.may_name_a_player());
        if !angry_at_them && !in_nautilus_brain && !self.targets.running(|_| true) {
            self.bound_player_id = None;
            if self.anger_target == Some(Ent::Player) {
                self.anger_target = None;
            }
        }
    }

    /// The target, attacker and attack memory naming "the player" are dropped.
    fn stop_chasing_the_player(&mut self) {
        if self.target == Some(Ent::Player) {
            self.target = None;
            // An enderman loses its speed, its open mouth and its stare with its target.
            Server::enderman_target_changed(self, Some(Ent::Player));
        }
        if matches!(self.last_hurt_by_mob, Some((Ent::Player, _))) {
            self.last_hurt_by_mob = None;
        }
        if let Some(b) = self.bm.brain.as_mut()
            && b.mem.attack.v == Some(Ent::Player)
        {
            b.mem.attack.erase();
        }
    }

    /// The mob takes `target` from `caller` (a call for help, a reinforcement): a player target
    /// is the caller's player, so the mob is bound like the caller.
    pub(crate) fn take_target_from(&mut self, caller: &Mob, target: Ent) {
        self.target = Some(target);
        if target == Ent::Player {
            self.bound_player_id = caller.bound_player_id;
        }
    }

    /// Whether "the player" of this mob is the player of entity `id` (an unbound mob means the
    /// walk's player, whoever that is).
    pub(crate) fn may_mean_player(&self, id: i32) -> bool {
        self.bound_player().is_none_or(|bound| bound == id)
    }
}

impl Server {
    /// The living players standing in the world the server works in, the installed one first
    /// (when it stands here), then the others in seat order. An open world holds eight players
    /// at most: the list stays on the stack.
    pub(crate) fn players_standing_here(&self) -> PlayersHere {
        let installed = (self.player_stands_here() && !self.life.vit.dead).then(|| PlayerHere {
            seat: self.installed_seat(),
            id: self.player_id,
            uuid: self.uuid,
            pos: self.pos,
            game_mode: self.game_mode,
        });
        let others = self.kept_players().filter(|(_, c)| !c.vit.dead && self.stands_here(&c.client_world));
        let others =
            others.map(|(seat, c)| PlayerHere { seat, id: c.player_id, uuid: c.uuid, pos: c.pos, game_mode: c.game_mode });
        installed.into_iter().chain(others).collect()
    }

    /// Seats of the players of the world the server works in, the installed one first (`None`: the
    /// host), spectators and the dead not yet removed included: the game's player list of a world.
    /// Read before the loop that installs them in turn (`as_player`), whoever is installed.
    pub(crate) fn seats_of_players_here(&self) -> smallvec::SmallVec<[Option<usize>; 8]> {
        let installed = self.player_stands_here() && !self.life.vit.removed_after_death();
        let others = self.kept_players().filter(|(_, c)| !c.vit.removed_after_death() && self.stands_here(&c.client_world));
        installed.then(|| self.installed_seat()).into_iter().chain(others.map(|(seat, _)| seat)).collect()
    }

    /// Seats of the living players of this world, spectators aside, whose box touches `area`, the
    /// installed one first (`None`: the host): what the game's search of the players in a box
    /// finds.
    pub(crate) fn seats_of_players_touching(&self, area: &rc_physics::Aabb) -> smallvec::SmallVec<[Option<usize>; 8]> {
        let mut seats = smallvec::SmallVec::new();
        if self.player_stands_here() && !self.life.vit.dead && self.game_mode != 3 && self.player_aabb().intersects(area) {
            seats.push(self.installed_seat());
        }
        let others = self.kept_players().filter(|(_, c)| !c.vit.dead && c.game_mode != 3 && self.stands_here(&c.client_world));
        seats.extend(others.filter(|(_, c)| super::guest_box(c).intersects(area)).map(|(seat, _)| seat));
        seats
    }

    /// Position of a living player of this world drawn by the world random, like the game's
    /// random player of a world (spectators count); `None`, without a draw, when there is none.
    pub(crate) fn random_living_player_here(&mut self) -> Option<[f64; 3]> {
        let players = self.players_standing_here();
        if players.is_empty() {
            return None;
        }
        let i = self.mobs.rng.next_int_bound(players.len() as i32) as usize;
        Some(players[i].pos)
    }

    /// The players of this world other than spectators closer than `range` to `pos`, nearest
    /// first, written into `out` (a brain's nearby players sensor, its list refilled in place).
    pub(crate) fn players_within(&self, pos: [f64; 3], range: f64, out: &mut Vec<i32>) {
        let mut near: smallvec::SmallVec<[(f64, i32); 8]> = self
            .players_standing_here()
            .into_iter()
            .filter(|p| p.game_mode != 3)
            .map(|p| (super::mth::dist2(p.pos, pos), p.id))
            .filter(|&(d, _)| d < range * range)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.clear();
        out.extend(near.into_iter().map(|(_, id)| id));
    }

    /// Seat of the living player of entity `id` standing in the world the server works in (the
    /// installed one included).
    pub(crate) fn seat_of_player_here(&self, id: i32) -> Option<Option<usize>> {
        if id == self.player_id {
            return (self.player_stands_here() && !self.life.vit.dead).then(|| self.installed_seat());
        }
        let mut here = self.kept_players().filter(|(_, c)| !c.vit.dead && self.stands_here(&c.client_world));
        here.find(|(_, c)| c.player_id == id).map(|(seat, _)| seat)
    }

    /// Seat of the player of profile `uuid` in the world the server works in (the installed one
    /// included), spectators and the dead not yet removed included.
    pub(crate) fn seat_of_profile_here(&self, uuid: u128) -> Option<Option<usize>> {
        if uuid == self.uuid {
            return (self.player_stands_here() && !self.life.vit.removed_after_death()).then(|| self.installed_seat());
        }
        let mut here = self.kept_players().filter(|(_, c)| !c.vit.removed_after_death() && self.stands_here(&c.client_world));
        here.find(|(_, c)| c.uuid == uuid).map(|(seat, _)| seat)
    }

    /// Runs `f` with the player of seat `seat`, who stands in the world the server works in,
    /// installed, then puts back the player found.
    pub(crate) fn with_player_here<R>(&mut self, seat: Option<usize>, f: impl FnOnce(&mut Server) -> R) -> R {
        let before = self.installed_seat();
        self.switch_installed_player(seat);
        let r = f(self);
        self.switch_installed_player(before);
        r
    }

    /// Installs, for mob `m`, the player of seat `seat`: the lines of sight the mob already traced
    /// to "the player" this tick were to the previous one.
    pub(crate) fn install_player_for_mob(&mut self, m: &mut Mob, seat: Option<usize>) {
        if self.installed_seat() != seat {
            self.switch_installed_player(seat);
            m.sight.retain(|(e, _)| *e != Ent::Player);
        }
    }

    /// Ticks mob `m` with the player it is bound to installed (`tick`), then puts the walk's
    /// player back, also when the tick bound it to another one. A mob whose bound player is not
    /// in its world, the walk's player included, stops chasing them
    /// ([`Mob::bound_player_absent`]); a mob carrying the installed player keeps it (its riding
    /// state).
    pub(crate) fn with_mob_player(&mut self, m: &mut Mob, tick: impl FnOnce(&mut Server, &mut Mob)) {
        if self.lan.is_none() {
            return tick(self, m);
        }
        let walk_player = self.installed_seat();
        if let Some(id) = m.bound_player() {
            match self.seat_of_player_here(id) {
                Some(seat) if !self.carries_player(m) => self.install_player_for_mob(m, seat),
                Some(_) => {}
                None => m.bound_player_absent(self.time),
            }
        }
        tick(self, m);
        self.switch_installed_player(walk_player);
    }

    /// Seat of the owner of the tamed animal `m`, found by profile among the living players of its
    /// world, when that player is not the one installed. `None`: nobody to install (always in
    /// singleplayer), an owner in another world or out of the game included.
    pub(crate) fn seat_of_owner_not_installed(&self, m: &Mob) -> Option<Option<usize>> {
        if self.lan.is_none() || !m.tame || !super::species::tamable(m.kind) || self.carries_player(m) {
            return None;
        }
        let owner = m.owner.filter(|&o| o != self.uuid)?;
        self.players_standing_here().into_iter().find(|p| p.uuid == owner).map(|p| p.seat)
    }

    /// Runs `f`, a goal of the tamed animal `m` about its owner, with that owner (seat `owner`)
    /// installed; then puts back the player installed before, or installs the one `f` bound the
    /// animal to (its owner's enemy).
    pub(crate) fn with_owner_installed<R>(
        &mut self,
        m: &mut Mob,
        owner: Option<usize>,
        f: impl FnOnce(&mut Server, &mut Mob) -> R,
    ) -> R {
        let (before, bound) = (self.installed_seat(), m.bound_player());
        self.install_player_for_mob(m, owner);
        let r = f(self, m);
        let bound_since = m.bound_player().filter(|_| m.bound_player() != bound);
        let after = bound_since.and_then(|id| self.seat_of_player_here(id)).unwrap_or(before);
        self.install_player_for_mob(m, after);
        r
    }

    /// The last attacker of the installed player it still remembers, or its last victim
    /// (`victim`): who, the entity id when it is another player, and when. An attacker who died
    /// since is forgotten, even back in the game; so is a victim ([`Self::forget_the_old_player`]).
    pub(crate) fn foe_of_installed_player(&self, victim: bool) -> Option<(Ent, Option<i32>, i32)> {
        let s = &self.mobs;
        let (mob, player) = if victim {
            (s.player_hit, s.player_hit_player)
        } else {
            // A mob's hit is forgotten by the player's tick after 100 ticks; a player's stays for
            // the credit of a death, dated.
            let remembered = |&(_, at): &(i32, i32)| !s.player_attacker_died && s.player_ticks - at <= 100;
            (s.player_hurt_by, s.player_hurt_by_player.filter(remembered))
        };
        mob.map(|(e, at)| (e, None, at)).or_else(|| player.map(|(id, at)| (Ent::Player, Some(id), at)))
    }

    /// The installed player dies: the players of its world it hurt no longer have it as their last
    /// attacker (the credit of their death stays). In another world, they do not see it die.
    pub(crate) fn forget_dead_attacker(&mut self) {
        let (id, world) = (self.player_id, self.client_world.as_str());
        let Some(lan) = self.lan.as_deref_mut() else { return };
        for c in lan.guests.iter_mut().filter_map(|g| g.ctx.as_deref_mut()) {
            if c.client_world == world && c.player_hurt_by_player.is_some_and(|(by, _)| by == id) {
                c.player_attacker_died = true;
            }
        }
    }

    /// The installed player becomes a new entity (respawn, end of the credits) under the same id:
    /// the other players' last victim was the old one, forgotten.
    pub(crate) fn forget_the_old_player(&mut self) {
        let id = self.player_id;
        let Some(lan) = self.lan.as_deref_mut() else { return };
        for c in lan.guests.iter_mut().filter_map(|g| g.ctx.as_deref_mut()) {
            c.player_hit_player = c.player_hit_player.filter(|&(victim, _)| victim != id);
        }
    }

    /// Runs `test` with the player of entity `id`, whom the owner of `m` (the installed player)
    /// fought, installed, then puts the owner back; false when that player is not here.
    pub(crate) fn owners_enemy_passes(
        &mut self,
        m: &mut Mob,
        id: i32,
        test: impl FnOnce(&mut Server, &mut Mob) -> bool,
    ) -> bool {
        let Some(enemy) = self.seat_of_player_here(id) else { return false };
        let owner = (self.installed_seat(), self.name.clone());
        self.install_player_for_mob(m, enemy);
        let passes = !self.refuses_player_damage(&owner.1) && test(self, m);
        self.install_player_for_mob(m, owner.0);
        passes
    }

    /// Whether target `t` of mob `m` is the mob's: any mob, or "the player" when the installed
    /// one is the player the mob deals with (bound to a player away from its world, the mob does
    /// not go on with whoever is installed instead).
    pub(crate) fn is_mobs_player(&self, m: &Mob, t: Ent) -> bool {
        t != Ent::Player || m.may_mean_player(self.player_id)
    }

    /// The installed player becomes the one mob `m` deals with (it hit the mob, or the mob
    /// noticed them): only on the local network, where several players may be meant.
    pub(crate) fn bind_mob_to_installed_player(&self, m: &mut Mob) {
        if self.lan.is_some() {
            m.bind_to_player(self.player_id);
        }
    }

    /// The player of this world a search of mob `m` picks: the candidates ordered by `rank`
    /// (lower first; at equal rank the installed player, then by seat), the first one passing
    /// `test`, run with that player installed. The mob is bound to the one picked, who stays
    /// installed for the rest of its tick; nobody passing, the player installed before stays.
    /// In singleplayer only the player is tried, as before.
    pub(crate) fn pick_player(
        &mut self,
        m: &mut Mob,
        rank: impl Fn([f64; 3]) -> f64,
        mut test: impl FnMut(&mut Server, &mut Mob) -> bool,
    ) -> bool {
        if self.lan.is_none() {
            return test(self, m);
        }
        let before = self.installed_seat();
        let mut candidates = self.players_standing_here();
        // Stable: equal ranks keep the installed player first, then the seat order.
        candidates.sort_by(|a, b| rank(a.pos).total_cmp(&rank(b.pos)));
        for c in candidates {
            self.install_player_for_mob(m, c.seat);
            if test(self, m) {
                m.bind_to_player(c.id);
                return true;
            }
        }
        self.install_player_for_mob(m, before);
        false
    }

    /// [`Self::pick_player`] by distance to `from`: the nearest player passing `test`.
    pub(crate) fn pick_nearest_player(
        &mut self,
        m: &mut Mob,
        from: [f64; 3],
        test: impl FnMut(&mut Server, &mut Mob) -> bool,
    ) -> bool {
        self.pick_player(m, |p| super::mth::dist2(p, from), test)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobs::species::Kind;

    /// An enderman chasing a player who leaves its world calms down like one whose target died: no
    /// more speed bonus, mouth closed, no longer stared at. Before: it kept all three until it took
    /// and lost another target.
    #[test]
    fn an_enderman_calms_down_when_its_player_leaves() {
        let (mut p, _dir) = crate::tests_g3f13::open("enderman-player-gone");
        let mut m = p.s.new_mob(Kind::Enderman, [8.5, -60.0, 8.5], 0.0);
        let calm_speed = m.attrs.speed.value();
        m.bind_to_player(7);
        m.target = Some(Ent::Player);
        Server::enderman_target_changed(&mut m, None);
        m.stared_at = true;
        assert!(m.creepy && m.attrs.speed.value() > calm_speed, "chasing");
        m.bound_player_absent(p.s.time);
        assert_eq!((m.target, m.creepy, m.stared_at), (None, false, false));
        assert_eq!(m.attrs.speed.value(), calm_speed, "speed bonus kept");
    }
}
