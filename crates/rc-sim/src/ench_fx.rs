//! G5-F04: enchantment effects read from the pack and applied like the game in a damage
//! context: protection of the worn equipment (`damage_protection`), armor effectiveness and
//! damage per fallen block of the weapon (`armor_effectiveness`: Breach,
//! `smash_damage_per_fallen_block`: Density), and the after-hit effects (`post_attack`: Thorns,
//! Fire Aspect, Bane of Arthropods, Wind Burst…), those of the victim's equipment first, then
//! those of the attacker's weapon.
//!
//! Conditions: the loot condition evaluator (`progress::pred`), with `random_chance` drawn here
//! on the world's random (chance by enchantment level). Value effects: the victim's random.

mod location;
mod world;

use serde_json::Value;

pub(crate) use location::WornEffects;
pub(crate) use world::FunctionCall;

use crate::commands::ents::E;
use crate::mobs::mob::{Ent, Mob, SLOT_NAMES};
use crate::player::{Stack, equipment_slot};
use crate::progress::pred::{Ctx, Dmg, Who};
use crate::projectiles::ench::level_value;
use crate::projectiles::{PKind, Proj};
use crate::randsrc::Rand;
use crate::server::Server;

/// One side of a hit: the current player, a mob or a minecart held outside its list by the caller,
/// or another entity designated by its identifier and position: another local-network player
/// (`E::OtherPlayer`), an armor stand or a mannequin (their gear is read, they take the effects), a
/// crystal (neither).
pub(crate) enum Side<'a> {
    Player,
    Mob(&'a mut Mob),
    Cart(&'a mut crate::minecart::Cart),
    /// A projectile: through which a hit was dealt, or on which its weapon acts.
    Proj(&'a mut Proj),
    Other(E, [f64; 3]),
    /// As the attacker only: the victim itself (hit by its own projectile). `Hit::side` and
    /// `Hit::split` resolve it to the victim.
    Itself,
}

impl Side<'_> {
    fn ent(&self) -> Option<Ent> {
        match self {
            Side::Player => Some(Ent::Player),
            Side::Mob(m) => Some(Ent::Mob(m.id)),
            Side::Cart(_) | Side::Proj(_) | Side::Other(..) | Side::Itself => None,
        }
    }

    fn who(&self) -> Who<'_> {
        match self {
            Side::Player => Who::E(E::Player),
            Side::Mob(m) => Who::Mob(m),
            Side::Cart(c) => Who::E(E::Other(c.id)),
            Side::Proj(p) => Who::Proj(p),
            Side::Other(e, _) => Who::E(*e),
            Side::Itself => unreachable!("resolved to the victim by Hit::side"),
        }
    }
}

/// Role of an entity in a hit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Victim,
    Attacker,
    /// The projectile through which the hit was dealt.
    Projectile,
}

/// A landed hit, for its after-hit effects.
pub(crate) struct Hit<'a> {
    pub ty: &'a str,
    pub victim: Side<'a>,
    /// Entity responsible for the hit (`attacker`); absent or gone: none.
    pub attacker: Option<Side<'a>>,
    /// The projectile through which the hit was dealt, when it is one.
    pub proj: Option<Side<'a>>,
    /// Hit dealt by the attacker itself (melee); false: through a projectile or another entity.
    pub direct: bool,
}

impl<'a> Hit<'a> {
    fn side(&self, r: Role) -> Option<&Side<'a>> {
        match (r, &self.attacker) {
            (Role::Victim, _) | (Role::Attacker, Some(Side::Itself)) => Some(&self.victim),
            (Role::Attacker, a) => a.as_ref(),
            (Role::Projectile, _) => self.proj.as_ref(),
        }
    }

    /// The side `r` mutable and the other side readable (none when both are the same entity).
    fn split(&mut self, r: Role) -> (Option<&mut Side<'a>>, Option<&Side<'a>>) {
        match (r, &mut self.attacker) {
            (Role::Projectile, _) => (self.proj.as_mut(), None),
            (_, Some(Side::Itself)) => (Some(&mut self.victim), None),
            (Role::Victim, a) => (Some(&mut self.victim), a.as_ref()),
            (Role::Attacker, a) => (a.as_mut(), Some(&self.victim)),
        }
    }
}

/// The projectile carries the weapon it was shot with, or is that weapon (trident).
fn carries_weapon(k: PKind) -> bool {
    matches!(k, PKind::Arrow | PKind::SpectralArrow | PKind::Trident)
}

/// Number provider of a `random_chance` condition (number, `enchantment_level`, constant).
fn chance_of(v: &Value, lvl: i32) -> f32 {
    if let Some(n) = v.as_f64() {
        return n as f32;
    }
    match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
        "enchantment_level" => level_value(&v["amount"], lvl),
        "constant" => v["value"].as_f64().unwrap_or(0.0) as f32,
        _ => 0.0,
    }
}

/// Float provider (constant, uniform, clamped normal or trapezoid: sound volume, contact damage,
/// particle speed), sampled on `rng`.
pub(crate) fn sample(v: &Value, rng: &mut dyn Rand) -> f32 {
    if let Some(n) = v.as_f64() {
        return n as f32;
    }
    match v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
        "uniform" => {
            let (lo, hi) = (v["min_inclusive"].as_f64().unwrap_or(0.0) as f32, v["max_exclusive"].as_f64().unwrap_or(0.0) as f32);
            rng.next_float() * (hi - lo) + lo
        }
        "clamped_normal" => {
            let float = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
            let drawn = float("mean") + rng.next_gaussian() as f32 * float("deviation");
            drawn.max(float("min")).min(float("max"))
        }
        "trapezoid" => {
            let float = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
            let range = float("max") - float("min");
            let start = (range - float("plateau")) / 2.0;
            let end = range - start;
            float("min") + rng.next_float() * end + rng.next_float() * start
        }
        _ => v["value"].as_f64().unwrap_or(1.0) as f32,
    }
}

