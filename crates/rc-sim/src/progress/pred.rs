//! Game predicates (`docs/specs/advancements-stats.md` § 7): bounds, items, locations, entities,
//! damage sources and "contextual" conditions (loot conditions) read as JSON the way
//! data packs write them. Evaluated on demand against the integrated server's world.

use rc_proto::nbt::Nbt;
use serde_json::Value;

use crate::commands::cmds_data::slot_ids;
use crate::commands::cmds_s9b::{mob_slot, mob_slot_get};
use crate::commands::ents::E;
use crate::commands::loose_ents::Loose;
use crate::effects::Inst;
use crate::mobs::mob::{Ent, Mob};
use crate::player::Stack;
use crate::projectiles::Proj;
use crate::projectiles::cloud::Cloud;
use crate::randsrc::Rand as _;
use crate::resource_id::{full_id, id_eq};
use crate::rng::{Rng, level_draw};
use crate::server::Server;

/// Entity targeted by a predicate: designated (commands) or held outside the list (mob
/// being ticked, for example the one dying), or projectile being ticked (taken out of the
/// list while it acts, for example the one hitting a target).
#[derive(Clone, Copy)]
pub enum Who<'a> {
    E(E),
    Mob(&'a Mob),
    Proj(&'a Proj),
    /// Effect cloud being ticked (taken out of its list, like a projectile).
    Cloud(&'a Cloud),
}

impl<'a> From<E> for Who<'a> {
    fn from(e: E) -> Self {
        Who::E(e)
    }
}

impl<'a> From<&'a Mob> for Who<'a> {
    fn from(m: &'a Mob) -> Self {
        Who::Mob(m)
    }
}

/// Damage source seen by the predicates: type, responsible entity and direct entity.
#[derive(Clone)]
pub struct Dmg<'a> {
    pub ty: String,
    pub source: Option<Who<'a>>,
    pub direct: Option<Who<'a>>,
    pub pos: Option<[f64; 3]>,
}

impl Dmg<'_> {
    pub fn plain(ty: &str) -> Dmg<'static> {
        Dmg { ty: ty.to_owned(), source: None, direct: None, pos: None }
    }
}

/// Identity of a condition inside its predicate: its address, the same in both readings of one
/// predicate (named predicates are kept shared by the pack).
fn condition_address(v: &Value) -> usize {
    std::ptr::from_ref(v) as usize
}

/// A condition reading `this`, answered beforehand in the world holding that entity (a command
/// source whose entity lives in another world than the source).
#[derive(Clone, Copy)]
pub struct AnswerAboutThis {
    /// Address of the condition in its predicate (the same JSON is read in both worlds).
    condition: usize,
    answer: bool,
}

/// The location parts of entity predicates (`location`, `stepping_on`, `movement_affected_by`)
/// and the location checks (inside a value check) met while `this` is read in its own world for a
/// command source of another one: the game reads them in the SOURCE's world, the former at the
/// coordinates the entity has in its own ([`Server::command_predicate`]).
#[derive(Default)]
pub struct LocationsInSourceWorld {
    /// Questions already answered in the source's world.
    pub(crate) answered: Vec<(LocationQuestion, bool)>,
    /// Questions met without an answer yet: taken as true for this reading, which is done again
    /// once they are answered.
    pub(crate) unanswered: Vec<LocationQuestion>,
}

/// A location predicate to read at a point of the source's world.
#[derive(Clone, PartialEq)]
pub struct LocationQuestion {
    pub(crate) predicate: Value,
    pub(crate) at: [f64; 3],
}

impl LocationsInSourceWorld {
    fn answer_or_ask(&mut self, predicate: &Value, at: [f64; 3]) -> bool {
        if let Some((_, answer)) = self.answered.iter().find(|(q, _)| q.at == at && q.predicate == *predicate) {
            return *answer;
        }
        if !self.unanswered.iter().any(|q| q.at == at && q.predicate == *predicate) {
            self.unanswered.push(LocationQuestion { predicate: predicate.clone(), at });
        }
        true
    }
}

/// Context of a condition (available loot parameters).
#[derive(Default, Clone)]
pub struct Ctx<'a> {
    pub this: Option<Who<'a>>,
    pub origin: Option<[f64; 3]>,
    pub attacker: Option<Who<'a>>,
    pub direct_attacker: Option<Who<'a>>,
    pub attacking_player: Option<Who<'a>>,
    pub target: Option<Who<'a>>,
    pub interacting: Option<Who<'a>>,
    pub damage: Option<Dmg<'a>>,
    pub tool: Option<Option<&'a Stack>>,
    pub block: Option<u32>,
    pub explosion: Option<f32>,
    /// Whether the effect of an enchantment tied to a place already acts there.
    pub enchantment_active: Option<bool>,
    /// The conditions reading `this` already answered in the world holding it
    /// ([`Server::answers_about_this`]); empty almost always.
    pub answers_about_this: &'a [AnswerAboutThis],
    /// Answers the entity predicates about a `this` no longer held as an entity (a lightning bolt,
    /// the vanished cause of an explosion), of which the caller knows a few facts.
    pub this_known_by: Option<&'a dyn Fn(&Value) -> bool>,
}

impl<'a> Ctx<'a> {
    /// The answer of condition `v` worked out in the world holding `this`, if it was.
    fn answer_about_this(&self, v: &Value) -> Option<bool> {
        let at = condition_address(v);
        self.answers_about_this.iter().find(|a| a.condition == at).map(|a| a.answer)
    }

    /// Entity of a context target (`this`, `attacker`…, with the old names of the killers).
    pub(crate) fn target_of(&self, name: &str) -> Option<Who<'a>> {
        match name {
            "this" => self.this,
            "attacker" | "killer" => self.attacker,
            "direct_attacker" | "direct_killer" => self.direct_attacker,
            "attacking_player" | "killer_player" => self.attacking_player,
            "target_entity" => self.target,
            "interacting_entity" => self.interacting,
            _ => None,
        }
    }
}

/// World lent to a loot draw: the condition evaluator over a context, and the server data the
/// draws read (scores, command storage, the context's entities and their slots).
pub(crate) struct LootView<'s> {
    sv: &'s Server,
    ctx: Ctx<'s>,
    /// Every draw-free condition is answered here (the draw has no context of its own).
    all: bool,
    /// Every condition about an entity, the damage or the place is.
    entities: bool,
}

impl crate::loot::LootWorld for LootView<'_> {
    fn condition(&self, v: &Value) -> bool {
        self.sv.p_condition(v, &self.ctx)
    }

    fn knows_all(&self) -> bool {
        self.all
    }

    fn knows_entities(&self) -> bool {
        self.entities
    }

    fn item_test(&self, p: &Value, s: Option<&Stack>) -> Option<bool> {
        Some(self.sv.p_item(p, s))
    }

    fn attacker_level(&self, ench: &str) -> i32 {
        self.ctx.attacker.map_or(0, |w| self.sv.w_enchantment_level(w, &full_id(ench)))
    }

    fn score(&self, holder: crate::loot::ScoreHolder<'_>, objective: &str) -> Option<i32> {
        let name = match holder {
            crate::loot::ScoreHolder::Name(n) => n.to_owned(),
            crate::loot::ScoreHolder::Target(t) => self.sv.w_score_name(self.ctx.target_of(t)?),
        };
        self.sv.cmd.scores.objective(objective)?;
        self.sv.cmd.scores.get(&name, objective)
    }

    fn storage(&self, id: &str) -> Option<&Nbt> {
        self.sv.cmd.storage.get(&crate::commands::args::id(id))
    }

    fn entity_nbt(&self, target: &str) -> Option<Nbt> {
        Some(self.sv.w_nbt(self.ctx.target_of(target)?))
    }

    fn entity_name(&self, target: &str) -> Option<Option<Nbt>> {
        Some(self.sv.w_custom_name(self.ctx.target_of(target)?))
    }

    fn entity_profile(&self, target: &str) -> Option<Nbt> {
        matches!(self.ctx.target_of(target)?, Who::E(E::Player)).then(|| {
            crate::commands::cmds_s9e::profile_nbt(&rc_client::session::ProfileResult {
                id: self.sv.uuid,
                name: self.sv.name.clone(),
                properties: self.sv.profile_properties(self.sv.uuid),
                forced_name_change: false,
                banned_skin: false,
            })
        })
    }

    fn env_float(&self, key: &str) -> Option<f32> {
        self.sv.env_float(key, self.ctx.origin)
    }

    fn resolve_text(&self, target: &str, text: &Nbt) -> Option<Nbt> {
        super::loot_text::resolve(self.sv, self.ctx.target_of(target)?, text)
    }

    fn entity_components(&self, target: &str) -> Option<Vec<(String, Nbt)>> {
        Some(self.sv.w_components(self.ctx.target_of(target)?))
    }

    fn slots(&self, target: &str, range: &str) -> Option<Vec<Option<Stack>>> {
        Some(self.sv.w_slots(self.ctx.target_of(target)?, range))
    }
}

/// Random source of the conditions read outside loot tables (criteria, `execute if predicate`), one
/// per thread. The game draws them on the level's source, seeded from the clock too: no player or
/// server can tell the two apart. The comparison probe can: during a scene they draw on that source.
#[derive(Default)]
struct LocalRand {
    #[cfg(test)]
    level: Option<crate::compare_probe::LevelRandom>,
}

impl LocalRand {
    #[cfg(test)]
    fn level(&self) -> Option<crate::compare_probe::LevelRandom> {
        self.level
    }

    /// One draw at a time: a provider being drawn may read another condition.
    fn draw<T>(&self, draw: impl FnOnce(&mut Rng) -> T) -> T {
        thread_local!(static SOURCE: std::cell::RefCell<Rng> = std::cell::RefCell::new(Rng::from_time()));
        SOURCE.with_borrow_mut(draw)
    }
}

impl crate::randsrc::Rand for LocalRand {
    fn next_int(&mut self) -> i32 {
        level_draw!(self, next_int());
        self.draw(Rng::next_int)
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        level_draw!(self, next_int_bound(bound));
        self.draw(|r| r.next_int_bound(bound))
    }
    fn next_long(&mut self) -> i64 {
        level_draw!(self, next_long());
        self.draw(Rng::next_long)
    }
    fn next_float(&mut self) -> f32 {
        level_draw!(self, next_float());
        self.draw(Rng::next_float)
    }
    fn next_double(&mut self) -> f64 {
        level_draw!(self, next_double());
        self.draw(Rng::next_double)
    }
    fn next_bool(&mut self) -> bool {
        level_draw!(self, next_bool());
        self.draw(Rng::next_bool)
    }
    fn next_gaussian(&mut self) -> f64 {
        level_draw!(self, next_gaussian());
        self.draw(Rng::next_gaussian)
    }
}

