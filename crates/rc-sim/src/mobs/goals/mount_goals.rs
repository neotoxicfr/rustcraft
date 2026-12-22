//! Goals specific to mounts (F04): wild run of the untamed mounted horse, random rearing,
//! llama spitting and caravan, llama targeting (retaliation that stops after a spit,
//! wild wolves at reduced range), skeleton horse trap.

use super::super::mob::{Ent, Mob};
use super::super::mounts;
use super::{Goal, LOOK, MOVE, TARGET};
use crate::server::Server;

#[derive(Debug, Clone)]
pub enum MGoal {
    /// Mounted without being tamed, runs off at random then throws off.
    RunAround { speed: f64, pos: [f64; 3] },
    /// Spontaneous rearing (counter specific to the goal).
    RandomStand { next: i32 },
    /// The llama's ranged attack objective (spit), fixed interval 40, range 20.
    Spit { speed: f64, target: Option<Ent>, attack_time: i32, see: i32 },
    /// The llama's caravan-following objective.
    Caravan { speed: f64, dist_check: i32 },
    /// Llama retaliation: stops as soon as it has spat.
    LlamaHurtBy(Box<Goal>),
    /// Nearest untamed wolf, follow range ×0.25.
    WolfTarget(Box<Goal>),
    /// The skeleton trap objective.
    Trap,
    /// Trader llama held by its trader: targets the trader's last attacker (once
    /// per hit, from the instant of the hit).
    DefendTrader { base: super::TBase, stamp: i32, by: Option<Ent> },
}

impl MGoal {
    pub fn flags(&self) -> u8 {
        match self {
            MGoal::RunAround { .. } | MGoal::Caravan { .. } => MOVE,
            MGoal::Spit { .. } => MOVE | LOOK,
            MGoal::LlamaHurtBy(_) | MGoal::WolfTarget(_) | MGoal::DefendTrader { .. } => TARGET,
            MGoal::RandomStand { .. } | MGoal::Trap => 0,
        }
    }

    pub fn every_tick(&self) -> bool {
        matches!(self, MGoal::RandomStand { .. } | MGoal::Spit { .. })
    }
}

/// Follow range divided by 4 for the duration of a call (overridden).
const WOLF_RANGE: &str = "rustcraft:llama_wolf_range";

/// Runs `f` with the follow range of `m` quartered. The factor is a transient entry pushed after
/// the mob's own modifiers and taken off again by itself: neither `set_mod` (which would replace
/// a modifier the mob carries under the same id) nor `remove_mod` (which would also forget that
/// it is permanent, so that a saved modifier of that id vanished from the save) is used.
fn with_quarter_range<R>(m: &mut Mob, f: impl FnOnce(&mut Mob) -> R) -> R {
    const FACTOR: (&str, f64, i32) = (WOLF_RANGE, -0.75, 2);
    m.attrs.follow.mods.push(FACTOR);
    let r = f(m);
    if let Some(i) = m.attrs.follow.mods.iter().rposition(|x| *x == FACTOR) {
        m.attrs.follow.mods.remove(i);
    }
    r
}

impl Server {
    pub(crate) fn mount_can_use(&mut self, g: &mut MGoal, m: &mut Mob) -> bool {
        match g {
            MGoal::RunAround { pos, .. } => {
                if mounts::mob_controlled(m) || mounts::is_tamed(m) || m.mount.passengers.is_empty() {
                    return false;
                }
                match self.default_random_pos(m, 5, 4) {
                    Some(p) => {
                        *pos = p;
                        true
                    }
                    None => false,
                }
            }
            MGoal::RandomStand { next } => {
                *next += 1;
                if *next > 0 && m.rng.next_int_bound(1000) < *next {
                    *next = -m.kind.info().ambient_interval;
                    !mounts::immobile(m) && m.rng.next_int_bound(10) == 0
                } else {
                    false
                }
            }
            MGoal::Spit { target, .. } => match m.target {
                Some(t) if self.ent_alive(t) => {
                    *target = Some(t);
                    true
                }
                _ => false,
            },
            MGoal::Caravan { .. } => self.caravan_can_use(m),
            MGoal::LlamaHurtBy(inner) => self.goal_can_use(inner, m),
            MGoal::WolfTarget(inner) => with_quarter_range(m, |m| self.goal_can_use(inner, m)),
            MGoal::Trap => m.mount.trap && self.player_near_alive(m.pos(), 10.0),
            MGoal::DefendTrader { base, stamp, by } => {
                let Some(super::super::leash::Holder::Mob(tid)) = super::super::leash::holder(m) else {
                    return false;
                };
                let Some(t) = self.mobs.get(tid).filter(|t| t.kind == super::super::species::Kind::WanderingTrader)
                else {
                    return false;
                };
                let (hurt, bound) = (t.last_hurt_by_mob, t.bound_player());
                *by = hurt.map(|h| h.0);
                let ts = hurt.map_or(0, |h| h.1);
                let Some((who, _)) = hurt else { return false };
                if ts == *stamp {
                    return false;
                }
                // "The player" who hit the trader is the one the trader is bound to, who may be a
                // guest: the llama judges and chases them, not whoever it ticks with. Away from
                // this world (or dead), they are not a target.
                let Some(id) = bound.filter(|_| who == Ent::Player) else {
                    return self.target_can_attack(base, m, who, true, true);
                };
                let Some(seat) = self.seat_of_player_here(id) else { return false };
                let before = self.installed_seat();
                self.install_player_for_mob(m, seat);
                if self.target_can_attack(base, m, who, true, true) {
                    m.bind_to_player(id);
                    true
                } else {
                    self.install_player_for_mob(m, before);
                    false
                }
            }
        }
    }