impl Server {
    /// Requirements of an effect: the loot conditions, `random_chance` drawn on `rng` with a chance
    /// by enchantment level `lvl`.
    pub(crate) fn ench_req(&self, c: &Value, ctx: &Ctx<'_>, lvl: i32, rng: &mut dyn Rand) -> bool {
        if let Value::Array(a) = c {
            return a.iter().all(|x| self.ench_req(x, ctx, lvl, rng));
        }
        let ty = c.get("type").or_else(|| c.get("condition")).and_then(Value::as_str).unwrap_or("");
        match ty.trim_start_matches("minecraft:") {
            "all_of" => self.life.pack.every_holder("predicate", &c["terms"], &mut |x| self.ench_req(x, ctx, lvl, rng)),
            "any_of" => !self.life.pack.every_holder("predicate", &c["terms"], &mut |x| !self.ench_req(x, ctx, lvl, rng)),
            "inverted" => !self.ench_req(&c["term"], ctx, lvl, rng),
            "random_chance" => rng.next_float() < chance_of(&c["chance"], lvl),
            _ => self.p_condition(c, ctx),
        }
    }

    /// The tool's own enchantments hold one of tag `tag` (see
    /// [`crate::enchanting::has_enchantment_in_tag`]).
    pub(crate) fn tool_in_enchantment_tag(&self, tool: Option<&Stack>, tag: &str) -> bool {
        tool.is_some_and(|t| crate::enchanting::has_enchantment_in_tag(&self.life.items, &self.life.pack, t, tag))
    }

    /// The player's equipment by slot index (`SLOT_NAMES`).
    pub(crate) fn player_gear(&self) -> [(usize, Option<&Stack>); 8] {
        std::array::from_fn(|k| (k, self.equip_stack(k)))
    }

    /// Is a hit of `ctx` refused by the `damage_immunity` effects of the equipment `gear` (the
    /// enchantments whose slots cover the slot worn), like the game (Frost Walker and the damage
    /// of hot floors)? A random condition draws on a copy of the world's random.
    pub(crate) fn ench_damage_immune(&self, gear: &[(usize, Option<&Stack>)], ctx: &Ctx<'_>) -> bool {
        let mut world = self.mobs.rng;
        for &(k, s) in gear {
            let Some(s) = s.filter(|s| enchanted(&self.life.items, s)) else { continue };
            for (ench, lvl) in crate::enchanting::read_comp(&self.life.items, s, "minecraft:enchantments") {
                let Some(def) = self.life.pack.get("enchantment", &ench) else { continue };
                if !slot_matches(&def, SLOT_NAMES[k]) {
                    continue;
                }
                let Some(Value::Array(list)) = def["effects"].get("minecraft:damage_immunity") else { continue };
                if list.iter().any(|x| x.get("requirements").is_none_or(|r| self.ench_req(r, ctx, lvl, &mut world))) {
                    return true;
                }
            }
        }
        false
    }

    /// Experience of a broken block after the `block_experience` effects of every enchantment of
    /// the tool (Silk Touch sets it to 0), conditions and values drawn on the level's random,
    /// truncated like the game.
    pub(crate) fn ench_block_experience(&mut self, tool: Option<&Stack>, amount: i32) -> i32 {
        self.ench_item_count(tool, "minecraft:block_experience", amount)
    }

    /// `amount` after the effects `component` (`block_experience`, `item_damage`) of every
    /// enchantment of the item `tool`, their conditions read on the item alone, conditions and
    /// values drawn on the level's random, truncated like the game.
    pub(crate) fn ench_item_count(&mut self, tool: Option<&Stack>, component: &str, amount: i32) -> i32 {
        let Some(t) = tool.filter(|t| enchanted(&self.life.items, t)) else { return amount };
        let ctx = Ctx { tool: Some(Some(t)), ..Ctx::default() };
        let mut rng = self.life.rng;
        let mut value = amount as f32;
        for (ench, lvl) in crate::enchanting::read_comp(&self.life.items, t, "minecraft:enchantments") {
            let Some(def) = self.life.pack.get("enchantment", &ench) else { continue };
            let Some(Value::Array(list)) = def["effects"].get(component) else { continue };
            for x in list {
                if x.get("requirements").is_none_or(|r| self.ench_req(r, &ctx, lvl, &mut rng)) {
                    value = self.value_effect(&x["effect"], lvl, value, &mut rng);
                }
            }
        }
        self.life.rng = rng;
        value as i32
    }

    /// Damage context of a hit on `victim` (attacker, direct or not).
    pub(crate) fn damage_ctx<'w>(&self, ty: &str, victim: Who<'w>, origin: [f64; 3], attacker: Option<Who<'w>>, direct: bool) -> Ctx<'w> {
        let direct_attacker = if direct { attacker } else { None };
        Ctx {
            this: Some(victim),
            origin: Some(origin),
            attacker,
            direct_attacker,
            damage: Some(Dmg { ty: ty.to_owned(), source: attacker, direct: direct_attacker, pos: None }),
            ..Default::default()
        }
    }

    /// Damage context of a hit seen from the victim, the attacker designated by `by` (mob of the
    /// list or held copy); direct when the type has no direct entity of its own.
    pub(crate) fn hurt_ctx<'w>(&'w self, ty: &str, victim: Who<'w>, origin: [f64; 3], by: Option<Ent>) -> Ctx<'w> {
        let attacker = match by {
            Some(Ent::Player) => Some(Who::E(E::Player)),
            Some(Ent::Mob(id)) => self.mob_ref(id).map(Who::Mob),
            None => None,
        };
        let direct = attacker.is_some() && crate::loot::direct_of(ty) == Some(None);
        self.damage_ctx(ty, victim, origin, attacker, direct)
    }

    /// Weapon of the damage source: the main hand of an attacker that hits directly.
    pub(crate) fn source_weapon(&self, ty: &str, by: Option<Ent>) -> Option<Stack> {
        if crate::loot::direct_of(ty) != Some(None) {
            return None;
        }
        match by? {
            Ent::Player => self.slots[36 + self.held as usize].clone(),
            Ent::Mob(id) => self.mob_ref(id)?.equipment[0].clone(),
        }
    }

    /// Protection of the worn equipment against a hit: sum of the `damage_protection` effects of the
    /// enchantments whose slots cover the slot worn, conditions held (`world`: their random draws;
    /// `own`: the victim's random for the value effects).
    pub(crate) fn ench_protection(
        &self,
        gear: &[(usize, Option<&Stack>)],
        ctx: &Ctx<'_>,
        world: &mut dyn Rand,
        own: &mut dyn Rand,
    ) -> f32 {
        let mut p = 0.0;
        for &(k, s) in gear {
            let Some(s) = s.filter(|s| enchanted(&self.life.items, s)) else { continue };
            for (ench, lvl) in crate::enchanting::read_comp(&self.life.items, s, "minecraft:enchantments") {
                let Some(def) = self.life.pack.get("enchantment", &ench) else { continue };
                if !slot_matches(&def, SLOT_NAMES[k]) {
                    continue;
                }
                let Some(Value::Array(list)) = def["effects"].get("minecraft:damage_protection") else { continue };
                for x in list {
                    if x.get("requirements").is_none_or(|r| self.ench_req(r, ctx, lvl, world)) {
                        p = self.value_effect(&x["effect"], lvl, p, own);
                    }
                }
            }
        }
        p
    }