// ---------------------------------------------------------------------------------------------
// Bounds.

/// A number, or the byte 0 or 1 of a value written in a command (`{min:1b}`), which its JSON holds
/// as a boolean.
pub(crate) fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_bool().map(|b| f64::from(u8::from(b))))
}

/// Whole number, a real cut to an int.
pub(crate) fn whole(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| num(v).map(|n| n as i64))
}

/// Flag of a pack file or of a command: any number but zero is set (0.5 and 256 too).
pub(crate) fn flag(v: &Value) -> Option<bool> {
    num(v).map(|n| n != 0.0)
}

/// Integer bounds: a lone number or `{min, max}` (absent: everything), reals cut to ints.
pub fn ints(v: Option<&Value>, x: i64) -> bool {
    match v {
        None => true,
        Some(Value::Object(o)) => {
            o.get("min").and_then(num).is_none_or(|m| x >= m as i64)
                && o.get("max").and_then(num).is_none_or(|m| x <= m as i64)
        }
        Some(v) => num(v).is_none_or(|m| m as i64 == x),
    }
}

/// Real bounds.
pub fn doubles(v: Option<&Value>, x: f64) -> bool {
    match v {
        None => true,
        Some(Value::Object(o)) => {
            o.get("min").and_then(num).is_none_or(|m| x >= m) && o.get("max").and_then(num).is_none_or(|m| x <= m)
        }
        Some(v) => num(v).is_none_or(|m| m == x),
    }
}

/// Real bounds compared to a square.
pub fn doubles_sqr(v: Option<&Value>, x2: f64) -> bool {
    match v {
        None => true,
        Some(Value::Object(o)) => {
            o.get("min").and_then(num).is_none_or(|m| x2 >= m * m)
                && o.get("max").and_then(num).is_none_or(|m| x2 <= m * m)
        }
        Some(v) => num(v).is_none_or(|m| m * m == x2),
    }
}

/// Registry set: id, `#tag` or list; `tag` answers membership.
pub fn in_set(v: &Value, id: &str, tag: &dyn Fn(&str, &str) -> bool) -> bool {
    match v {
        Value::String(s) => match s.strip_prefix('#') {
            Some(t) => tag(&full_id(t), id),
            None => id_eq(s, id),
        },
        // A `#tag` inside a list is compared as an identifier (never true), like the game.
        Value::Array(a) => a.iter().any(|x| x.as_str().is_some_and(|s| id_eq(s, id))),
        _ => false,
    }
}

/// Flag `k`, read by [`flag`].
fn opt_bool(v: &Value, k: &str) -> Option<bool> {
    flag(v.get(k)?)
}

/// Components an entity can carry besides those of its species (named `species/part`).
const ENTITY_COMPONENTS: [&str; 6] = [
    "minecraft:custom_data",
    "minecraft:custom_name",
    "minecraft:potion_contents",
    "minecraft:potion_duration_scale",
    "minecraft:profile",
    "minecraft:sulfur_cube_content",
];

/// Raw value of a filterable field (`{raw, filtered}` or the lone value).
fn filterable_raw(v: &Nbt) -> &Nbt {
    v.get("raw").unwrap_or(v)
}

/// Expected effect (`{effect: {amplifier, duration, ambient, visible}}`): the instance's effect
/// must appear in it and its bounds pass.
fn effect_test(w: &Value, e: &crate::effects::Inst) -> bool {
    let Value::Object(map) = w else { return false };
    map.iter().find(|(id, _)| id_eq(id, &e.id)).is_some_and(|(_, pr)| {
        ints(pr.get("amplifier"), i64::from(e.amp))
            && ints(pr.get("duration"), i64::from(e.dur))
            && opt_bool(pr, "ambient").is_none_or(|b| b == e.ambient)
            && opt_bool(pr, "visible").is_none_or(|b| b == e.visible)
    })
}

/// Firework explosion: shape, twinkle, trail.
fn firework_test(p: &Value, c: &Nbt) -> bool {
    let flag = |k: &str| c.get(k).and_then(Nbt::as_i64).is_some_and(|v| v != 0);
    p.get("shape").and_then(Value::as_str).is_none_or(|sh| c.get("shape").and_then(Nbt::as_str) == Some(sh))
        && opt_bool(p, "has_twinkle").is_none_or(|b| flag("has_twinkle") == b)
        && opt_bool(p, "has_trail").is_none_or(|b| flag("has_trail") == b)
}

// ---------------------------------------------------------------------------------------------
// Loose JSON ↔ NBT comparison (exact components, NBT predicates).

/// JSON value of a component equal to its NBT form (numbers compared by value, booleans = bytes).
pub fn json_eq_nbt(j: &Value, n: &Nbt) -> bool {
    match (j, n) {
        (Value::Bool(b), n) => n.as_i64() == Some(i64::from(*b)),
        (Value::Number(a), n) => {
            let x = match n {
                Nbt::Float(f) => f64::from(*f),
                Nbt::Double(d) => *d,
                o => match o.as_i64() {
                    // An integer against an integer tag: exact (the margin below is for reals;
                    // it let 1000000 equal 1000001).
                    Some(i) if a.is_i64() => return a.as_i64() == Some(i),
                    Some(i) => i as f64,
                    None => return false,
                },
            };
            a.as_f64().is_some_and(|y| (x - y).abs() <= 1e-6 * y.abs().max(1.0))
        }
        (Value::String(s), Nbt::String(t)) => s == t || id_eq(s, t),
        (Value::Array(a), Nbt::List(l)) => a.len() == l.len() && a.iter().zip(l).all(|(x, y)| json_eq_nbt(x, y)),
        (Value::Array(a), Nbt::IntArray(l)) => {
            a.len() == l.len() && a.iter().zip(l).all(|(x, y)| x.as_i64() == Some(i64::from(*y)))
        }
        (Value::Array(a), Nbt::ByteArray(l)) => {
            a.len() == l.len() && a.iter().zip(l).all(|(x, y)| x.as_i64() == Some(i64::from(*y)))
        }
        (Value::Array(a), Nbt::LongArray(l)) => {
            a.len() == l.len() && a.iter().zip(l).all(|(x, y)| x.as_i64() == Some(*y))
        }
        (Value::Object(o), Nbt::Compound(f)) => {
            o.len() == f.len() && o.iter().all(|(k, v)| f.iter().any(|(fk, fv)| fk == k && json_eq_nbt(v, fv)))
        }
        _ => false,
    }
}

/// JSON → NBT (SNBT text of an `nbt` predicate: parsed string).
fn nbt_of_json(v: &Value) -> Option<Nbt> {
    match v {
        Value::String(s) => crate::commands::snbt::parse(s).ok(),
        o => Some(crate::items::json_data(o)),
    }
}

// ---------------------------------------------------------------------------------------------

impl Server {
    // ---- Registries and tags ----------------------------------------------------------------

    /// Member of a tag of any registry (items: the item table).
    pub(crate) fn p_tag(&self, reg: &str, tag: &str, id: &str) -> bool {
        let tag_full = full_id(tag.trim_start_matches('#'));
        let tag: &str = &tag_full;
        if reg == "minecraft:item" {
            return self.life.items.has_tag(tag, id);
        }
        // The block tag table answers by the block's index what the three scans below answer by
        // name (registry, tag, then the block among ~1,100 entries).
        if reg == "minecraft:block" && self.prog.paths.location_fast {
            return self.tag_bits.block_of_name(id).is_some_and(|b| self.tag_bits.has(tag, u32::from(b)) == Some(true));
        }
        let Some((_, tags)) = self.regs.tags.iter().find(|(r, _)| r == reg) else { return false };
        let Some((_, ids)) = tags.iter().find(|(n, _)| n == tag) else { return false };
        let entries: &[String] = match self.data.registry(reg) {
            Some(r) => &r.entries,
            None => self.regs.entries(reg),
        };
        let Some(i) = entries.iter().position(|e| e == id) else { return false };
        ids.contains(&(i as i32))
    }

    pub(crate) fn p_set(&self, reg: &str, v: &Value, id: &str) -> bool {
        in_set(v, id, &|t, x| self.p_tag(reg, t, x))
    }

    // ---- Items ------------------------------------------------------------------------------

    /// Effective component of a stack (patch, otherwise the item's default) as NBT.
    pub(crate) fn p_component(&self, s: &Stack, name: &str) -> Option<Nbt> {
        if let Some(c) = &s.components {
            if c.get(&format!("!{name}")).is_some() {
                return None;
            }
            if let Some(v) = c.get(name) {
                return Some(v.clone());
            }
        }
        self.life.items.default_component(s, name).map(|v| crate::items::json_data(&v))
    }

}

/// The predicates on an item, written once for the two that judge them: the server, and a client
/// that reads the component conditions of a resource pack. Each reads its own tags (`p_set`) and
/// default components (`p_component`).
macro_rules! item_predicates {
    ($($methods:tt)*) => {
        impl Server {
            $($methods)*
        }
        impl crate::component_test::ComponentTests {
            $($methods)*
        }
    };
}