    pub(super) fn mount_can_continue(&mut self, g: &mut MGoal, m: &mut Mob) -> bool {
        match g {
            MGoal::RunAround { .. } => !mounts::is_tamed(m) && !m.nav.is_done() && !m.mount.passengers.is_empty(),
            MGoal::RandomStand { .. } => false,
            MGoal::Spit { target, .. } => {
                let now = matches!(m.target, Some(t) if self.ent_alive(t));
                if now {
                    *target = m.target;
                    return true;
                }
                target.is_some_and(|t| self.ent_alive(t)) && !m.nav.is_done()
            }
            MGoal::Caravan { speed, dist_check } => self.caravan_can_continue(m, speed, dist_check),
            MGoal::LlamaHurtBy(inner) => {
                if m.mount.did_spit {
                    m.mount.did_spit = false;
                    return false;
                }
                self.goal_can_continue(inner, m)
            }
            MGoal::WolfTarget(inner) => with_quarter_range(m, |m| self.goal_can_continue(inner, m)),
            MGoal::Trap => m.mount.trap && self.player_near_alive(m.pos(), 10.0),
            MGoal::DefendTrader { base, .. } => self.target_continue(base, m),
        }
    }

    pub(crate) fn mount_start(&mut self, g: &mut MGoal, m: &mut Mob) {
        match g {
            MGoal::RunAround { speed, pos } => {
                let (s, p) = (*speed, *pos);
                self.move_to_pos(m, p, s);
            }
            MGoal::RandomStand { .. } => {
                mounts::stand_if_possible(m);
                if let Some(s) = mounts::ambient_sound(m) {
                    self.mount_sound(m, &s, 1.0, 1.0);
                }
            }
            MGoal::LlamaHurtBy(inner) => self.goal_start(inner, m),
            MGoal::WolfTarget(inner) => with_quarter_range(m, |m| self.goal_start(inner, m)),
            MGoal::DefendTrader { base, stamp, by } => {
                m.target = *by;
                if let Some(super::super::leash::Holder::Mob(tid)) = super::super::leash::holder(m)
                    && let Some(t) = self.mobs.get(tid).filter(|t| t.kind == super::super::species::Kind::WanderingTrader)
                {
                    *stamp = t.last_hurt_by_mob.map_or(0, |h| h.1);
                }
                Self::target_start(base);
            }
            _ => {}
        }
    }

    pub(super) fn mount_stop(&mut self, g: &mut MGoal, m: &mut Mob) {
        match g {
            MGoal::DefendTrader { base, .. } => {
                m.target = None;
                base.target_mob = None;
            }
            MGoal::Spit { target, attack_time, see, .. } => {
                *target = None;
                *see = 0;
                *attack_time = -1;
            }
            MGoal::Caravan { speed, .. } => {
                self.leave_caravan(m);
                *speed = 2.1;
            }
            MGoal::LlamaHurtBy(inner) => self.goal_stop(inner, m),
            MGoal::WolfTarget(inner) => with_quarter_range(m, |m| self.goal_stop(inner, m)),
            _ => {}
        }
    }

    pub(super) fn mount_tick(&mut self, g: &mut MGoal, m: &mut Mob) {
        match g {
            MGoal::RunAround { .. } => self.run_around_tick(m),
            MGoal::Spit { speed, target, attack_time, see } => {
                let Some(t) = *target else { return };
                self.spit_tick(m, t, *speed, attack_time, see);
            }
            MGoal::Caravan { speed, .. } => {
                let s = *speed;
                self.caravan_tick(m, s);
            }
            MGoal::LlamaHurtBy(inner) => self.goal_tick(inner, m),
            MGoal::WolfTarget(inner) => with_quarter_range(m, |m| self.goal_tick(inner, m)),
            MGoal::Trap => self.trap_trigger(m),
            MGoal::RandomStand { .. } | MGoal::DefendTrader { .. } => {}
        }
    }

    /// Whether a living player of this world, not a spectator, is within `r` of `p`: any of them,
    /// the host or a guest, not only the one installed.
    pub(crate) fn player_near_alive(&self, p: [f64; 3], r: f64) -> bool {
        let near = |at: [f64; 3], mode: i32| mode != 3 && super::dist2(at, p) < r * r;
        (self.player_stands_here() && self.ent_alive(Ent::Player) && near(self.pos, self.game_mode))
            || self.kept_players().any(|(_, c)| {
                !c.vit.dead && c.vit.health > 0.0 && self.stands_here(&c.client_world) && near(c.pos, c.game_mode)
            })
    }