    /// Value of a conditional component of a weapon in a damage context (every enchantment of the
    /// item, whatever its slots, like the game for the held weapon).
    pub(crate) fn ench_weapon_value(
        &self,
        w: &Stack,
        component: &str,
        base: f32,
        ctx: &Ctx<'_>,
        world: &mut dyn Rand,
        own: &mut dyn Rand,
    ) -> f32 {
        let mut v = base;
        if !enchanted(&self.life.items, w) {
            return v;
        }
        for (ench, lvl) in crate::enchanting::read_comp(&self.life.items, w, "minecraft:enchantments") {
            let Some(def) = self.life.pack.get("enchantment", &ench) else { continue };
            let Some(Value::Array(list)) = def["effects"].get(component) else { continue };
            for x in list {
                if x.get("requirements").is_none_or(|r| self.ench_req(r, ctx, lvl, world)) {
                    v = self.value_effect(&x["effect"], lvl, v, own);
                }
            }
        }
        v
    }

    /// `base` after the effects `component` (`damage`, `knockback`) of every enchantment of the
    /// weapon `w`, whatever its slots, for the blow `hit`: conditions drawn on the world's random,
    /// values on the mob struck's (the level's for anything else).
    fn blow_value(&mut self, hit: &mut Hit<'_>, w: Option<&Stack>, component: &str, base: f32) -> f32 {
        let Some(w) = w.filter(|w| enchanted(&self.life.items, w)) else { return base };
        let mut world = self.mobs.rng;
        let value = if let Side::Mob(m) = &hit.victim {
            let mut own = m.rng;
            let value = self.ench_weapon_value(w, component, base, &self.hit_ctx(hit), &mut world, &mut own);
            if let Side::Mob(m) = &mut hit.victim {
                m.rng = own;
            }
            value
        } else {
            let mut own = self.life.rng;
            let value = self.ench_weapon_value(w, component, base, &self.hit_ctx(hit), &mut world, &mut own);
            self.life.rng = own;
            value
        };
        self.mobs.rng = world;
        value
    }

    /// [`Self::blow_value`] of the installed player's blow of type `ty` on `victim`.
    pub(crate) fn player_blow_value(&mut self, victim: Side<'_>, ty: &str, w: Option<&Stack>, component: &str, base: f32) -> f32 {
        self.blow_value(&mut Hit { ty, victim, attacker: Some(Side::Player), proj: None, direct: true }, w, component, base)
    }

    /// [`Self::blow_value`] of the blow of type `ty` of mob `m` (held outside the list) on `t`.
    pub(crate) fn mob_blow_value(&mut self, m: &mut Mob, t: Ent, ty: &str, w: Option<&Stack>, component: &str, base: f32) -> f32 {
        let Some(w) = w.filter(|w| enchanted(&self.life.items, w)) else { return base };
        let attacker = Some(Side::Mob(m));
        match t {
            Ent::Player => self.blow_value(&mut Hit { ty, victim: Side::Player, attacker, proj: None, direct: true }, Some(w), component, base),
            Ent::Mob(id) => {
                let Some(i) = self.mob_index(id) else { return base };
                let Some(mut o) = self.mobs.list.take(i) else { return base };
                let mut hit = Hit { ty, victim: Side::Mob(o.as_mut()), attacker, proj: None, direct: true };
                let value = self.blow_value(&mut hit, Some(w), component, base);
                self.mobs.list.put(i, o);
                value
            }
        }
    }