item_predicates! {
    /// Item predicate (`items`, `count`, exact `components`, partial `predicates`).
    pub(crate) fn p_item(&self, p: &Value, s: Option<&Stack>) -> bool {
        if !crate::resource_id::borrowed() {
            let air = Stack { id: "minecraft:air".into(), count: 0, components: None };
            return self.p_item_of(p, s.unwrap_or(&air));
        }
        match s {
            Some(s) => self.p_item_of(p, s),
            None => self.p_empty_item(p),
        }
    }

    pub(super) fn p_item_of(&self, p: &Value, s: &Stack) -> bool {
        if let Some(items) = p.get("items")
            && !self.p_set("minecraft:item", items, &s.id)
        {
            return false;
        }
        if !ints(p.get("count"), i64::from(s.count)) {
            return false;
        }
        self.p_components(p, s)
    }

    /// [`Self::p_item`] of an empty slot, read as air of count 0; the air stack is only built
    /// when the predicate asks for components (most predicates name an item and stop there).
    pub(super) fn p_empty_item(&self, p: &Value) -> bool {
        if let Some(items) = p.get("items")
            && !self.p_set("minecraft:item", items, "minecraft:air")
        {
            return false;
        }
        if !ints(p.get("count"), 0) {
            return false;
        }
        if p.get("components").is_none() && p.get("predicates").is_none() {
            return true;
        }
        self.p_components(p, &Stack { id: "minecraft:air".into(), count: 0, components: None })
    }

    /// `components` (exact equality) and `predicates` (partial predicates) of a stack.
    fn p_components(&self, p: &Value, s: &Stack) -> bool {
        self.p_components_of(p, &|n| self.stack_component(s, n))
    }

    /// `components` (exact equality) and `predicates` (partial predicates) of anything carrying
    /// components (stack, entity, block entity), each read by `comp`.
    fn p_components_of(&self, p: &Value, comp: &dyn Fn(&str) -> Option<Nbt>) -> bool {
        if let Some(Value::Object(exact)) = p.get("components") {
            // Both sides in the game's form, as it reads them (`{text:"A"}` is "A").
            for (k, want) in exact {
                let id = full_id(k.trim_start_matches('!'));
                let Some(have) = comp(&id) else { return false };
                let have = crate::items::canonical(&id, &have).unwrap_or(have);
                let Some(want) = crate::items::canonical(&id, &crate::items::json_data(want)) else { return false };
                if !crate::items::nbt_eq(&want, &have) {
                    return false;
                }
            }
        }
        if let Some(Value::Object(partial)) = p.get("predicates") {
            for (k, want) in partial {
                if !self.p_partial_of(&full_id(k), want, comp) {
                    return false;
                }
            }
        }
        true
    }

    /// Component of a stack as the predicates read it: an empty stack has none; every item has
    /// enchantments (none by default) unless its stack took them away.
    fn stack_component(&self, s: &Stack, name: &str) -> Option<Nbt> {
        if s.count <= 0 || s.id == "minecraft:air" {
            return None;
        }
        self.p_component(s, name).or_else(|| {
            let taken_away = || s.components.as_ref().is_some_and(|c| c.get("!minecraft:enchantments").is_some());
            (name == "minecraft:enchantments" && !taken_away()).then(|| Nbt::Compound(Vec::new()))
        })
    }

    /// Partial predicate of an item component.
    pub(crate) fn p_partial(&self, kind: &str, p: &Value, s: &Stack) -> bool {
        self.p_partial_of(kind, p, &|n| self.stack_component(s, n))
    }

    /// Partial predicate on the components read by `comp`: false without the component, whatever
    /// the predicate asks of it (the custom data alone, absent, are read as empty).
    fn p_partial_of(&self, kind: &str, p: &Value, comp: &dyn Fn(&str) -> Option<Nbt>) -> bool {
        match kind {
            "minecraft:damage" => {
                // False without an effective `damage` component (non-usable item); maximum durability 0
                // without `max_damage`.
                let Some(dmg) = comp(kind).and_then(|d| d.as_i64()).map(|d| d as i32) else { return false };
                let max = comp("minecraft:max_damage").and_then(|d| d.as_i64()).map_or(0, |d| d as i32);
                ints(p.get("durability"), i64::from(max.wrapping_sub(dmg))) && ints(p.get("damage"), i64::from(dmg))
            }
            "minecraft:enchantments" | "minecraft:stored_enchantments" => {
                let Some(list) = comp(kind) else { return false };
                let all: Vec<(String, i32)> = match list.get("levels").unwrap_or(&list) {
                    Nbt::Compound(f) => f.iter().map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0) as i32)).collect(),
                    _ => Vec::new(),
                };
                let arr: Vec<&Value> = match p {
                    Value::Array(a) => a.iter().collect(),
                    o => vec![o],
                };
                arr.into_iter().all(|e| match e.get("enchantments") {
                    Some(set) => all.iter().any(|(id, lvl)| {
                        self.p_set("minecraft:enchantment", set, id) && ints(e.get("levels"), i64::from(*lvl))
                    }),
                    None => match e.get("levels") {
                        Some(lv) => all.iter().any(|(_, lvl)| ints(Some(lv), i64::from(*lvl))),
                        None => !all.is_empty(),
                    },
                })
            }
            "minecraft:potion_contents" => {
                // `{potions, effects}`: base potion in the set (absent = failure), then
                // effects (potion then added, durations not scaled) in a collection.
                let Some(c) = comp(kind) else { return false };
                let potion = match &c {
                    Nbt::String(s) => Some(s.clone()),
                    c => c.get("potion").and_then(Nbt::as_str).map(str::to_owned),
                };
                if let Some(set) = p.get("potions")
                    && !potion.as_deref().is_some_and(|id| self.p_set("minecraft:potion", set, &full_id(id)))
                {
                    return false;
                }
                let Some(eff) = p.get("effects") else { return true };
                let all = crate::potions::contents_effects(&c);
                self.p_coll(Some(eff), &all, effect_test)
            }
            "minecraft:custom_data" => {
                let have = comp(kind).unwrap_or(Nbt::Compound(Vec::new()));
                nbt_of_json(p).is_some_and(|want| crate::commands::select::nbt_matches(&want, &have))
            }
            "minecraft:container" | "minecraft:bundle_contents" => {
                // Without the component, false even with nothing asked of the contents
                // (`clear @s *[container~{}]` must not take the whole inventory).
                let Some(Nbt::List(l)) = comp(kind) else { return false };
                let items: Vec<Stack> =
                    l.iter().filter_map(|e| Stack::from_nbt(e.get("item").unwrap_or(e))).collect();
                self.p_collection(p.get("items"), &items)
            }
            "minecraft:jukebox_playable" => {
                let Some(c) = comp(kind) else { return false };
                let song = c.get("song").and_then(Nbt::as_str).or(c.as_str()).unwrap_or("").to_owned();
                p.get("song").is_none_or(|set| self.p_set("minecraft:jukebox_song", set, &song))
            }
            "minecraft:trim" => {
                let Some(c) = comp(kind) else { return false };
                let mat = c.get("material").and_then(Nbt::as_str).unwrap_or("").to_owned();
                let pat = c.get("pattern").and_then(Nbt::as_str).unwrap_or("").to_owned();
                p.get("material").is_none_or(|set| self.p_set("minecraft:trim_material", set, &mat))
                    && p.get("pattern").is_none_or(|set| self.p_set("minecraft:trim_pattern", set, &pat))
            }
            "minecraft:villager/variant" => {
                let Some(c) = comp(kind) else { return false };
                c.as_str().is_some_and(|v| self.p_set("minecraft:villager_type", p, v))
            }
            "minecraft:writable_book_content" => {
                // Pages (raw text of each page) in a collection.
                let Some(c) = comp(kind) else { return false };
                let pages: Vec<&Nbt> = crate::nbtio::list(c.get("pages")).iter().map(filterable_raw).collect();
                self.p_coll(p.get("pages"), &pages, |w, pg| w.as_str().is_some_and(|t| pg.as_str() == Some(t)))
            }
            "minecraft:written_book_content" => {
                let Some(c) = comp(kind) else { return false };
                if let Some(a) = p.get("author").and_then(Value::as_str)
                    && c.get("author").and_then(Nbt::as_str) != Some(a)
                {
                    return false;
                }
                if let Some(t) = p.get("title").and_then(Value::as_str)
                    && c.get("title").map(filterable_raw).and_then(Nbt::as_str) != Some(t)
                {
                    return false;
                }
                if !ints(p.get("generation"), c.get("generation").and_then(Nbt::as_i64).unwrap_or(0)) {
                    return false;
                }
                if let Some(r) = opt_bool(p, "resolved")
                    && c.get("resolved").and_then(Nbt::as_i64).is_some_and(|v| v != 0) != r
                {
                    return false;
                }
                // Pages: raw component of each page equal to the expected component.
                let pages: Vec<Option<rc_text::Component>> = crate::nbtio::list(c.get("pages"))
                    .iter()
                    .map(|pg| rc_text::from_nbt(filterable_raw(pg)))
                    .collect();
                self.p_coll(p.get("pages"), &pages, |w, pg| {
                    pg.is_some() && rc_text::from_nbt(&crate::recipes::json_to_nbt(w)) == *pg
                })
            }
            "minecraft:firework_explosion" => {
                let Some(c) = comp(kind) else { return false };
                firework_test(p, &c)
            }
            "minecraft:fireworks" => {
                let Some(c) = comp(kind) else { return false };
                let explosions: Vec<&Nbt> = crate::nbtio::list(c.get("explosions")).iter().collect();
                self.p_coll(p.get("explosions"), &explosions, |w, e| firework_test(w, e))
                    && ints(p.get("flight_duration"), i64::from(crate::items::flight_duration(&c)))
            }
            "minecraft:attribute_modifiers" => {
                // List `{type, id, amount, operation, slot}` (old form `{modifiers: […]}` also read).
                let Some(c) = comp(kind) else { return false };
                let list = match &c {
                    Nbt::List(l) => l.as_slice(),
                    c => crate::nbtio::list(c.get("modifiers")),
                };
                let entries: Vec<&Nbt> = list.iter().collect();
                self.p_coll(p.get("modifiers"), &entries, |w, e| self.modifier_test(w, e))
            }
            // Others: presence of the component.
            other => comp(other).is_some(),
        }
    }

    /// Item collection predicate: `contains`, `count`, `size`.
    fn p_collection(&self, p: Option<&Value>, items: &[Stack]) -> bool {
        self.p_coll(p, items, |w, s| self.p_item(w, Some(s)))
    }

    /// Predicate on any collection (`contains`, `count`, `size`); `test` judges an element.
    fn p_coll<T>(&self, p: Option<&Value>, items: &[T], test: impl Fn(&Value, &T) -> bool) -> bool {
        let Some(p) = p else { return true };
        if let Some(Value::Array(want)) = p.get("contains") {
            // Each element removes all the tests it satisfies.
            let mut left: Vec<&Value> = want.iter().collect();
            for s in items {
                if left.is_empty() {
                    break;
                }
                left.retain(|w| !test(w, s));
            }
            if !left.is_empty() {
                return false;
            }
        }
        if let Some(Value::Array(counts)) = p.get("count") {
            for c in counts {
                let n = items.iter().filter(|s| test(&c["test"], s)).count();
                if !ints(c.get("count"), n as i64) {
                    return false;
                }
            }
        }
        ints(p.get("size"), items.len() as i64)
    }

    /// Attribute modifier (`type`, `id`, `amount`, `operation`, `slot`: default `any`).
    fn modifier_test(&self, w: &Value, e: &Nbt) -> bool {
        let s = |k: &str| e.get(k).and_then(Nbt::as_str).map(str::to_owned);
        if let Some(set) = w.get("attribute")
            && !s("type").is_some_and(|t| self.p_set("minecraft:attribute", set, &full_id(&t)))
        {
            return false;
        }
        if let Some(id) = w.get("id").and_then(Value::as_str)
            && s("id").as_deref().map(full_id) != Some(full_id(id))
        {
            return false;
        }
        let amount = match e.get("amount") {
            Some(Nbt::Double(d)) => *d,
            Some(Nbt::Float(f)) => f64::from(*f),
            Some(o) => o.as_i64().unwrap_or(0) as f64,
            None => 0.0,
        };
        if !doubles(w.get("amount"), amount) {
            return false;
        }
        if let Some(op) = w.get("operation").and_then(Value::as_str)
            && s("operation").as_deref() != Some(op)
        {
            return false;
        }
        w.get("slot").and_then(Value::as_str).is_none_or(|slot| s("slot").as_deref().unwrap_or("any") == slot)
    }
}