    /// Tick of the wild run: 1 chance in 25 to try taming or to throw off.
    fn run_around_tick(&mut self, m: &mut Mob) {
        if mounts::is_tamed(m) || m.rng.next_int_bound(super::reduced(50)) != 0 {
            return;
        }
        let Some(first) = m.mount.passengers.first().copied() else { return };
        if let crate::mobs::mob::Passenger::Player(rider) = first {
            let temper = m.mount.temper;
            let max = mounts::max_temper(m.kind);
            if max > 0 && m.rng.next_int_bound(max) < temper {
                // Tamed by the player riding it, in that player's own state (owner, trigger).
                let _ = self.on_player_by_id(rider, |sv| sv.tame_with_name(m));
                return;
            }
            mounts::modify_temper(m, 5);
        }
        self.eject_passengers(m);
        self.mount_make_mad(m);
        self.mob_event(m, 6);
    }

    /// Owner, tamed flag, event 7 (hearts).
    pub(crate) fn tame_with_name(&mut self, m: &mut Mob) {
        m.mount.owner = Some(self.uuid);
        m.mount.set_flag(mounts::FLAG_TAME, true);
        self.mob_event(m, 7);
        self.s9_tamed(m); // S9
    }

    /// Tick of the spit: approach, stop at seen range 5 ticks, spit every 40 ticks.
    fn spit_tick(&mut self, m: &mut Mob, t: Ent, speed: f64, attack_time: &mut i32, see: &mut i32) {
        let Some(tp) = self.ent_pos(t) else { return };
        let d2 = super::dist2(m.pos(), tp);
        let sight = self.line_of_sight(m, t);
        if sight {
            *see += 1;
        } else {
            *see = 0;
        }
        if d2 <= 400.0 && *see >= 5 {
            m.nav.stop();
        } else {
            self.move_to_entity(m, tp, speed);
        }
        let eye = self.ent_eye(t).unwrap_or(tp[1]);
        self.look_at(m, [tp[0], eye, tp[2]], 30.0, 30.0);
        // Minimum interval = maximum = 40: the delay does not depend on the distance (the
        // "power" computed by the game is not used by the spit).
        *attack_time -= 1;
        if *attack_time == 0 {
            if !sight {
                return;
            }
            self.llama_spit(m, t);
            *attack_time = 40;
        } else if *attack_time < 0 {
            *attack_time = 40;
        }
    }

    /// Does the trap still hold (goal present and trap active)?
    fn trap_goal_present(m: &Mob) -> bool {
        m.goals.goals.iter().any(|w| matches!(w.goal, Goal::Mount(MGoal::Trap)))
    }

    /// The trap goal is added at the end of the list (priority 1).
    pub(crate) fn add_trap_goal(m: &mut Mob) {
        if !Self::trap_goal_present(m) {
            m.goals.add(1, Goal::Mount(MGoal::Trap));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobs::jrand::JRand;
    use crate::mobs::species::Kind;

    fn llama() -> Mob {
        let mut m = Mob::new(Kind::Llama, 1, 1, [0.0; 3], 0.0, JRand::new(1));
        m.attrs.follow.base = 16.0;
        m
    }

    /// The reduced range reaches the call, and the follow range is back as it was after it.
    #[test]
    fn the_wolf_search_range_is_a_quarter_for_the_call_only() {
        let mut m = llama();
        let inside = with_quarter_range(&mut m, |m| m.follow_range());
        assert_eq!(inside, 4.0);
        assert_eq!(m.follow_range(), 16.0);
        assert!(m.attrs.follow.mods.is_empty());
    }

    /// A llama that carries a permanent modifier under the id of the reduction (an operator's
    /// `attribute … modifier add`) keeps it, saved, after the wolf search ran. Fails on the code
    /// before (the reduction replaced it then removed it, permanence included: the modifier was
    /// gone from the save); sabotage verified (failure): `set_mod` and `remove_mod` put back.
    #[test]
    fn a_saved_modifier_of_the_same_id_survives_the_wolf_search() {
        let mut m = llama();
        m.attrs.follow.set_perm_mod(WOLF_RANGE, 0.5, 1);
        let (mods, perm, value) = (m.attrs.follow.mods.clone(), m.attrs.follow.perm.clone(), m.follow_range());
        let inside = with_quarter_range(&mut m, |m| m.follow_range());
        assert_eq!(inside, value * 0.25, "the reduction applies on top of the modifier");
        assert_eq!((&m.attrs.follow.mods, &m.attrs.follow.perm, m.follow_range()), (&mods, &perm, value));
        let saved = m.attrs.save();
        let text = format!("{saved:?}");
        assert!(text.contains(WOLF_RANGE), "the modifier is still written to the save: {text}");
    }
}
