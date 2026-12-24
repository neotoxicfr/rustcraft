//! Statistics and advancements (S9) of projectiles, fishing and maps: item used,
//! fish caught, target hit, damage dealt at range; triggers `shot_crossbow`,
//! `fishing_rod_hooked`, `target_hit`, `channeled_lightning`, `killed_by_arrow`,
//! `player_hurt_entity`.

use serde_json::Value;

use crate::commands::ents::E;
use crate::mobs::mob::Ent;
use crate::player::Stack;
use crate::progress::pred::{Ctx, Dmg, Who};
use crate::projectiles::Proj;
use crate::server::Server;

impl Server {
    pub(crate) fn s8_who(&self, e: Ent) -> Who<'static> {
        match e {
            Ent::Player => Who::E(E::Player),
            Ent::Mob(id) => Who::E(E::Mob(id)),
        }
    }

    fn s8_entity_ok(&self, cond: Option<&Value>, w: Option<Who<'_>>) -> bool {
        match cond {
            None | Some(Value::Null) => true,
            Some(c) => w.is_some_and(|w| {
                let ctx = Ctx { this: Some(w), origin: Some(self.pos), ..Ctx::default() };
                self.p_context(c, &ctx)
            }),
        }
    }

    fn s8_item_ok(&self, cond: Option<&Value>, s: Option<&Stack>) -> bool {
        cond.is_none_or(|p| p.is_null() || self.p_item(p, s))
    }

    /// "Used" statistic of an item (throwing weapon, thrown item, rod, map).
    pub(crate) fn s8_used(&mut self, id: &str) {
        self.award_stat("minecraft:used", id, 1);
    }

    /// `shot_crossbow`.
    pub(crate) fn s8_shot_crossbow(&mut self, w: &Stack) {
        if self.trig_active("minecraft:shot_crossbow") {
            self.trigger("minecraft:shot_crossbow", &|sv, c| sv.s8_item_ok(c.get("item"), Some(w)));
        }
    }

    /// `fishing_rod_hooked`: rod, hooked entity, fished items (only one must match).
    pub(crate) fn s8_rod_hooked(&mut self, rod: &Stack, hooked: Option<E>, items: &[Stack]) {
        for s in items {
            if self.life.items.has_tag("minecraft:fishes", &s.id) {
                self.award_custom("fish_caught", 1);
            }
        }
        if !self.trig_active("minecraft:fishing_rod_hooked") {
            return;
        }
        self.trigger("minecraft:fishing_rod_hooked", &|sv, c| {
            let who = hooked.map(Who::E);
            sv.s8_item_ok(c.get("rod"), Some(rod))
                && sv.s8_entity_ok(c.get("entity"), who)
                && match c.get("item") {
                    None | Some(Value::Null) => true,
                    Some(p) => items.iter().any(|s| sv.p_item(p, Some(s))),
                }
        });
    }

    /// Target hit by a player's projectile: statistic and `target_hit` (signal, projectile
    /// seen as an entity, origin = the player).
    pub(crate) fn s8_target_hit(&mut self, signal: i32, p: &Proj) {
        self.award_custom("target_hit", 1);
        self.trig_target_hit(Who::Proj(p), signal);
    }

    /// `channeled_lightning`: each victim condition must target one of the victims.
    pub(crate) fn s8_channeled(&mut self, victims: &[E]) {
        if !self.trig_active("minecraft:channeled_lightning") {
            return;
        }
        self.trigger("minecraft:channeled_lightning", &|sv, c| {
            c.get("victims").and_then(Value::as_array).is_none_or(|conds| {
                conds.iter().all(|p| victims.iter().any(|&e| sv.s8_entity_ok(Some(p), Some(Who::E(e)))))
            })
        });
    }

    /// `killed_by_arrow`: victims killed by a player's arrow (originating weapon). The list
    /// may be empty (piercing arrow that hurts without killing): the trigger fires anyway.
    /// A victim already removed from the world (more than 20 ticks after its death) is no longer seen.
    pub(crate) fn s8_killed_by_arrow(&mut self, victims: &[Ent], weapon: Option<&Stack>) {
        if !self.trig_active("minecraft:killed_by_arrow") {
            return;
        }
        let who: Vec<Who<'_>> = victims
            .iter()
            .filter(|&&e| match e {
                Ent::Player => true,
                Ent::Mob(id) => self.mobs.mob_ref_any(id).is_some(),
            })
            .map(|&e| self.s8_who(e))
            .collect();
        self.trig_killed_by_arrow(&who, weapon);
    }

    /// Whether an open criterion may read the direct entity of a damage dealt by `by`:
    /// `player_hurt_entity` for the player's own, the kill criteria for any (what finishes off a
    /// creature the player hurt counts as its kill).
    fn direct_entity_read(&self, by: Option<Ent>) -> bool {
        (by == Some(Ent::Player) && self.trig_active("minecraft:player_hurt_entity"))
            || self.trig_active("minecraft:player_killed_entity")
            || self.trig_active("minecraft:kill_mob_near_sculk_catalyst")
    }

    /// Runs the impact `f` of projectile `p` with `p` kept as the direct entity of the damage it
    /// deals; copied only while an open criterion may read it (nested impacts keep the outer copy).
    pub(crate) fn as_direct_hit<T>(&mut self, p: &mut Proj, f: impl FnOnce(&mut Server, &mut Proj) -> T) -> T {
        let set = self.proj.direct_hit.is_none() && self.direct_entity_read(self.proj_owner(p));
        if set {
            self.proj.direct_hit = Some(Box::new(p.clone()));
        }
        let outer = self.proj.hitting.replace(p.id);
        let r = self.proj_shown_to_commands(p, f);
        self.proj.hitting = outer;
        if set {
            self.proj.direct_hit = None;
        }
        r
    }

    /// The entity `id` about to explode (crystal, primed TNT, TNT minecart: not a projectile)
    /// becomes the direct entity of its explosion's damage; its compound is only built when an open
    /// criterion may read it.
    pub(crate) fn blast_direct_next(&mut self, by: Option<Ent>, id: i32, nbt: impl FnOnce(&Server) -> rc_proto::nbt::Nbt) {
        self.proj.blast_id_next = Some(id);
        if self.direct_entity_read(by) {
            self.proj.blast_next = Some((id, nbt(self)));
        }
    }

    /// Direct entity of a damage of type `ty` dealt by `by`, when it is known: the author for a hit
    /// of its own, otherwise its projectile being resolved (`hit`), otherwise the entity exploding
    /// (an explosion it set off hides the projectile).
    pub(crate) fn direct_entity_of<'a>(&self, ty: &str, by: Option<Ent>, hit: Option<&'a Proj>) -> Option<Who<'a>> {
        if crate::loot::direct_of(ty) == Some(None) {
            return by.map(|e| self.s8_who(e));
        }
        hit.filter(|p| self.proj_owner(p) == by)
            .map(Who::Proj)
            .or_else(|| self.proj.blast_ent.as_ref().map(|(id, _)| Who::E(E::Other(*id))))
    }

    /// `player_hurt_entity` for a hurt mob whose source is the player (`original`: the damage
    /// received; `taken`: after the extra freeze damage and the helmet, before armor). Direct
    /// entity: the player for a hit of its own, otherwise the projectile being resolved, otherwise
    /// the entity exploding (an explosion it set off hides the projectile).
    pub(crate) fn s9_player_hurt_mob(&mut self, m: &crate::mobs::mob::Mob, ty: &str, original: f32, taken: f32) {
        self.s9_player_hurt_living(Who::Mob(m), ty, original, taken, false);
    }

    /// `player_hurt_entity` for any hurt living entity `victim` (mob, mannequin, player) whose
    /// source is the player, as [`Self::s9_player_hurt_mob`] describes it (`blocked`: parried by a
    /// shield).
    pub(crate) fn s9_player_hurt_living(&mut self, victim: Who<'_>, ty: &str, original: f32, taken: f32, blocked: bool) {
        if !self.trig_active("minecraft:player_hurt_entity") {
            return;
        }
        let proj = self.proj.direct_hit.take();
        let blast = self.proj.blast_ent.as_ref().map(|(_, n)| crate::nbtio::f64s::<3>(n.get("Pos")).unwrap_or(self.pos));
        let direct = self.direct_entity_of(ty, Some(Ent::Player), proj.as_deref());
        let pos = proj.as_ref().map(|p| p.pos).or(blast).unwrap_or(self.pos);
        let dmg = Dmg { ty: ty.to_owned(), source: Some(Who::E(E::Player)), direct, pos: Some(pos) };
        self.trig_player_hurt_entity(Some(victim), &dmg, original, taken, blocked);
        self.proj.direct_hit = proj;
    }
}