impl Server {
    // ---- Locations ------------------------------------------------------------------------------

    /// Location predicate at `(x, y, z)` in the current dimension.
    pub(crate) fn p_location(&self, p: &Value, x: f64, y: f64, z: f64) -> bool {
        if let Some(pos) = p.get("position")
            && !(doubles(pos.get("x"), x) && doubles(pos.get("y"), y) && doubles(pos.get("z"), z))
        {
            return false;
        }
        if let Some(d) = p.get("dimension").and_then(Value::as_str)
            && !id_eq(d, &self.dim.name)
        {
            return false;
        }
        let bp = [x.floor() as i32, y.floor() as i32, z.floor() as i32];
        let loaded = self.is_loaded(bp);
        if let Some(b) = p.get("biomes")
            && !(loaded && self.p_biome_set(b, bp))
        {
            return false;
        }
        if let Some(st) = p.get("structures")
            && !(loaded && self.p_structure_at(bp, st))
        {
            return false;
        }
        if let Some(sm) = opt_bool(p, "smokey")
            && !(loaded && sm == crate::mobs::wild::hive::smokey(self, bp))
        {
            return false;
        }
        if let Some(l) = p.get("light")
            && !(loaded && ints(l.get("light"), i64::from(self.p_local_brightness(bp))))
        {
            return false;
        }
        if let Some(b) = p.get("block")
            && !self.p_block(b, bp)
        {
            return false;
        }
        if let Some(f) = p.get("fluid")
            && !self.p_fluid(f, bp)
        {
            return false;
        }
        if let Some(sky) = opt_bool(p, "can_see_sky")
            && sky != self.p_can_see_sky(bp)
        {
            return false;
        }
        true
    }

    /// The biome at `bp` is in the set `b`; the name is lent instead of copied
    /// (`RUSTCRAFT_OPT_LOCATIONFAST`: every 20 ticks, once per active `location` criterion).
    fn p_biome_set(&self, b: &Value, bp: [i32; 3]) -> bool {
        if self.prog.paths.location_fast {
            self.p_set("minecraft:worldgen/biome", b, self.biome_str(bp))
        } else {
            self.p_set("minecraft:worldgen/biome", b, &self.biome_name(bp))
        }
    }

    /// Raw local brightness: darkened sky, block.
    fn p_local_brightness(&self, p: [i32; 3]) -> i32 {
        let sky = self.light_at(p, true) - self.sky_darken();
        sky.max(self.light_at(p, false))
    }

    /// Visible sky: above the "motion blocking" height map.
    fn p_can_see_sky(&self, p: [i32; 3]) -> bool {
        if p[1] >= self.dim.height.min_y + self.dim.height.sections as i32 * 16 {
            return true;
        }
        self.light_at(p, true) >= 15
    }