    /// [`Self::mob_blow_value`] on the entity `victim` at `pos`, neither a mob nor the player.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn mob_blow_value_on(
        &mut self,
        m: &mut Mob,
        victim: E,
        pos: [f64; 3],
        ty: &str,
        w: Option<&Stack>,
        component: &str,
        base: f32,
    ) -> f32 {
        let mut hit = Hit { ty, victim: Side::Other(victim, pos), attacker: Some(Side::Mob(m)), proj: None, direct: true };
        self.blow_value(&mut hit, w, component, base)
    }

    /// Armor fraction of a hit after the weapon's `armor_effectiveness` (Breach), clamped to
    /// `[0, 1]`; unchanged without a weapon.
    pub(crate) fn armor_fraction(&self, frac: f32, weapon: Option<&Stack>, ctx: &Ctx<'_>, own: &mut dyn Rand) -> f32 {
        let Some(w) = weapon else { return frac };
        let mut world = self.mobs.rng;
        self.ench_weapon_value(w, "minecraft:armor_effectiveness", frac, ctx, &mut world, own).clamp(0.0, 1.0)
    }

    /// The enchanted equipment of a victim designated by its identifier, by slot index
    /// (`SLOT_NAMES`): another player, an armor stand or a mannequin; nothing for the others.
    pub(crate) fn other_enchanted_gear(&self, e: E) -> Vec<(usize, Stack)> {
        let kept = |s: &Stack| enchanted(&self.life.items, s);
        match e {
            E::OtherPlayer(id) => {
                let Some(c) = self.other_player(id) else { return Vec::new() };
                (0..8)
                    .filter_map(|k| Some((k, c.slots.get(equipment_slot(c.held, k))?.as_ref().filter(|s| kept(s))?.clone())))
                    .collect()
            }
            E::Other(id) => {
                let Some(gear) = self.living_decoration_gear(id) else { return Vec::new() };
                gear.into_iter().filter(|(_, s)| kept(s)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// After-hit effects of a landed hit: the victim's equipment (all slots, enchanted = victim),
    /// then the attacker's weapon in the main hand (enchanted = attacker).
    pub(crate) fn post_attack(&mut self, hit: &mut Hit<'_>, weapon: Option<&Stack>) {
        if let Side::Other(e, _) = hit.victim {
            for (k, s) in self.other_enchanted_gear(e) {
                self.post_attack_item(hit, &s, Role::Victim, Some(k));
            }
        }
        for k in 0..8 {
            let s = match &hit.victim {
                Side::Player => self.equip_stack(k),
                Side::Mob(m) => m.equipment[k].as_ref(),
                Side::Cart(_) | Side::Proj(_) | Side::Other(..) | Side::Itself => None,
            };
            // Only an enchanted item is copied (the effects may change the slot while they run).
            let Some(s) = s.filter(|s| enchanted(&self.life.items, s)).cloned() else { continue };
            self.post_attack_item(hit, &s, Role::Victim, Some(k));
        }
        let Some(w) = weapon else { return };
        if hit.attacker.is_some() {
            self.post_attack_item(hit, w, Role::Attacker, Some(0));
        } else if matches!(&hit.proj, Some(Side::Proj(p)) if p.kind == PKind::Trident) {
            // A trident nobody threw acts by itself, whatever the slots of its enchantments.
            self.post_attack_item(hit, w, Role::Attacker, None);
        }
    }

    /// After-hit effects of the player's hit on an entity that is neither the player nor a mob
    /// (`victim` at `pos`: another local-network player, armor stand, mannequin, crystal): the
    /// victim's equipment (thorns), then the weapon.
    pub(crate) fn player_weapon_post_attack(&mut self, victim: E, pos: [f64; 3], ty: &str, weapon: Option<&Stack>) {
        let mut hit = Hit { ty, victim: Side::Other(victim, pos), attacker: Some(Side::Player), proj: None, direct: true };
        self.post_attack(&mut hit, weapon);
    }

    /// After-hit effects of a melee hit of the mob `m` (held outside the list) on `t`: the
    /// victim's equipment, then the weapon `weapon`.
    pub(crate) fn melee_post_attack(&mut self, m: &mut Mob, t: Ent, ty: &str, weapon: Option<&Stack>) {
        match t {
            Ent::Player => {
                let mut hit = Hit { ty, victim: Side::Player, attacker: Some(Side::Mob(m)), proj: None, direct: true };
                self.post_attack(&mut hit, weapon);
            }
            Ent::Mob(id) => {
                let Some(i) = self.mob_index(id) else { return };
                let Some(mut o) = self.mobs.list.take(i) else { return };
                let mut hit = Hit { ty, victim: Side::Mob(o.as_mut()), attacker: Some(Side::Mob(m)), proj: None, direct: true };
                self.post_attack(&mut hit, weapon);
                self.mobs.list.put(i, o);
            }
        }
    }

    /// After-hit effects of a hit on `t` caused by `by` through the projectile `proj` or another
    /// entity (fangs, spit): the victim's equipment (thorns on the shooter), then the weapon, which
    /// is the one the arrow or the trident carries, and for the others what the shooter holds. The
    /// shooter is looked up in the list.
    pub(crate) fn post_attack_by(&mut self, t: Ent, by: Option<Ent>, ty: &str, proj: Option<&mut Proj>) {
        // The installed player as the victim of another player's projectile: that player, not
        // installed, is the attacker.
        let other_shooter = self.proj.other_player_hit.as_ref().filter(|_| by.is_none() && t == Ent::Player);
        let other_shooter = other_shooter.and_then(|h| h.author.as_ref()).map(|a| a.id);
        let weapon = match (proj.as_deref().filter(|p| carries_weapon(p.kind)), by, other_shooter) {
            (Some(p), ..) if p.kind == PKind::Trident => Some(&p.item),
            (Some(p), ..) => p.weapon.as_ref(),
            (None, Some(Ent::Player), _) => self.slots[36 + self.held as usize].as_ref(),
            (None, Some(Ent::Mob(id)), _) => self.mob_ref(id).and_then(|m| m.equipment[0].as_ref()),
            (None, None, Some(id)) => self.other_player(id).and_then(|c| c.slots[36 + c.held as usize].as_ref()),
            (None, None, None) => None,
        };
        let weapon = weapon.filter(|w| enchanted(&self.life.items, w)).cloned();
        // Hit by its own projectile (`by == t`): the victim is its own attacker, like the game (its
        // thorns hurt it and wear the piece).
        let take = |s: &mut Server, id: i32| s.mob_index(id).and_then(|i| Some((i, s.mobs.list.take(i)?)));
        let mut victim = match t {
            Ent::Player => None,
            Ent::Mob(id) => match take(self, id) {
                Some(v) => Some(v),
                None => return,
            },
        };
        let mut shooter = match by {
            Some(Ent::Mob(id)) if Some(Ent::Mob(id)) != Some(t) => take(self, id),
            _ => None,
        };
        let attacker = match (by, shooter.as_mut()) {
            (Some(b), _) if b == t => Some(Side::Itself),
            (Some(Ent::Player), _) => Some(Side::Player),
            (_, Some((_, a))) => Some(Side::Mob(a.as_mut())),
            _ => other_shooter
                .and_then(|id| Some(Side::Other(E::OtherPlayer(id), self.other_player(id)?.pos))),
        };
        let victim_side = match victim.as_mut() {
            Some((_, v)) => Side::Mob(v.as_mut()),
            None => Side::Player,
        };
        let mut hit = Hit { ty, victim: victim_side, attacker, proj: proj.map(Side::Proj), direct: false };
        self.post_attack(&mut hit, weapon.as_ref());
        if let Some((i, a)) = shooter {
            self.mobs.list.put(i, a);
        }
        if let Some((i, v)) = victim {
            self.mobs.list.put(i, v);
        }
    }

    /// After-hit effects of the trident `p` on an entity at `pos` that is neither a player nor a mob
    /// (minecart, crystal, shulker bullet): those of its own enchantments.
    pub(crate) fn trident_post_attack(&mut self, p: &mut Proj, id: i32, pos: [f64; 3], by: Option<Ent>) {
        let Some(weapon) = Some(p.item.clone()).filter(|w| enchanted(&self.life.items, w)) else { return };
        let mut shooter = match by {
            Some(Ent::Mob(id)) => self.mob_index(id).and_then(|i| Some((i, self.mobs.list.take(i)?))),
            _ => None,
        };
        let attacker = match (by, shooter.as_mut()) {
            (Some(Ent::Player), _) => Some(Side::Player),
            (_, m) => m.map(|(_, m)| Side::Mob(m.as_mut())),
        };
        let victim = Side::Other(E::Other(id), pos);
        let mut hit = Hit { ty: "minecraft:trident", victim, attacker, proj: Some(Side::Proj(p)), direct: false };
        self.post_attack(&mut hit, Some(&weapon));
        if let Some((i, m)) = shooter {
            self.mobs.list.put(i, m);
        }
    }

    /// Effects of the main-hand weapon's enchantments after a piercing attack of the current player
    /// (`post_piercing_attack`: Lunge), whether it hit or not: conditions read on the player (its
    /// vehicle, flight, water, mode, food), effects applied to it (wear of the weapon, exhaustion,
    /// impulse, sound).
    pub(crate) fn player_post_piercing_attack(&mut self) {
        let main = self.equip_stack(0).cloned();
        let Some(w) = main.filter(|s| enchanted(&self.life.items, s)) else { return };
        for (ench, lvl) in crate::enchanting::read_comp(&self.life.items, &w, "minecraft:enchantments") {
            let Some(def) = self.life.pack.get("enchantment", &ench) else { continue };
            if !slot_matches(&def, SLOT_NAMES[0]) {
                continue;
            }
            let Some(Value::Array(list)) = def["effects"].get("minecraft:post_piercing_attack") else { continue };
            for x in list {
                if let Some(r) = x.get("requirements") {
                    let me = Ctx { this: Some(Who::E(E::Player)), origin: Some(self.pos), ..Ctx::default() };
                    let mut world = self.mobs.rng;
                    let ok = self.ench_req(r, &me, lvl, &mut world);
                    self.mobs.rng = world;
                    if !ok {
                        continue;
                    }
                }
                let mut user = Hit { ty: "", victim: Side::Player, attacker: None, proj: None, direct: false };
                self.entity_effect(&mut user, &x["effect"], lvl, Role::Victim, 0, Role::Victim, self.pos);
            }
        }
    }

    /// The target `t` of a smash, seen by its knockback.
    pub(crate) fn struck(&self, t: Ent) -> Option<crate::mace::Struck> {
        match t {
            Ent::Player => Some(crate::mace::Struck {
                ent: Ent::Player,
                uuid: self.uuid,
                pos: self.pos,
                bbox: self.player_aabb(),
                on_ground: self.on_ground,
                on_pos: self.on_pos(self.pos, self.player_support(), 1.0e-5),
            }),
            Ent::Mob(id) => self.mob_ref(id).map(|m| crate::mace::Struck::mob(self, m)),
        }
    }

    /// After-hit effects of the item `s` of the side `owner`, in the slot `k` (`None`: in none, its
    /// enchantments act whatever their slots).
    fn post_attack_item(&mut self, hit: &mut Hit<'_>, s: &Stack, owner: Role, k: Option<usize>) {
        let enchanted = if owner == Role::Victim { "victim" } else { "attacker" };
        for (ench, lvl) in crate::enchanting::read_comp(&self.life.items, s, "minecraft:enchantments") {
            let Some(def) = self.life.pack.get("enchantment", &ench) else { continue };
            if k.is_some_and(|k| !slot_matches(&def, SLOT_NAMES[k])) {
                continue;
            }
            let Some(Value::Array(list)) = def["effects"].get("minecraft:post_attack") else { continue };
            for x in list {
                if x["enchanted"].as_str() != Some(enchanted) {
                    continue;
                }
                if let Some(r) = x.get("requirements") {
                    let mut world = self.mobs.rng;
                    let ok = {
                        let ctx = self.hit_ctx(hit);
                        self.ench_req(r, &ctx, lvl, &mut world)
                    };
                    self.mobs.rng = world;
                    if !ok {
                        continue;
                    }
                }
                let target = match x["affected"].as_str() {
                    Some("victim") => Role::Victim,
                    // An arrow or a trident nobody shot is its own author.
                    Some("attacker") if hit.attacker.is_none() && self.acts_by_itself(hit) => Role::Projectile,
                    Some("attacker") => Role::Attacker,
                    // The damaging entity: the attacker itself on a direct hit, otherwise the
                    // projectile (fangs and spits are not held here).
                    Some("damaging_entity") if hit.direct => Role::Attacker,
                    Some("damaging_entity") => Role::Projectile,
                    _ => continue,
                };
                let Some(at) = hit.side(target).map(|s| self.side_pos(s)) else { continue };
                self.entity_effect(hit, &x["effect"], lvl, owner, k.unwrap_or(0), target, at);
            }
        }
    }

    /// An arrow or a trident without a living author, which the game then names as the author.
    fn acts_by_itself(&self, hit: &Hit<'_>) -> bool {
        matches!(&hit.proj, Some(Side::Proj(p)) if carries_weapon(p.kind))
    }

    fn hit_ctx<'h>(&'h self, hit: &'h Hit<'_>) -> Ctx<'h> {
        let origin = self.side_pos(&hit.victim);
        let proj = hit.side(Role::Projectile).map(Side::who);
        let attacker = hit.side(Role::Attacker).map(Side::who);
        let attacker = attacker.or_else(|| proj.filter(|_| self.acts_by_itself(hit)));
        let mut ctx = self.damage_ctx(hit.ty, hit.victim.who(), origin, attacker, hit.direct);
        if let Some(p) = proj {
            ctx.direct_attacker = Some(p);
            if let Some(d) = &mut ctx.damage {
                d.direct = Some(p);
            }
        }
        ctx
    }

    fn side_pos(&self, s: &Side<'_>) -> [f64; 3] {
        match s {
            Side::Player => self.pos,
            Side::Mob(m) => m.pos(),
            Side::Cart(c) => c.pos,
            Side::Proj(p) => p.pos,
            Side::Other(_, p) => *p,
            Side::Itself => unreachable!("resolved to the victim by Hit::side"),
        }
    }

    /// Entity effect applied to the side `target`, at `at`; the enchanted item belongs to `owner`,
    /// slot `k`.
    #[allow(clippy::too_many_arguments)]
    fn entity_effect(
        &mut self,
        hit: &mut Hit<'_>,
        e: &Value,
        lvl: i32,
        owner: Role,
        k: usize,
        target: Role,
        at: [f64; 3],
    ) {
        match e["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "all_of" => {
                for x in e["effects"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                    self.entity_effect(hit, x, lvl, owner, k, target, at);
                }
            }
            "damage_entity" => self.fx_damage(hit, e, lvl, owner, target),
            "change_item_damage" => {
                let n = level_value(&e["amount"], lvl) as i32;
                if owner == Role::Attacker && self.fx_wear_thrown(hit, n) {
                    return;
                }
                match hit.split(owner).0 {
                    Some(Side::Player) => {
                        if self.equip_stack(k).is_some_and(|s| self.life.items.damageable(s)) {
                            self.hurt_item(equipment_slot(self.held, k), n);
                        }
                    }
                    Some(Side::Mob(m)) => self.mob_hurt_slot(m, k, n),
                    Some(Side::Other(E::OtherPlayer(id), _)) => {
                        self.on_player_by_id(*id, |sv| {
                            if sv.equip_stack(k).is_some_and(|s| sv.life.items.damageable(s)) {
                                sv.hurt_item(equipment_slot(sv.held, k), n);
                            }
                        });
                    }
                    Some(Side::Other(E::Other(id), _)) => self.living_decoration_hurt_slot(*id, k, n),
                    _ => {}
                }
            }
            "ignite" => {
                let ticks = (level_value(&e["duration"], lvl) * 20.0).floor() as i32;
                match hit.split(target).0 {
                    Some(Side::Player) => self.player_ignite(ticks),
                    Some(Side::Mob(m)) => crate::inside_blocks::mob_ignite(m, ticks),
                    Some(Side::Cart(c)) => self.cart_ignite(c, ticks),
                    Some(Side::Proj(p)) if p.fire < ticks => {
                        p.fire = ticks;
                        p.sync_fire_flag();
                    }
                    Some(Side::Other(E::OtherPlayer(id), _)) => {
                        self.on_player_by_id(*id, |sv| sv.player_ignite(ticks));
                    }
                    Some(Side::Other(E::Other(id), _)) => self.deco_ignite(*id, ticks),
                    _ => {}
                }
            }
            "apply_mob_effect" => self.fx_mob_effect(hit, e, lvl, target),
            "explode" => self.fx_explode(hit, e, lvl, at),
            "play_sound" => self.fx_sound(hit, e, lvl, target, at),
            "replace_block" => self.fx_replace_block(hit, e, target, at),
            "replace_disk" => self.fx_replace_disk(hit, e, lvl, target, at),
            "set_block_properties" => self.fx_block_properties(hit, e, target, at),
            "spawn_particles" => self.fx_particles(hit, e, target, at),
            "summon_entity" => self.fx_summon(hit, e, owner, target, at),
            "run_function" => self.fx_run_function(hit, e, target, at),
            "apply_exhaustion" => {
                let amount = level_value(&e["amount"], lvl);
                let exhaust = |sv: &mut Server| {
                    let invulnerable = sv.abilities().invulnerable;
                    sv.life.vit.exhaust(amount, invulnerable);
                };
                match hit.side(target) {
                    Some(Side::Player) => exhaust(self),
                    Some(Side::Other(E::OtherPlayer(id), _)) => {
                        self.on_player_by_id(*id, exhaust);
                    }
                    _ => {}
                }
            }
            "apply_impulse" => self.fx_impulse(hit, e, lvl, target),
            _ => {}
        }
    }

    /// Wear of the weapon the projectile of the hit carries, when it carries one: a broken trident is
    /// gone, a broken bow is no longer the arrow's.
    fn fx_wear_thrown(&mut self, hit: &mut Hit<'_>, n: i32) -> bool {
        let thrown = match hit {
            Hit { proj: Some(Side::Proj(p)), .. } | Hit { victim: Side::Proj(p), .. } => p,
            _ => return false,
        };
        if !carries_weapon(thrown.kind) {
            return false;
        }
        let trident = thrown.kind == PKind::Trident;
        let weapon = if trident { Some(thrown.item.clone()) } else { thrown.weapon.clone() };
        if let Some((left, _)) = weapon.and_then(|w| self.wear_stack(&w, n)) {
            match left {
                Some(w) if trident => thrown.item = w,
                None if trident => thrown.removed = true,
                left => thrown.weapon = left,
            }
        }
        true
    }

    /// `apply_impulse`: velocity added along `direction` turned by the target's look, scaled per
    /// axis then by the level's magnitude; sent at once to a player, whose fall then keeps an
    /// impulse grace of 10 ticks, and at the next tracking for a mob.
    fn fx_impulse(&mut self, hit: &mut Hit<'_>, e: &Value, lvl: i32, target: Role) {
        let vector = |k: &str| -> [f64; 3] { std::array::from_fn(|i| e[k].get(i).and_then(Value::as_f64).unwrap_or(0.0)) };
        let (direction, scale) = (vector("direction"), vector("coordinate_scale"));
        let magnitude = f64::from(level_value(&e["magnitude"], lvl));
        let impulse = |pitch: f32, yaw: f32| -> [f64; 3] {
            let turned = turn_by_look(pitch, yaw, direction);
            std::array::from_fn(|i| turned[i] * scale[i] * magnitude)
        };
        let push_player = |sv: &mut Server| {
            let v = impulse(sv.pitch, sv.yaw);
            sv.player_impulse(v);
            sv.life.vit.impulse_grace = sv.life.vit.impulse_grace.max(10);
        };
        match hit.split(target).0 {
            Some(Side::Player) => push_player(self),
            Some(Side::Other(E::OtherPlayer(id), _)) => {
                self.on_player_by_id(*id, push_player);
            }
            Some(Side::Mob(m)) => {
                let v = impulse(m.pitch, m.yaw);
                m.vel = std::array::from_fn(|i| m.vel[i] + v[i]);
                m.needs_sync = true;
            }
            Some(Side::Proj(p)) => {
                let v = impulse(p.pitch, p.yaw);
                p.vel = std::array::from_fn(|i| p.vel[i] + v[i]);
                p.needs_sync = true;
            }
            _ => {}
        }
    }

    /// `damage_entity`: damage between the bounds (target's random) caused by the item's owner.
    fn fx_damage(&mut self, hit: &mut Hit<'_>, e: &Value, lvl: i32, owner: Role, target: Role) {
        let (lo, hi) = (level_value(&e["min_damage"], lvl), level_value(&e["max_damage"], lvl));
        let ty = crate::commands::args::id(e["damage_type"].as_str().unwrap_or("minecraft:generic"));
        let src_ent = hit.side(owner).and_then(Side::ent);
        let src_pos = hit.side(owner).map(|s| self.side_pos(s));
        let same = owner == target;
        let (t, other) = hit.split(target);
        let src = if same { None } else { other };
        match t {
            Some(Side::Player) => {
                let dmg = self.life.rng.next_float() * (hi - lo) + lo;
                match src {
                    Some(Side::Mob(o)) => {
                        let kb = (o.pos()[0] - self.pos[0], o.pos()[2] - self.pos[2]);
                        self.player_hurt_by_mob(o, &ty, dmg, Some(kb));
                    }
                    Some(Side::Other(e, from)) => self.player_hurt_by_gear_of(*e, *from, &ty, dmg),
                    _ => {
                        let kb = src_pos.map(|p| (p[0] - self.pos[0], p[2] - self.pos[2]));
                        self.prog.dmg_src.cause = self.id_of(src_ent);
                        self.player_hurt_kb(&ty, dmg, kb);
                    }
                }
            }
            Some(Side::Mob(m)) => {
                let dmg = m.rng.next_float() * (hi - lo) + lo;
                match src {
                    Some(Side::Mob(o)) => {
                        let o: &Mob = o;
                        self.ghost_push(o);
                        self.mob_hurt(m, &ty, dmg, Some(Ent::Mob(o.id)), Some(o.pos()));
                        self.ghost_pop();
                    }
                    _ => {
                        self.mob_hurt(m, &ty, dmg, src_ent, src_pos);
                    }
                }
            }
            // Another player: hurt on its own side, the installed one named as the author.
            Some(Side::Other(E::OtherPlayer(id), _)) => {
                let (id, from) = (*id, self.pos);
                let by_player = matches!(src, Some(Side::Player));
                let author = by_player.then(|| self.player_author(E::Player)).flatten();
                let hurt = self.on_player_by_id(id, |sv| {
                    let dmg = sv.life.rng.next_float() * (hi - lo) + lo;
                    let Some(a) = &author else {
                        sv.prog.dmg_src.cause = Some(id);
                        sv.player_hurt_kb(&ty, dmg, None);
                        return None;
                    };
                    sv.player_hurt_by_gear_of_player(a, from, &ty, dmg);
                    sv.prog.hurt_parts.take()
                });
                if let Some((original, taken, blocked)) = hurt.flatten() {
                    self.s9_player_hurt_player(id, &ty, original, taken, blocked);
                }
            }
            Some(Side::Other(E::Other(id), _)) => {
                let dmg = self.mobs.rng.next_float() * (hi - lo) + lo;
                self.deco_hurt(*id, &ty, dmg, src_ent, src_pos);
            }
            _ => {}
        }
    }

    /// Damage dealt to the installed player by the enchanted gear of the entity `e` it struck, at
    /// `from`: another player (its author, refused like a hit from it), or a living decoration,
    /// whose damage follows the difficulty like that of any living entity but a player.
    fn player_hurt_by_gear_of(&mut self, e: E, from: [f64; 3], ty: &str, dmg: f32) {
        if let E::OtherPlayer(id) = e {
            let Some(author) = self.player_author(e) else { return };
            self.player_hurt_by_gear_of_player(&author, from, ty, dmg);
            // The author's own criterion, on its side.
            if let Some((original, taken, blocked)) = self.prog.hurt_parts.take() {
                let victim = self.player_id;
                self.on_player_by_id(id, |sv| sv.s9_player_hurt_player(victim, ty, original, taken, blocked));
            }
            return;
        }
        let Some(dmg) = self.mob_damage_on_player(ty, dmg) else { return };
        self.prog.dmg_src = crate::item_use::DmgSrc { cause: Some(self.ent_id(e)), ..Self::gear_damage_source(from) };
        self.prog.attacker_player = Some((self.ent_display(e), None));
        self.player_hurt_kb(ty, dmg, Some((from[0] - self.pos[0], from[2] - self.pos[2])));
        self.prog.attacker_player = None;
    }

    /// Damage dealt to the installed player by the gear of player `author`, standing at `from`.
    fn player_hurt_by_gear_of_player(
        &mut self,
        author: &crate::mobs::explode::PlayerAuthor,
        from: [f64; 3],
        ty: &str,
        dmg: f32,
    ) -> bool {
        self.prog.dmg_src = Self::gear_damage_source(from);
        self.player_hurt_by_author(author, ty, dmg, Some((from[0] - self.pos[0], from[2] - self.pos[2])))
    }

    /// The source of the damage dealt by the gear of a living entity standing at `from`: that
    /// entity itself, as in a melee hit.
    fn gear_damage_source(from: [f64; 3]) -> crate::item_use::DmgSrc {
        crate::item_use::DmgSrc {
            pos: Some(from),
            direct_living: true,
            attacker_pos: Some(from),
            ..Default::default()
        }
    }

    /// `apply_mob_effect`: one effect of the set, duration and amplifier drawn on the target's random.
    fn fx_mob_effect(&mut self, hit: &mut Hit<'_>, e: &Value, lvl: i32, target: Role) {
        let ids = self.listed_names("minecraft:mob_effect", &e["to_apply"]);
        if ids.is_empty() {
            return;
        }
        let lv = |k: &str| level_value(&e[k], lvl);
        let (d0, d1, a0, a1) = (lv("min_duration"), lv("max_duration"), lv("min_amplifier"), lv("max_amplifier"));
        let draw = |r: &mut dyn Rand| {
            let id = ids[r.next_int_bound(ids.len() as i32) as usize].clone();
            let ticks = rc_data::java_math::round_f32_to_i32((r.next_float() * (d1 - d0) + d0) * 20.0);
            let amp = rc_data::java_math::round_f32_to_i32(r.next_float() * (a1 - a0) + a0).max(0);
            (id, ticks, amp)
        };
        match hit.split(target).0 {
            Some(Side::Player) => {
                let mut r = self.life.rng;
                let (id, ticks, amp) = draw(&mut r);
                self.life.rng = r;
                self.give_player_effect(&id, ticks, amp);
            }
            Some(Side::Mob(m)) => {
                let (id, ticks, amp) = draw(&mut m.rng);
                self.give_mob_effect(m, &id, ticks, amp);
            }
            Some(Side::Other(e, _)) => {
                let (id, ticks, amp) = draw(&mut self.mobs.rng);
                self.give_effect(*e, crate::effects::Inst::new(&id, ticks, amp), None);
            }
            _ => {}
        }
    }

    /// `explode` without damage (Wind Burst): wind burst at `p`, pushing the held mobs too.
    fn fx_explode(&mut self, hit: &mut Hit<'_>, e: &Value, lvl: i32, p: [f64; 3]) {
        if e.get("damage_type").is_some() || e["block_interaction"].as_str() != Some("trigger") {
            return;
        }
        let off = |i: usize| e["offset"].get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let center = [p[0] + off(0), p[1] + off(1), p[2] + off(2)];
        let radius = level_value(&e["radius"], lvl).max(0.0);
        let kb = e.get("knockback_multiplier").map_or(1.0, |v| f64::from(level_value(v, lvl)));
        let sound = match &e["sound"] {
            Value::String(s) => crate::commands::args::id(s),
            o => crate::commands::args::id(o["sound_id"].as_str().unwrap_or("")),
        };
        let mut held: Vec<&mut Mob> = Vec::new();
        if let Side::Mob(m) = &mut hit.victim {
            held.push(m);
        }
        if let Some(Side::Mob(m)) = &mut hit.attacker {
            held.push(m);
        }
        // Without an author: neither the wind charge's fall grace nor a projectile owner.
        let cause = self.prog.expl_cause_next.take();
        self.wind_burst_with(None, None, center, radius, kb, &sound, &mut held);
        self.prog.expl_cause_next = cause;
    }

    /// `play_sound` at `at`, by the target (not silent): sound of the level, volume and pitch drawn on
    /// its random, its sound category.
    fn fx_sound(&mut self, hit: &mut Hit<'_>, e: &Value, lvl: i32, target: Role, at: [f64; 3]) {
        let list: Vec<String> = match &e["sound"] {
            Value::String(s) => vec![crate::commands::args::id(s)],
            Value::Array(a) => a
                .iter()
                .filter_map(|x| x.as_str().or_else(|| x["sound_id"].as_str()).map(crate::commands::args::id))
                .collect(),
            o => o["sound_id"].as_str().map(crate::commands::args::id).into_iter().collect(),
        };
        if list.is_empty() {
            return;
        }
        let name = list[(lvl - 1).clamp(0, list.len() as i32 - 1) as usize].clone();
        let (cat, vol, pitch) = match hit.split(target).0 {
            Some(Side::Player) => {
                let mut r = self.life.rng;
                let (v, p) = (sample(&e["volume"], &mut r), sample(&e["pitch"], &mut r));
                self.life.rng = r;
                (7, v, p)
            }
            Some(Side::Mob(m)) => {
                if m.x.silent {
                    return;
                }
                let (v, p) = (sample(&e["volume"], &mut m.rng), sample(&e["pitch"], &mut m.rng));
                (Self::mob_sound_source(m), v, p)
            }
            Some(Side::Cart(c)) => (6, sample(&e["volume"], &mut c.rng), sample(&e["pitch"], &mut c.rng)),
            Some(Side::Proj(p)) if p.kept.silent => return,
            Some(Side::Proj(p)) => (6, sample(&e["volume"], &mut p.rng), sample(&e["pitch"], &mut p.rng)),
            Some(Side::Other(o, _)) => {
                let mut r = self.life.rng;
                let (v, p) = (sample(&e["volume"], &mut r), sample(&e["pitch"], &mut r));
                self.life.rng = r;
                (if matches!(o, E::OtherPlayer(_)) { 7 } else { 6 }, v, p)
            }
            _ => return,
        };
        self.world_sound(&name, cat, at, vol, pitch);
    }
}

