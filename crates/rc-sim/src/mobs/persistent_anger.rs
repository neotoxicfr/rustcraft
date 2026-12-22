//! Persistent anger of the neutral mobs that keep it as a reference (iron golem, wolf, polar
//! bear, enderman): the anger target is remembered by UUID, saved as is, found again among the
//! loaded entities, and updated after each AI step (before it for the enderman) while the mob
//! keeps its target.

use rc_proto::nbt::Nbt;

use super::mob::{Ent, Mob};
use crate::nbtio;
use crate::server::Server;

/// Anger end (`anger_end_time`, -1 when absent) and target reference (`angry_at`, absent when
/// there is none) read back. The reference keeps the real UUID (player or mob): its entity is
/// found again at the first tick (`relink`), never assumed to be the player.
pub fn load(m: &mut Mob, e: &Nbt) {
    m.anger_end = e.get("anger_end_time").and_then(super::mob::f64_of).map_or(-1, |t| t as i64);
    m.anger_uuid = nbtio::uuid(e.get("angry_at"));
    m.anger_target = None;
    m.anger_relink = m.anger_uuid.is_some();
}

/// Worlds saved before the anger end was dated hold the ticks left instead (`AngerTime`): the end
/// of the neutral mob `m` just read from `e`, at game time `now`.
pub fn load_ticks_left(m: &mut Mob, e: &Nbt, now: i64) {
    let read = |k: &str| e.get(k).and_then(super::mob::f64_of);
    if m.kind.keeps_anger()
        && read("anger_end_time").is_none()
        && let Some(left) = read("AngerTime")
    {
        m.anger_end = now + i64::from(left as i32);
    }
}

/// The anger end is always written (-1 included); the reference only when there is one, even if
/// its entity is not loaded (it is erased with the anger).
pub fn save(m: &Mob, e: &mut Nbt) {
    nbtio::set(e, "anger_end_time", Nbt::Long(m.anger_end));
    match m.anger_uuid {
        Some(u) => nbtio::set(e, "angry_at", nbtio::uuid_nbt(u)),
        None => nbtio::remove(e, "angry_at"),
    }
}

/// Anger reference read back: attached to the present entity carrying that UUID, player or mob.
/// At the first tick after reloading, this entity also becomes the target. As long as no entity
/// matches, the mob is angry at nobody present.
pub fn relink(s: &mut Server, m: &mut Mob) {
    let first = std::mem::take(&mut m.anger_relink);
    let Some(u) = m.anger_uuid else { return };
    if m.anger_target.is_some() {
        return;
    }
    let found = if player_of_uuid(s, m, u) {
        Some(Ent::Player)
    } else {
        s.mobs.find_uuid_where(u, |o| !o.removed).map(|o| Ent::Mob(o.id))
    };
    m.anger_target = found;
    if first && found.is_some() {
        m.target = found;
    }
}

/// Whether `u` is a player's. On the local network, any living player of the mob's world may be
/// meant (never one standing in another world): the mob is bound to the one found, installed for
/// the rest of its tick.
fn player_of_uuid(s: &mut Server, m: &mut Mob, u: u128) -> bool {
    if s.lan.is_none() {
        return u == s.uuid;
    }
    let Some(player) = s.players_standing_here().into_iter().find(|p| p.uuid == u) else { return false };
    s.install_player_for_mob(m, player.seat);
    m.bind_to_player(player.id);
    true
}

/// A player the anger may stay on: neither creative nor spectator, outside Peaceful.
fn valid_player(s: &Server, t: Ent) -> bool {
    t == Ent::Player && s.game_mode != 1 && s.game_mode != 3 && s.level.difficulty_id() != 0
}

/// The update after the AI step, for a mob that stays angry while it has a target: a dead mob
/// target that was the anger target ends it (when the target selection dropped it during the AI
/// step, there is no target left to look at: the anger runs to its end, as in the game); the
/// current target becomes the anger target and restarts the 20 to 39 s timer (mob's random); an
/// expired anger without a valid player target ends; anger at a player who cannot be attacked ends.
pub fn update(s: &Server, m: &mut Mob) {
    let previous = m.target;
    if let Some(Ent::Mob(id)) = previous
        && s.mob_ref(id).is_some_and(|o| o.dead || o.health <= 0.0)
        && m.anger_target == previous
    {
        m.stop_being_angry();
        return;
    }
    // The target as the game's getter hands it: none for a player who cannot be attacked.
    let target = m.target.filter(|&t| s.ent_alive(t) && (t != Ent::Player || valid_player(s, t)));
    if let Some(t) = target {
        m.anger_target = Some(t);
        // Also when the target was "the player" already: another one may be meant now.
        m.anger_uuid = match t {
            Ent::Player => Some(s.uuid),
            Ent::Mob(id) => s.mob_ref(id).map(|o| o.uuid),
        };
        m.anger_end = s.time + i64::from(m.rng.int_between(400, 780));
    }
    // Reference present (even if its entity is not loaded) and anger expired: end.
    if m.anger_uuid.is_some() && !m.is_angry(s.time) && target.is_none_or(|t| !valid_player(s, t)) {
        m.stop_being_angry();
    }
    // The player installed in place of an absent one says nothing of the one the mob is angry at.
    if m.anger_target == Some(Ent::Player) && s.is_mobs_player(m, Ent::Player) && !valid_player(s, Ent::Player) {
        m.stop_being_angry();
    }
}