    /// Block predicate (`BlockPredicate`) at `p`.
    pub(crate) fn p_block(&self, b: &Value, p: [i32; 3]) -> bool {
        if !self.is_loaded(p) {
            return false;
        }
        let s = self.get(p);
        if !self.p_block_state(b.get("blocks"), b.get("state"), s) {
            return false;
        }
        if let Some(n) = b.get("nbt") {
            let Some(be) = self.block_data_view(p) else { return false };
            let Some(want) = nbt_of_json(n) else { return false };
            if !crate::commands::select::nbt_matches(&want, &be) {
                return false;
            }
        }
        let asks = |k: &str| b.get(k).and_then(Value::as_object).is_some_and(|o| !o.is_empty());
        if asks("components") || asks("predicates") {
            let Some(be) = self.block_data_view(p) else { return false };
            let have = crate::loot::be::collect(&be);
            let comp = |n: &str| {
                have.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).or_else(|| crate::loot::be::empty_of(&be, n))
            };
            return self.p_components_of(b, &comp);
        }
        true
    }

    /// "State" part of a block predicate: its block set and its state properties.
    pub(crate) fn p_block_state(&self, blocks: Option<&Value>, state: Option<&Value>, s: u32) -> bool {
        let name = self.data.block_of(s).map_or("", |b| b.name.as_str());
        if let Some(set) = blocks
            && !self.p_set("minecraft:block", set, name)
        {
            return false;
        }
        if let Some(Value::Object(props)) = state {
            let v = self.view();
            for (k, want) in props {
                let Some(have) = v.get_named(s, k) else { return false };
                if !prop_match(want, have) {
                    return false;
                }
            }
        }
        true
    }

    /// Identifier of the fluid at `p` (`minecraft:empty` without one).
    pub(crate) fn fluid_name(&self, p: [i32; 3]) -> &'static str {
        let fl = self.fluid_at(p);
        match (fl.kind, fl.source) {
            (1, true) => "minecraft:water",
            (1, false) => "minecraft:flowing_water",
            (2, true) => "minecraft:lava",
            (2, false) => "minecraft:flowing_lava",
            _ => "minecraft:empty",
        }
    }

    fn p_fluid(&self, f: &Value, p: [i32; 3]) -> bool {
        if !self.is_loaded(p) {
            return false;
        }
        let fl = self.fluid_at(p);
        let name = self.fluid_name(p);
        if let Some(set) = f.get("fluids")
            && !self.p_set("minecraft:fluid", set, name)
        {
            return false;
        }
        if let Some(Value::Object(props)) = f.get("state") {
            for (k, want) in props {
                // No fluid has no property at all, and a source no level.
                let have = match k.as_str() {
                    "level" if fl.kind != 0 && !fl.source => fl.amount.to_string(),
                    "falling" if fl.kind != 0 => fl.falling.to_string(),
                    _ => return false,
                };
                if !prop_match(want, &have) {
                    return false;
                }
            }
        }
        true
    }

    /// Structure (set) one of whose pieces contains `p`, from the references of its loaded chunk
    /// and the starts they name, in loaded chunks or not.
    pub(crate) fn p_structure_at(&self, p: [i32; 3], set: &Value) -> bool {
        let Some(Some(c)) = self.chunks.get(&(p[0] >> 4, p[2] >> 4)) else { return false };
        let refs = c.root.get("structures").and_then(|s| s.get("References"));
        let Some(Nbt::Compound(refs)) = refs else { return false };
        // Structure tags read from the game data (they are not part of the
        // tags sent to the client).
        let in_tag = |t: &str, x: &str| self.structure_tag_members(&format!("#{t}")).iter().any(|m| m == x);
        for (name, starts) in refs {
            if !in_set(set, name, &in_tag) {
                continue;
            }
            for start_chunk in referenced_start_chunks(starts) {
                let Some(starts) = self.structure_starts_of(start_chunk) else { continue };
                let Some(start) = starts.get(name) else { continue };
                if crate::nbtio::list(start.get("Children")).iter().any(|piece| piece_box_holds(piece, p)) {
                    return true;
                }
            }
        }
        false
    }

    // ---- Entities ---------------------------------------------------------------------------

    /// Type identifier of an entity; a mob's or a projectile's is lent from its kind
    /// (`RUSTCRAFT_OPT_LOCATIONFAST`), the others built as before.
    pub(crate) fn w_type(&self, w: Who<'_>) -> std::borrow::Cow<'static, str> {
        use std::borrow::Cow;
        let lend = self.prog.paths.location_fast;
        match w {
            Who::E(e) => Cow::Owned(self.ent_type(e)),
            Who::Mob(m) if lend => Cow::Borrowed(m.kind.info().name),
            Who::Proj(p) if lend => Cow::Borrowed(p.kind.name()),
            Who::Mob(m) => Cow::Owned(m.kind.info().name.to_owned()),
            Who::Proj(p) => Cow::Owned(p.kind.name().to_owned()),
            Who::Cloud(c) => Cow::Borrowed(Loose::Cloud(c).type_name()),
        }
    }

    pub(crate) fn w_pos(&self, w: Who<'_>) -> [f64; 3] {
        match w {
            Who::E(e) => self.e_pos(e),
            Who::Mob(m) => m.pos(),
            Who::Proj(p) => p.pos,
            Who::Cloud(c) => c.pos,
        }
    }

    fn w_mob<'a>(&'a self, w: Who<'a>) -> Option<&'a Mob> {
        match w {
            Who::Mob(m) => Some(m),
            Who::E(E::Mob(i)) => self.mobs.mob_ref_any(i),
            Who::E(_) | Who::Proj(_) | Who::Cloud(_) => None,
        }
    }

    /// Entity NBT as the `nbt` predicates and the selectors' `nbt` option compare it:
    /// save without the type id `id`, plus the held item for the player.
    pub(crate) fn w_nbt(&self, w: Who<'_>) -> Nbt {
        let mut n = match w {
            Who::E(e) => self.ent_nbt(e),
            Who::Mob(m) => self.mob_nbt(m),
            Who::Proj(p) => self.proj_to_nbt(p),
            Who::Cloud(c) => self.loose_nbt(Loose::Cloud(c)),
        };
        if let Nbt::Compound(f) = &mut n {
            f.retain(|(k, _)| k != "id");
        }
        if matches!(w, Who::E(E::Player))
            && let Some(s) = &self.slots[36 + self.held as usize]
        {
            crate::nbtio::set(&mut n, "SelectedItem", s.to_nbt(None));
        }
        n
    }

    fn w_living(&self, w: Who<'_>) -> bool {
        match w {
            Who::E(E::Player) | Who::Mob(_) => true,
            Who::E(e) => self.ent_is_living(e),
            Who::Proj(_) | Who::Cloud(_) => false,
        }
    }

    /// Equipment: head, chest, legs, feet, body, hand, offhand.
    fn w_equipment(&self, w: Who<'_>, slot: &str) -> Option<Stack> {
        let of_player = |slots: &[Option<Stack>], held: i32| {
            slots.get(crate::player::equipment_slot_named(held, slot)?).cloned().flatten()
        };
        match w {
            Who::E(E::Player) => of_player(&self.slots, self.held),
            Who::E(E::OtherPlayer(id)) => self.other_player(id).and_then(|c| of_player(&c.slots, c.held)),
            _ => match self.w_mob(w) {
                Some(m) => crate::mobs::mob::slot_index(slot).and_then(|i| m.equipment[i].clone()),
                None => {
                    let n = self.w_nbt(w);
                    n.get("equipment").and_then(|e| e.get(slot)).and_then(Stack::from_nbt)
                }
            },
        }
    }

    /// Highest level of enchantment `ench` among the pieces `w` wears or holds in the slots the
    /// enchantment works in (whoever wears them); 0 for an entity that is not alive.
    fn w_enchantment_level(&self, w: Who<'_>, ench: &str) -> i32 {
        use crate::mobs::mob::SLOT_NAMES;
        let Some(def) = self.life.pack.get("enchantment", ench) else { return 0 };
        let level_in = |(slot, s): (usize, Option<&Stack>)| {
            s.filter(|_| crate::ench_fx::slot_matches(&def, SLOT_NAMES[slot]))
                .map_or(0, |s| self.life.items.enchantment(s, ench))
        };
        let highest = match w {
            Who::E(E::Player) => self.player_gear().into_iter().map(level_in).max(),
            _ => match self.w_mob(w) {
                Some(m) => m.equipment.iter().map(Option::as_ref).enumerate().map(level_in).max(),
                None if self.w_living(w) => {
                    SLOT_NAMES.iter().enumerate().map(|(i, slot)| level_in((i, self.w_equipment(w, slot).as_ref()))).max()
                }
                None => None,
            },
        };
        highest.unwrap_or(0)
    }

    /// Active effects: the player's, a mob's, or those of a living entity kept as its compound.
    fn w_effects(&self, w: Who<'_>) -> Vec<Inst> {
        match w {
            Who::E(E::Player) => self.life.fx.list.clone(),
            Who::E(E::OtherPlayer(id)) => self.other_player(id).map(|c| c.fx.list.clone()).unwrap_or_default(),
            _ => match self.w_mob(w) {
                Some(m) => m.x.effects.clone(),
                None => self.other(self.w_id(w)).map(crate::effects::saved).unwrap_or_default(),
            },
        }
    }

    fn w_flag(&self, w: Who<'_>, flag: &str) -> bool {
        match w {
            Who::E(E::Player) => match flag {
                "on_ground" => self.on_ground,
                "on_fire" => self.life.vit.fire > 0,
                // The pose: not while flying, and also under a ceiling too low to stand up.
                "sneaking" => self.player_crouches(),
                "sprinting" => self.life.vit.sprinting,
                // Flight: elytra glide or ability flight.
                "flying" => self.flying || self.proj_player.fall_flying,
                "fall_flying" => self.proj_player.fall_flying,
                "swimming" => self.mobs.sea.player_swimming,
                "in_water" => self.player_in_water(),
                _ => false,
            },
            // The same for a player of the world who is not installed, from its kept state.
            Who::E(E::OtherPlayer(id)) => self.other_player(id).is_some_and(|c| match flag {
                "on_ground" => c.on_ground,
                "on_fire" => c.vit.fire > 0,
                "sneaking" => c.vit.pose_room.last == crate::mobs::PlayerPose::Crouching,
                "sprinting" => c.vit.sprinting,
                "flying" => c.flying || c.proj_player.fall_flying,
                "fall_flying" => c.proj_player.fall_flying,
                "swimming" => c.swimming,
                "in_water" => self.guest_in_water(c),
                _ => false,
            }),
            _ => match self.w_mob(w) {
                Some(m) => match flag {
                    "on_ground" => m.on_ground,
                    "on_fire" => m.on_fire(),
                    "baby" => m.is_baby(),
                    "in_water" => m.in_water,
                    "sprinting" => m.synced_shared_flags() & 8 != 0,
                    "swimming" => m.synced_shared_flags() & 0x10 != 0,
                    // The fox crouches by a flag of its own.
                    "sneaking" if m.kind == crate::mobs::species::Kind::Fox => m.wild.flags & 4 != 0,
                    "sneaking" => m.synced_pose() == 5,
                    _ => false,
                },
                None => {
                    if flag == "in_water" {
                        return matches!(w, Who::E(e) if self.cart_of(e).is_some_and(|c| c.in_water));
                    }
                    let n = self.w_nbt(w);
                    match flag {
                        // A mannequin's pose (no other of these entities has one).
                        "sneaking" => n.get("pose").and_then(Nbt::as_str) == Some("crouching"),
                        "on_ground" => n.get("OnGround").and_then(Nbt::as_i64).is_some_and(|v| v != 0),
                        "on_fire" => {
                            n.get("Fire").and_then(Nbt::as_i64).is_some_and(|v| v > 0)
                                || self.living_deco_burns(self.w_id(w))
                        }
                        // A small armor stand counts as a baby.
                        "baby" => {
                            n.get("Age").and_then(Nbt::as_i64).is_some_and(|v| v < 0)
                                || n.get("Small").and_then(Nbt::as_i64).is_some_and(|v| v != 0)
                        }
                        _ => false,
                    }
                }
            },
        }
    }

    /// Known movement: last move received from the client for the player (or that of what carries
    /// it), that of its rider for a steered mount, velocity otherwise.
    pub(crate) fn w_velocity(&self, w: Who<'_>) -> [f64; 3] {
        match w {
            Who::E(E::Player) => self.player_known_movement(),
            Who::E(E::OtherPlayer(id)) => self.other_player(id).map_or([0.0; 3], |c| self.other_known_movement(c)),
            Who::Proj(p) => p.vel,
            Who::Cloud(c) => c.vel,
            Who::E(e) if self.cart_of(e).is_some() => {
                self.cart_of(e).map_or([0.0; 3], |c| self.known_movement_of_cart(c))
            }
            _ => match self.w_mob(w) {
                Some(m) => self.known_movement_of(m),
                None => crate::nbtio::f64s::<3>(self.w_nbt(w).get("Motion")).unwrap_or_default(),
            },
        }
    }

    fn w_fall(&self, w: Who<'_>) -> f64 {
        match w {
            Who::E(E::Player) => self.life.vit.fall,
            Who::E(E::OtherPlayer(id)) => self.other_player(id).map_or(0.0, |c| c.vit.fall),
            _ => self.w_mob(w).map_or(0.0, |m| m.fall_distance),
        }
    }

    /// Block under the feet at `off` (common rule of the supporting block).
    fn w_on_pos(&self, w: Who<'_>, off: f32) -> [i32; 3] {
        let support = match w {
            Who::E(E::Player) => self.player_support(),
            Who::E(E::OtherPlayer(id)) => self.other_player(id).and_then(|c| self.guest_support(c)),
            Who::Mob(m) => m.support,
            Who::E(E::Mob(i)) => self.mobs.mob_ref_any(i).and_then(|m| m.support),
            Who::E(e) => self.cart_of(e).and_then(|c| c.support),
            Who::Proj(_) | Who::Cloud(_) => None,
        };
        self.on_pos(self.w_pos(w), support, off)
    }

    /// Entity predicate (named sub-predicates); `None`: false.
    pub(crate) fn p_entity(&self, p: &Value, w: Option<Who<'_>>, origin: Option<[f64; 3]>) -> bool {
        let Some(w) = w else { return false };
        let Value::Object(parts) = p else { return true };
        // Game order: type first, NBT last; the result is the same (AND).
        for (k, v) in parts {
            if !self.p_entity_part(&full_id(k), v, w, origin) {
                return false;
            }
        }
        true
    }

    /// Entity predicate on an entity no longer held, of which only the type is known (primed TNT, a
    /// fireball…): the type is tested, any other part fails.
    pub(crate) fn p_entity_of_type(&self, p: &Value, ty: &str) -> bool {
        p.as_object().is_some_and(|parts| {
            parts.iter().all(|(k, v)| {
                matches!(full_id(k).as_ref(), "minecraft:entity_type" | "minecraft:type")
                    && self.p_set("minecraft:entity_type", v, ty)
            })
        })
    }

    /// Location part of an entity predicate, or location check, at `at`: read in this world, unless
    /// the entity is read in its own world for a command source of another one, whose world
    /// answers it ([`LocationsInSourceWorld`]).
    fn p_entity_location(&self, v: &Value, at: [f64; 3]) -> bool {
        if let Some(asked) = self.locations_in_source_world.borrow_mut().as_mut() {
            return asked.answer_or_ask(v, at);
        }
        self.p_location(v, at[0], at[1], at[2])
    }

    fn p_entity_part(&self, k: &str, v: &Value, w: Who<'_>, origin: Option<[f64; 3]>) -> bool {
        match k {
            "minecraft:entity_type" | "minecraft:type" => self.p_set("minecraft:entity_type", v, &self.w_type(w)),
            "minecraft:location" => self.p_entity_location(v, self.w_pos(w)),
            "minecraft:stepping_on" => {
                if !self.w_flag(w, "on_ground") {
                    return false;
                }
                let b = self.w_on_pos(w, 1.0e-5);
                self.p_entity_location(v, [f64::from(b[0]) + 0.5, f64::from(b[1]) + 0.5, f64::from(b[2]) + 0.5])
            }
            "minecraft:movement_affected_by" => {
                // An item on the ground and an experience orb read the block a whole block below.
                let off = if matches!(w, Who::E(E::Item(_) | E::Orb(_))) { 0.999_999 } else { 0.500_001 };
                let b = self.w_on_pos(w, off);
                self.p_entity_location(v, [f64::from(b[0]) + 0.5, f64::from(b[1]) + 0.5, f64::from(b[2]) + 0.5])
            }
            "minecraft:distance" => {
                let Some(o) = origin else { return false };
                let e = self.w_pos(w);
                p_distance(v, o, e)
            }
            "minecraft:movement" => {
                let m = self.w_velocity(w);
                let (x, y, z) = (m[0] * 20.0, m[1] * 20.0, m[2] * 20.0);
                doubles(v.get("x"), x)
                    && doubles(v.get("y"), y)
                    && doubles(v.get("z"), z)
                    && doubles_sqr(v.get("speed"), x * x + y * y + z * z)
                    && doubles_sqr(v.get("horizontal_speed"), x * x + z * z)
                    && doubles(v.get("vertical_speed"), y.abs())
                    && doubles(v.get("fall_distance"), self.w_fall(w))
            }
            "minecraft:effects" => {
                let have = self.w_effects(w);
                if !self.w_living(w) {
                    return false;
                }
                let Value::Object(want) = v else { return true };
                want.iter().all(|(id, pr)| {
                    have.iter().find(|e| id_eq(id, &e.id)).is_some_and(|e| {
                        ints(pr.get("amplifier"), i64::from(e.amp))
                            && ints(pr.get("duration"), i64::from(e.dur))
                            && opt_bool(pr, "ambient").is_none_or(|b| b == e.ambient)
                            && opt_bool(pr, "visible").is_none_or(|b| b == e.visible)
                    })
                })
            }
            "minecraft:nbt" => {
                nbt_of_json(v).is_some_and(|want| crate::commands::select::nbt_matches(&want, &self.w_nbt(w)))
            }
            "minecraft:flags" => {
                let chk = |key: &str, flag: &str| opt_bool(v, key).is_none_or(|b| b == self.w_flag(w, flag));
                let living = self.w_living(w);
                chk("is_on_ground", "on_ground")
                    && chk("is_on_fire", "on_fire")
                    && chk("is_sneaking", "sneaking")
                    && chk("is_sprinting", "sprinting")
                    && chk("is_swimming", "swimming")
                    && opt_bool(v, "is_flying").is_none_or(|b| b == (living && self.w_flag(w, "flying")))
                    && chk("is_in_water", "in_water")
                    && opt_bool(v, "is_fall_flying").is_none_or(|b| !living || b == self.w_flag(w, "fall_flying"))
                    && opt_bool(v, "is_baby").is_none_or(|b| !living || b == self.w_flag(w, "baby"))
            }
            "minecraft:equipment" => {
                if !self.w_living(w) {
                    return false;
                }
                ["head", "chest", "legs", "feet", "body", "mainhand", "offhand"]
                    .iter()
                    .all(|s| v.get(*s).is_none_or(|ip| self.p_item(ip, self.w_equipment(w, s).as_ref())))
            }
            "minecraft:periodic_tick" => {
                let n = whole(v).unwrap_or(1).max(1);
                let tc = match (self.w_mob(w), w) {
                    (Some(m), _) => i64::from(m.tick_count),
                    (None, Who::E(E::Player)) => self.life.vit.age as i64,
                    (None, Who::E(E::OtherPlayer(id))) => self.other_player(id).map_or(0, |c| c.vit.age as i64),
                    (None, _) => self.tick as i64,
                };
                tc % n == 0
            }
            // W8c: direct vehicle; passenger: any one of the passengers.
            "minecraft:vehicle" => {
                let veh = match w {
                    Who::E(E::Player) => self.mobs.mounts.riding.vehicle.or(self.pcart.vehicle),
                    Who::E(E::OtherPlayer(id)) => self.other_player(id).and_then(|c| c.vehicle_id()),
                    _ => self.w_mob(w).and_then(|m| m.mount.vehicle),
                };
                // G5-F06: the vehicle can be a minecart.
                self.p_entity(v, veh.map(|i| Who::E(self.vehicle_e(i))), origin)
            }
            "minecraft:passenger" => match (self.w_mob(w), w) {
                (Some(m), _) => {
                    m.mount.passengers.iter().any(|&p| self.p_entity(v, Some(Who::E(self.passenger_entity(p))), origin))
                }
                // A minecart or a boat.
                (None, Who::E(e)) => {
                    self.relation_passengers(e).into_iter().any(|p| self.p_entity(v, Some(Who::E(p)), origin))
                }
                (None, _) => false,
            },
            "minecraft:targeted_entity" => match self.w_mob(w).and_then(|m| m.target) {
                Some(Ent::Player) => self.p_entity(v, Some(Who::E(E::Player)), origin),
                Some(Ent::Mob(i)) => self.p_entity(v, Some(Who::E(E::Mob(i))), origin),
                None => false,
            },
            "minecraft:team" => self.w_team(w).is_some_and(|t| Some(t.name.as_str()) == v.as_str()),
            "minecraft:slots" => {
                let Value::Object(slots) = v else { return true };
                slots.iter().all(|(range, ip)| self.w_slots(w, range).iter().any(|s| self.p_item(ip, s.as_ref())))
            }
            "minecraft:components" => {
                let Value::Object(want) = v else { return true };
                want.iter().all(|(k, val)| self.w_component(w, &full_id(k)).is_some_and(|have| json_eq_nbt(val, &have)))
            }
            // The partial predicates of the items, on the entity's own components.
            "minecraft:predicates" => {
                let Value::Object(want) = v else { return true };
                want.iter().all(|(k, pv)| self.p_partial_of(&full_id(k), pv, &|n| self.w_component(w, n)))
            }
            "minecraft:entity_tags" => {
                let tags = match w {
                    Who::E(e) => self.ent_tags(e),
                    Who::Mob(_) | Who::Proj(_) | Who::Cloud(_) => crate::nbtio::list(self.w_nbt(w).get("Tags"))
                        .iter()
                        .filter_map(|t| t.as_str().map(str::to_owned))
                        .collect(),
                };
                let has = |key: &str| -> Vec<String> {
                    v.get(key)
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default()
                };
                let any = has("any_of");
                let all = has("all_of");
                let none = has("none_of");
                (v.get("any_of").is_none() || any.iter().any(|t| tags.contains(t)))
                    && (v.get("none_of").is_none() || !none.iter().any(|t| tags.contains(t)))
                    && all.iter().all(|t| tags.contains(t))
            }
            "minecraft:type_specific/player" => self.p_player(v, w),
            "minecraft:type_specific/cube_mob" => {
                let size = self.w_nbt(w).get("Size").and_then(Nbt::as_i64);
                let cube = matches!(
                    self.w_type(w).as_ref(),
                    "minecraft:slime" | "minecraft:magma_cube" | "minecraft:sulfur_cube"
                );
                cube && ints(v.get("size"), size.unwrap_or(0) + 1)
            }
            "minecraft:type_specific/sheep" => match self.w_mob(w) {
                Some(m) if m.kind == crate::mobs::species::Kind::Sheep => {
                    opt_bool(v, "sheared").is_none_or(|b| b == m.sheared)
                }
                _ => false,
            },
            // Pillager: absent fields = false; current or active raid at its position; captain =
            // ominous banner on the head and patrol leader.
            "minecraft:type_specific/raider" => self.w_mob(w).is_some_and(|m| {
                crate::mobs::illagers::is_raider(m.kind)
                    && self.raider_has_raid(m) == opt_bool(v, "has_raid").unwrap_or(false)
                    && crate::mobs::illagers::is_captain(m) == opt_bool(v, "is_captain").unwrap_or(false)
            }),
            // Bobber: without `in_open_water`, true for any entity.
            "minecraft:type_specific/fishing_hook" => opt_bool(v, "in_open_water").is_none_or(|want| {
                let id = self.w_id(w);
                self.proj.hooks.iter().flatten().any(|h| h.p.id == id && h.open_water == want)
            }),
            "minecraft:type_specific/lightning" => false,
            _ => false,
        }
    }

    /// Stacks in the slots of `w` a slot name designates (the slots `w` does not have left out).
    fn w_slots(&self, w: Who<'_>, range: &str) -> Vec<Option<Stack>> {
        let ids = slot_ids(range).into_iter();
        match w {
            // A projectile and a mob are read on themselves: they are out of their list while they
            // are resolved.
            Who::Proj(p) => ids.filter(|&id| id == 0).filter_map(|_| p.slot_item().cloned().map(Some)).collect(),
            Who::Mob(m) => ids.filter_map(|id| mob_slot(m, id)).map(|s| mob_slot_get(m, s)).collect(),
            Who::E(e) => self.entity_slots(e, ids).into_iter().map(|s| self.slot_get_of(Some(e), s)).collect(),
            Who::Cloud(_) => Vec::new(),
        }
    }

    /// Component of an entity, as a stack would carry it: its custom name, its custom data (always
    /// there, empty by default) and what its type keeps in components (variants, colours, the
    /// potion of a cloud, the profile of a mannequin).
    fn w_component(&self, w: Who<'_>, k: &str) -> Option<Nbt> {
        let component = k.strip_prefix("minecraft:")?;
        match component {
            "custom_name" => return self.w_custom_name(w),
            "custom_data" => return Some(self.w_nbt(w).get("data").cloned().unwrap_or(Nbt::Compound(Vec::new()))),
            _ => {}
        }
        if let Some(m) = self.w_mob(w) {
            return self.species_component(m, component);
        }
        let ty = self.w_type(w);
        let field = |key: &str| self.w_nbt(w).get(key).cloned();
        match (ty.trim_start_matches("minecraft:"), component) {
            ("painting", "painting/variant") => field("variant"),
            ("cushion", "cushion/color") => field("color"),
            ("mannequin", "profile") => field("profile"),
            ("area_effect_cloud", "potion_contents") => {
                Some(field("potion_contents").unwrap_or(Nbt::Compound(Vec::new())))
            }
            ("area_effect_cloud", "potion_duration_scale") => {
                Some(field("potion_duration_scale").unwrap_or(Nbt::Float(1.0)))
            }
            _ => None,
        }
    }

    /// "Player" sub-predicate.
    fn p_player(&self, v: &Value, w: Who<'_>) -> bool {
        // Another player than the installed one: the same, from its kept state.
        let (e, vit, game_mode, known, prog) = match w {
            Who::E(e @ E::Player) => (e, &self.life.vit, self.game_mode, &self.life.known, &*self.prog),
            Who::E(e @ E::OtherPlayer(id)) => match self.other_player(id) {
                Some(c) => (e, &c.vit, c.game_mode, &c.known, &*c.prog),
                None => return false,
            },
            _ => return false,
        };
        if !ints(v.get("level"), i64::from(vit.xp_level)) {
            return false;
        }
        if let Some(f) = v.get("food")
            && !(ints(f.get("level"), i64::from(vit.food)) && doubles(f.get("saturation"), f64::from(vit.saturation)))
        {
            return false;
        }
        if let Some(Value::Array(modes)) = v.get("gamemode") {
            let names = ["survival", "creative", "adventure", "spectator"];
            let cur = names.get(game_mode as usize).copied().unwrap_or("survival");
            if !modes.iter().any(|m| m.as_str() == Some(cur)) {
                return false;
            }
        }
        if let Some(Value::Array(stats)) = v.get("stats") {
            for s in stats {
                let ty = full_id(s["type"].as_str().unwrap_or(""));
                let key = full_id(s["stat"].as_str().unwrap_or(""));
                if !ints(s.get("value"), i64::from(prog.stats.get(&ty, &key))) {
                    return false;
                }
            }
        }
        if let Some(Value::Object(recipes)) = v.get("recipes") {
            for (id, want) in recipes {
                if known.contains(full_id(id).as_ref()) != flag(want).unwrap_or(true) {
                    return false;
                }
            }
        }
        if let Some(Value::Object(advs)) = v.get("advancements") {
            for (id, want) in advs {
                if !prog.meets(&full_id(id), want) {
                    return false;
                }
            }
        }
        if let Some(look) = v.get("looking_at") {
            match self.adv_looking_at(e) {
                Some(seen) => {
                    if !self.p_entity(look, Some(Who::E(seen)), Some(self.e_pos(e))) || !self.player_sees(e, seen) {
                        return false;
                    }
                }
                None => return false,
            }
        }
        if let Some(inp) = v.get("input") {
            let k = prog.keys;
            let bits = [
                ("forward", 1),
                ("backward", 2),
                ("left", 4),
                ("right", 8),
                ("jump", 16),
                ("sneak", 32),
                ("sprint", 64),
            ];
            for (name, bit) in bits {
                if let Some(b) = opt_bool(inp, name)
                    && b != (k & bit != 0)
                {
                    return false;
                }
            }
        }
        true
    }

    /// Entity targeted by the gaze of player `by` at 100 blocks (`looking_at`): nearest entry
    /// of the eye segment in a box (no margin; a box that already contains the eyes
    /// is not hit), the player themselves and spectators excluded.
    pub(crate) fn adv_looking_at(&self, by: E) -> Option<E> {
        let (pos, [yaw, pitch]) = (self.e_pos(by), self.ent_rot(by));
        let from = [pos[0], pos[1] + self.ent_eye_height(by), pos[2]];
        let d = rc_physics::view_vector(pitch, yaw);
        let to = [from[0] + d[0] * 100.0, from[1] + d[1] * 100.0, from[2] + d[2] * 100.0];
        let mut best: Option<(f64, E)> = None;
        let here = |c: &&crate::lan::ctx::PlayerCtx| c.client_world == self.dim.name;
        let others = self.other_players().filter(here).map(|c| E::OtherPlayer(c.player_id));
        for e in self.all_ents().into_iter().chain(others) {
            let spectator = match e {
                E::Player => self.game_mode == 3,
                E::OtherPlayer(id) => self.other_player(id).is_some_and(|c| c.game_mode == 3),
                _ => false,
            };
            if e == by || spectator {
                continue;
            }
            if let Some((t, _)) = crate::projectiles::physics::aabb_clip(&self.e_bbox(e), from, to)
                && best.is_none_or(|(bt, _)| t < bt)
            {
                best = Some((t, e));
            }
        }
        best.map(|(_, e)| e)
    }

    /// Line of sight of player `by` to `e`: from their eyes to the target's eyes (column of their feet),
    /// "collision" blocks, fluids ignored; beyond 128 blocks, false.
    fn player_sees(&self, by: E, e: E) -> bool {
        let pos = self.e_pos(by);
        let from = [pos[0], pos[1] + self.ent_eye_height(by), pos[2]];
        let p = self.e_pos(e);
        let to = [p[0], p[1] + self.ent_eye_height(e), p[2]];
        let d2: f64 = (0..3).map(|k| (to[k] - from[k]) * (to[k] - from[k])).sum();
        d2.sqrt() <= 128.0 && !self.clip_blocks(from, to)
    }

    // ---- Damage -----------------------------------------------------------------------------

    /// Damage source predicate.
    pub(crate) fn p_damage_source(&self, p: &Value, d: &Dmg<'_>, origin: Option<[f64; 3]>) -> bool {
        if let Some(Value::Array(tags)) = p.get("tags") {
            for t in tags {
                let id = t["id"].as_str().unwrap_or("");
                let expected = flag(&t["expected"]).unwrap_or(true);
                let has = match id.strip_prefix('#') {
                    Some(tag) => self.p_tag("minecraft:damage_type", tag, &d.ty),
                    None => id_eq(id, &d.ty),
                };
                if has != expected {
                    return false;
                }
            }
        }
        if let Some(de) = p.get("direct_entity")
            && !self.p_entity(de, d.direct, origin)
        {
            return false;
        }
        if let Some(se) = p.get("source_entity")
            && !self.p_entity(se, d.source, origin)
        {
            return false;
        }
        if let Some(b) = opt_bool(p, "is_direct") {
            let direct = match (d.source, d.direct) {
                (Some(a), Some(b)) => self.w_same(a, b),
                (None, None) => true,
                _ => false,
            };
            if b != direct {
                return false;
            }
        }
        true
    }

    fn w_id(&self, w: Who<'_>) -> i32 {
        match w {
            Who::E(e) => self.ent_id(e),
            Who::Mob(m) => m.id,
            Who::Proj(p) => p.id,
            Who::Cloud(c) => c.id,
        }
    }

    fn w_same(&self, a: Who<'_>, b: Who<'_>) -> bool {
        self.w_id(a) == self.w_id(b)
    }

    // ---- Contextual conditions -----------------------------------------------------------

    /// "Contextual" condition of a criterion: object = entity predicate (wrapped in
    /// `entity_properties` on "this"), list = loot conditions all true.
    pub(crate) fn p_context(&self, v: &Value, ctx: &Ctx<'_>) -> bool {
        match v {
            Value::Null => true,
            Value::Array(list) => list.iter().all(|c| self.p_condition(c, ctx)),
            Value::Object(o) if !o.contains_key("type") && !o.contains_key("condition") => {
                ctx.this_known_by.map_or_else(|| self.p_entity(v, ctx.this, ctx.origin), |known| known(v))
            }
            o => self.p_condition(o, ctx),
        }
    }

    /// Loot condition in a context.
    pub(crate) fn p_condition(&self, v: &Value, ctx: &Ctx<'_>) -> bool {
        if let Value::String(id) = v {
            return match self.life.pack.enter("predicate", &full_id(id)) {
                Some(p) => self.p_condition(&p, ctx),
                None => false,
            };
        }
        if let Value::Array(a) = v {
            return a.iter().all(|c| self.p_condition(c, ctx));
        }
        if !ctx.answers_about_this.is_empty()
            && let Some(answer) = ctx.answer_about_this(v)
        {
            return answer;
        }
        let ty = v.get("type").or_else(|| v.get("condition")).and_then(Value::as_str).unwrap_or("");
        let target = |name: Option<&str>| ctx.target_of(name.unwrap_or("this"));
        let pack = &self.life.pack;
        match full_id(ty).as_ref() {
            "minecraft:inverted" => !self.p_condition(&v["term"], ctx),
            "minecraft:any_of" => !pack.every_holder("predicate", &v["terms"], &mut |c| !self.p_condition(c, ctx)),
            "minecraft:all_of" => pack.every_holder("predicate", &v["terms"], &mut |c| self.p_condition(c, ctx)),
            "minecraft:reference" => {
                let id = full_id(v["name"].as_str().unwrap_or(""));
                self.life.pack.enter("predicate", &id).is_some_and(|p| self.p_condition(&p, ctx))
            }
            "minecraft:entity_properties" => {
                let who = target(v["entity"].as_str());
                match (v.get("predicate"), ctx.this_known_by) {
                    (Some(p), Some(known)) if v["entity"].as_str().unwrap_or("this") == "this" => known(p),
                    (Some(p), _) => ctx.origin.is_some() && self.p_entity(p, who, ctx.origin),
                    (None, _) => true,
                }
            }
            "minecraft:location_check" => {
                let Some(o) = ctx.origin else { return false };
                // W8c: offsets at the condition's first level (`offsetX/Y/Z`).
                let off = |k: &str| whole(&v[k]).unwrap_or(0) as f64;
                match v.get("predicate") {
                    Some(p) => {
                        self.p_entity_location(p, [o[0] + off("offsetX"), o[1] + off("offsetY"), o[2] + off("offsetZ")])
                    }
                    None => true,
                }
            }
            "minecraft:killed_by_player" => ctx.attacking_player.is_some(),
            "minecraft:damage_source_properties" => match (&ctx.damage, ctx.origin) {
                (Some(d), Some(o)) => v.get("predicate").is_none_or(|p| self.p_damage_source(p, d, Some(o))),
                _ => false,
            },
            "minecraft:match_tool" => match ctx.tool {
                Some(t) => v.get("predicate").is_none_or(|p| self.p_item(p, t)),
                None => false,
            },
            "minecraft:match_block" => match ctx.block {
                Some(s) => {
                    let blocks = v.get("block").or_else(|| v.get("blocks"));
                    self.p_block_state(blocks, v.get("properties").or_else(|| v.get("state")), s)
                }
                None => false,
            },
            "minecraft:entity_scores" => {
                let Some(w) = target(v["entity"].as_str()) else { return false };
                let holder = self.w_score_name(w);
                let Some(Value::Object(scores)) = v.get("scores") else { return true };
                scores.iter().all(|(obj, range)| {
                    self.cmd.scores.objective(obj).is_some()
                        && self.cmd.scores.get(&holder, obj).is_some_and(|s| self.p_int_range(range, s, ctx))
                })
            }
            "minecraft:weather_check" => self.p_weather(v),
            "minecraft:environment_attribute_check" => {
                v["attribute"].as_str().is_some_and(|key| self.env_attribute_is(key, &v["value"], ctx.origin))
            }
            "minecraft:time_check" => {
                let clock = v["clock"].as_str().unwrap_or("minecraft:overworld");
                let mut t = self.clocks.iter().find(|c| id_eq(clock, &c.0)).map_or(self.time, |c| c.1);
                if let Some(p) = whole(&v["period"])
                    && p != 0
                {
                    t %= p;
                }
                self.p_int_range(&v["value"], t as i32, ctx)
            }
            "minecraft:survives_explosion" => ctx.explosion.is_none_or(|r| self.local_rand().next_float() <= 1.0 / r),
            "minecraft:enchantment_active_check" => ctx.enchantment_active.is_some_and(|a| opt_bool(v, "active") == Some(a)),
            // Chance, value and bounds are number providers: the loot engine's evaluator.
            "minecraft:random_chance" => self.with_loot(ctx, |loot, lctx, rng| {
                let chance = loot.float(&v["chance"], lctx, rng);
                rng.next_float() < chance
            }),
            "minecraft:int_value_check" => {
                self.with_loot(ctx, |loot, lctx, rng| loot.int_test(&v["test"], &v["value"], lctx, rng))
            }
            "minecraft:float_value_check" => {
                self.with_loot(ctx, |loot, lctx, rng| loot.float_test(&v["test"], &v["value"], lctx, rng))
            }
            // Chances by the level of an enchantment (the tool's, the attacker's).
            "minecraft:table_bonus" | "minecraft:random_chance_with_enchanted_bonus" => {
                self.with_loot(ctx, |loot, lctx, rng| loot.cond(v, lctx, rng))
            }
            _ => false,
        }
    }

    /// Runs `f` with the loot engine's evaluator, `ctx` lent as its world and the draws taken on the
    /// local source.
    fn with_loot<T>(
        &self,
        ctx: &Ctx<'_>,
        f: impl FnOnce(&crate::loot::Loot<'_>, &crate::loot::Ctx<'_>, &mut LocalRand) -> T,
    ) -> T {
        let block_tag = |tag: &str, name: &str| self.block_name_tagged(tag, name);
        let loot = crate::loot::Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &block_tag };
        let view = LootView { sv: self, ctx: ctx.clone(), all: true, entities: true };
        let lctx = crate::loot::Ctx { tool: ctx.tool, world: Some(&view), ..Default::default() };
        f(&loot, &lctx, &mut self.local_rand())
    }

    fn local_rand(&self) -> LocalRand {
        LocalRand {
            #[cfg(test)]
            level: self.life.rng.level(),
        }
    }

    /// `weather_check`: the rain and the thunder the world shows (their levels, which take a few
    /// seconds to follow the forecast), never in a dimension without weather.
    pub(crate) fn p_weather(&self, v: &Value) -> bool {
        opt_bool(v, "raining").is_none_or(|b| b == self.bs_raining())
            && opt_bool(v, "thundering")
                .is_none_or(|b| b == (self.can_have_weather() && self.life.weather.thunder_eff() > 0.9))
    }

    /// The conditions of predicate `v` that read `this` (entity properties and scores, value
    /// checks), each answered in the world the server works in: for a command source whose
    /// entity lives in another world, worked out where that entity lives before the rest of the
    /// predicate is read in the source's world (the location parts of the entity properties and
    /// the location checks excepted: [`LocationsInSourceWorld`]). Answering them all up front
    /// changes nothing a player or a server sees: they draw on no world random (`random_chance`
    /// keeps its own).
    pub(crate) fn answers_about_this(&self, v: &Value, ctx: &Ctx<'_>) -> Vec<AnswerAboutThis> {
        let mut out = Vec::new();
        self.collect_answers_about_this(v, ctx, &mut out);
        out
    }

    fn collect_answers_about_this(&self, v: &Value, ctx: &Ctx<'_>, out: &mut Vec<AnswerAboutThis>) {
        let pack = &self.life.pack;
        let named = |id: &str| pack.enter("predicate", &full_id(id));
        let mut walk = |c: &Value| self.collect_answers_about_this(c, ctx, out);
        match v {
            Value::String(id) => named(id).iter().for_each(|p| walk(p)),
            Value::Array(terms) => terms.iter().for_each(walk),
            _ => {
                let ty = v.get("type").or_else(|| v.get("condition")).and_then(Value::as_str).unwrap_or("");
                match full_id(ty).as_ref() {
                    "minecraft:inverted" => walk(&v["term"]),
                    "minecraft:any_of" | "minecraft:all_of" => {
                        pack.every_holder("predicate", &v["terms"], &mut |c| {
                            walk(c);
                            true
                        });
                    }
                    "minecraft:reference" => named(v["name"].as_str().unwrap_or("")).iter().for_each(|p| walk(p)),
                    "minecraft:entity_properties"
                    | "minecraft:entity_scores"
                    | "minecraft:int_value_check"
                    | "minecraft:float_value_check" => {
                        out.push(AnswerAboutThis { condition: condition_address(v), answer: self.p_condition(v, ctx) });
                    }
                    _ => {}
                }
            }
        }
    }

    /// W8c: world lent to the loot tables: full evaluator of the draw-free loot conditions
    /// (location, entity properties, damage source…) and the data the draws read.
    pub(crate) fn loot_world<'s>(&'s self, ctx: Ctx<'s>) -> LootView<'s> {
        LootView { sv: self, ctx, all: false, entities: false }
    }

    /// [`Self::loot_world`] for a draw that describes no entity, damage nor place itself (a block's,
    /// a chest's, a command's): the world answers every condition about them.
    pub(crate) fn loot_world_with_entities<'s>(&'s self, ctx: Ctx<'s>) -> LootView<'s> {
        LootView { entities: true, ..self.loot_world(ctx) }
    }

    /// Block `name` in the block tag `tag` (the loot engine's `block_tag`).
    pub(crate) fn block_name_tagged(&self, tag: &str, name: &str) -> bool {
        let b = self.data.blocks.iter().position(|x| x.name == name).map_or(u32::MAX, |i| i as u32);
        self.block_tags.get(tag.trim_start_matches('#')).is_some_and(|v| v.binary_search(&b).is_ok())
    }

    /// Score holder name of an entity: the player's name, otherwise its UUID as text.
    pub(super) fn w_score_name(&self, w: Who<'_>) -> String {
        match w {
            Who::E(e) => self.ent_score_name(e),
            Who::Mob(m) => crate::nbtio::uuid_text(m.uuid),
            Who::Proj(p) => crate::nbtio::uuid_text(p.uuid),
            Who::Cloud(c) => crate::nbtio::uuid_text(c.uuid),
        }
    }

    /// Team of an entity ([`Server::ent_team`]): found by UUID, nothing formatted (asked for every
    /// entity a selector walks).
    fn w_team(&self, w: Who<'_>) -> Option<&crate::commands::scores::Team> {
        match w {
            Who::E(e) => self.ent_team(e),
            Who::Mob(m) => self.team_of_mob(m),
            Who::Proj(p) => self.cmd.scores.team_of_uuid(p.uuid),
            Who::Cloud(c) => self.cmd.scores.team_of_uuid(c.uuid),
        }
    }

    /// Displayed name of a mob or a projectile, held outside the lists.
    pub(super) fn w_display(&self, w: Who<'_>) -> rc_text::Component {
        let ty = self.w_type(w);
        let name = self.w_custom_name(w).as_ref().and_then(rc_text::from_nbt);
        let name = name.unwrap_or_else(|| match w {
            Who::E(e) if !e.is_player() => self.ent_name(e),
            Who::Mob(m) => {
                crate::commands::ents::villager_name(m).unwrap_or_else(|| crate::commands::ents::type_name(&ty))
            }
            _ => crate::commands::ents::type_name(&ty),
        });
        let uuid = match w {
            Who::E(e) => self.ent_uuid(e),
            Who::Mob(m) => m.uuid,
            Who::Proj(p) => p.uuid,
            Who::Cloud(c) => c.uuid,
        };
        Self::named_display(name, self.w_score_name(w), self.w_team(w), (ty.into_owned(), uuid))
    }

    /// Custom name of an entity (`None`: unnamed; the player never carries one).
    fn w_custom_name(&self, w: Who<'_>) -> Option<Nbt> {
        match w {
            Who::E(E::Player) => None,
            Who::Mob(m) => m.custom_name.clone(),
            Who::E(E::Mob(i)) => self.mobs.mob_ref_any(i).and_then(|m| m.custom_name.clone()),
            _ => self.w_nbt(w).get("CustomName").cloned(),
        }
    }

    /// Components an entity carries, registry order.
    fn w_components(&self, w: Who<'_>) -> Vec<(String, Nbt)> {
        let types = self.life.items.data.registry("minecraft:data_component_type");
        types
            .map_or(&[][..], |r| &r.entries[..])
            .iter()
            // The others are asked for nothing (`w_component`).
            .filter(|k| k.contains('/') || ENTITY_COMPONENTS.contains(&k.as_str()))
            .filter_map(|k| Some((k.clone(), self.w_component(w, k)?)))
            .collect()
    }

    /// Integer test: the value `x` must equal, or `{min, max}`; numbers read in place, any other
    /// provider by the loot engine.
    fn p_int_range(&self, r: &Value, x: i32, ctx: &Ctx<'_>) -> bool {
        match r {
            Value::Null => true,
            Value::Number(_) | Value::Bool(_) => ints(Some(r), i64::from(x)),
            Value::Object(o) if o.values().all(Value::is_number) => ints(Some(r), i64::from(x)),
            _ => self.with_loot(ctx, |loot, lctx, rng| loot.int_test(r, &Value::from(x), lctx, rng)),
        }
    }
}