/// `v` turned by the look of a rotation (pitch, yaw in degrees) the way the game turns an impulse:
/// through a single-precision quaternion (yaw, then pitch) applied with fused multiply-adds, so
/// the velocity sent keeps the game's rounding.
fn turn_by_look(pitch: f32, yaw: f32, v: [f64; 3]) -> [f64; 3] {
    const RAD: f32 = (std::f64::consts::PI / 180.0) as f32;
    let (sy, cy) = half_turn(-yaw * RAD);
    let (sx, cx) = half_turn(pitch * RAD);
    // Rotation about Y by the yaw, then about X by the pitch.
    let (x, y, z, w) = (cy * sx, sy * cx, -(sy * sx), cy * cx);
    let (xx, yy, zz, ww) = (x * x, y * y, z * z, w * w);
    let (xy, xz, yz, xw, zw, yw) = (x * y, x * z, y * z, x * w, z * w, y * w);
    let k = 1.0 / (xx + yy + zz + ww);
    let row = |a: f32, b: f32, c: f32| f64::from(a).mul_add(v[0], f64::from(b).mul_add(v[1], f64::from(c) * v[2]));
    [
        row((xx - yy - zz + ww) * k, 2.0 * (xy - zw) * k, 2.0 * (xz + yw) * k),
        row(2.0 * (xy + zw) * k, (yy - xx - zz + ww) * k, 2.0 * (yz - xw) * k),
        row(2.0 * (xz - yw) * k, 2.0 * (yz + xw) * k, (zz - xx - yy + ww) * k),
    ]
}