/// Chunks of the structure starts named by one entry of a chunk's `References` (each long packs
/// the start chunk's x in its low half, z in its high half), read in place.
pub(crate) fn referenced_start_chunks(starts: &Nbt) -> impl Iterator<Item = (i32, i32)> + '_ {
    let (array, list): (&[i64], &[Nbt]) = match starts {
        Nbt::LongArray(l) => (l, &[]),
        Nbt::List(l) => (&[], l),
        _ => (&[], &[]),
    };
    array.iter().copied().chain(list.iter().filter_map(Nbt::as_i64)).map(|l| ((l & 0xFFFF_FFFF) as i32, (l >> 32) as i32))
}

/// A structure box (lowest x, y, z then highest x, y, z, inclusive) holds `p`.
pub(crate) fn box_holds(bb: &[i32], p: [i32; 3]) -> bool {
    bb.len() == 6
        && (bb[0]..=bb[3]).contains(&p[0])
        && (bb[1]..=bb[4]).contains(&p[1])
        && (bb[2]..=bb[5]).contains(&p[2])
}

/// A structure piece's box (`BB`) holds `p`.
pub(crate) fn piece_box_holds(piece: &Nbt, p: [i32; 3]) -> bool {
    matches!(piece.get("BB"), Some(Nbt::IntArray(bb)) if box_holds(bb, p))
}

/// Value of a state property: exact, or range `{min, max}` (integers compared as numbers).
fn prop_match(want: &Value, have: &str) -> bool {
    match want {
        Value::String(s) => s == have,
        Value::Bool(b) => b.to_string() == have,
        Value::Number(n) => n.as_i64().map(|i| i.to_string()).as_deref() == Some(have),
        Value::Object(r) => {
            let cmp = |x: &Value| -> Option<std::cmp::Ordering> {
                let s = x.as_str().map(str::to_owned).or_else(|| x.as_i64().map(|i| i.to_string()))?;
                match (have.parse::<i64>(), s.parse::<i64>()) {
                    (Ok(a), Ok(b)) => Some(a.cmp(&b)),
                    _ => Some(have.cmp(s.as_str())),
                }
            };
            r.get("min").is_none_or(|m| cmp(m).is_some_and(|o| o != std::cmp::Ordering::Less))
                && r.get("max").is_none_or(|m| cmp(m).is_some_and(|o| o != std::cmp::Ordering::Greater))
        }
        _ => false,
    }
}

/// Distance: deltas in single-precision floats, like the game.
pub fn p_distance(v: &Value, a: [f64; 3], b: [f64; 3]) -> bool {
    let xd = (a[0] - b[0]) as f32;
    let yd = (a[1] - b[1]) as f32;
    let zd = (a[2] - b[2]) as f32;
    doubles(v.get("x"), f64::from(xd.abs()))
        && doubles(v.get("y"), f64::from(yd.abs()))
        && doubles(v.get("z"), f64::from(zd.abs()))
        && doubles_sqr(v.get("horizontal"), f64::from(xd * xd + zd * zd))
        && doubles_sqr(v.get("absolute"), f64::from(xd * xd + yd * yd + zd * zd))
}

/// Inventory menu slot index for an inventory index (0–8 hotbar, 9–35 main inventory,
/// 36–39 feet→head, 40 offhand, 41 body, 42 saddle: the last two are after the menu's slots).
pub fn inv_to_menu(i: usize) -> usize {
    match i {
        0..=8 => 36 + i,
        9..=35 => i,
        36 => 8,
        37 => 7,
        38 => 6,
        39 => 5,
        40 => 45,
        41 => crate::player::BODY_SLOT,
        42 => crate::player::SADDLE_SLOT,
        _ => usize::MAX,
    }
}

#[cfg(test)]
#[path = "tests_pred.rs"]
mod tests;