/// Sine and cosine of half of `angle` as the game's quaternion takes them: the sine in double
/// rounded to single, the cosine from it with the sign of the angle's quadrant.
fn half_turn(angle: f32) -> (f32, f32) {
    let half = angle * 0.5;
    let sin = f64::from(half).sin() as f32;
    let cos = (1.0 - sin * sin).sqrt();
    let (pi, two_pi) = (std::f64::consts::PI as f32, (std::f64::consts::PI * 2.0) as f32);
    let a = half + (std::f64::consts::FRAC_PI_2 as f32);
    let mut b = a - (a / two_pi) as i32 as f32 * two_pi;
    if b < 0.0 {
        b += two_pi;
    }
    (sin, if b >= pi { -cos } else { cos })
}

/// The stack may carry enchantments: its own component, otherwise a non-empty default one (read
/// in place: neither copy of the default value nor formatted key).
pub(crate) fn enchanted(items: &crate::items::Items, s: &Stack) -> bool {
    if crate::items::component(s, "minecraft:enchantments").is_some() {
        return true;
    }
    if crate::items::component(s, "!minecraft:enchantments").is_some() {
        return false;
    }
    items.defaults(&s.id)["minecraft:enchantments"].as_object().is_some_and(|o| !o.is_empty())
}

/// The enchantment `def` applies to the slot `slot` (`slots` groups).
pub(crate) fn slot_matches(def: &Value, slot: &str) -> bool {
    def["slots"]
        .as_array()
        .is_some_and(|a| a.iter().any(|g| g.as_str().is_some_and(|g| crate::attrs::group_has(g.trim_start_matches("minecraft:"), slot))))
}

#[cfg(test)]
#[path = "enchantment_definition_tests.rs"]
mod enchantment_definition_tests;
