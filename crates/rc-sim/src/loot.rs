//! Loot tables, conditions and number providers (`server-gameplay.md` § 5), read from the
//! jar's base pack. Order of random draws kept (conditions evaluated when entries
//! are expanded, then functions in order), to follow the game on the same
//! generator.

use std::cell::RefCell;

use rc_proto::nbt::Nbt;
use serde_json::Value;

use crate::commands::text::jf;
use crate::datapack::DataPack;
use crate::items::Items;
use crate::player::Stack;
use crate::progress::pred::{flag, num, whole};
use crate::randsrc::Rand;

/// Candidate of a draw: entry, weight, the part of the entry it stands for, and the modifiers
/// of the composite entries above it (outermost first; none in the base pack, no allocation).
struct Cand<'v> {
    e: &'v Value,
    w: i32,
    pick: Pick,
    mods: Option<Box<[&'v Value]>>,
}

/// Candidates of one roll. Most rolls have a single one: it is kept inline, so the roll does not
/// allocate; the others go to a list kept from one roll to the next.
#[derive(Default)]
struct Candidates<'v> {
    first: Option<Cand<'v>>,
    more: Vec<Cand<'v>>,
}

impl<'v> Candidates<'v> {
    fn clear(&mut self) {
        self.first = None;
        self.more.clear();
    }

    fn push(&mut self, c: Cand<'v>) {
        // The old context kept every candidate in the list (`RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0`).
        if self.first.is_none() && loot_context_borrowed() {
            self.first = Some(c);
        } else {
            self.more.push(c);
        }
    }

    /// In the order they were pushed.
    fn iter(&self) -> impl Iterator<Item = &Cand<'v>> {
        self.first.iter().chain(&self.more)
    }

    fn len(&self) -> usize {
        usize::from(self.first.is_some()) + self.more.len()
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Part of an entry a candidate stands for: all of it, one item of an expanded tag (registry
/// id), or one table of an expanded nested set.
#[derive(Clone, Copy)]
enum Pick {
    All,
    Item(i32),
    Table(u32),
}

/// Table of a nested set: one of the pack (shared, so its identity is the registry's) or written
/// inline.
enum Table<'v> {
    Pack(std::sync::Arc<Value>),
    Inline(&'v Value),
}

impl Table<'_> {
    fn value(&self) -> &Value {
        match self {
            Table::Pack(t) => t,
            Table::Inline(t) => t,
        }
    }
}

/// Receiver of the stacks a table produces, one at a time, with the draw's generator.
pub(crate) type Sink<'a> = dyn FnMut(Stack, &mut dyn Rand) + 'a;

/// Furnace smelting of a stack (`furnace_smelt`).
type SmeltFn<'a> = dyn Fn(&Stack) -> Option<Stack> + 'a;

/// Score holder read by a `score` provider: a fixed name, or the entity of a context target.
pub enum ScoreHolder<'a> {
    Name(&'a str),
    Target(&'a str),
}

/// World lent to a draw: the draw-free conditions the context cannot evaluate itself, then what
/// only the server holds (scores, command storage, the context's entities and their slots).
/// An absent service answers `None`, like a missing context parameter.
pub trait LootWorld {
    /// Draw-free condition.
    fn condition(&self, v: &Value) -> bool;
    /// The world knows the whole context: no shape is evaluated from the context's own fields.
    fn knows_all(&self) -> bool {
        false
    }
    /// The world knows the entities, the damage and the place of the context, which the draw's own
    /// fields leave out: it answers every condition about them, even one that tests nothing (an
    /// entity that is not there fails it, and the fields cannot tell).
    fn knows_entities(&self) -> bool {
        false
    }
    /// The item predicate `p` against a stack or an empty slot (`None`: this world does not test items).
    fn item_test(&self, _p: &Value, _s: Option<&Stack>) -> Option<bool> {
        None
    }
    /// Level of enchantment `ench` the attacker of the context wears: the highest among the slots
    /// the enchantment works in, 0 without a living attacker.
    fn attacker_level(&self, _ench: &str) -> i32 {
        0
    }
    /// Score of a holder in an objective (`None`: no holder, objective or score).
    fn score(&self, _holder: ScoreHolder<'_>, _objective: &str) -> Option<i32> {
        None
    }
    /// Command storage `id`.
    fn storage(&self, _id: &str) -> Option<&Nbt> {
        None
    }
    /// Entity of a context target (`this`, `attacker`…) as the comparisons read it.
    fn entity_nbt(&self, _target: &str) -> Option<Nbt> {
        None
    }
    /// Custom name of the entity of a target (`Some(None)`: entity without a name).
    fn entity_name(&self, _target: &str) -> Option<Option<Nbt>> {
        None
    }
    /// Resolved profile of the target when it is a player.
    fn entity_profile(&self, _target: &str) -> Option<Nbt> {
        None
    }
    /// Text component with its contents (selector, score, NBT) resolved for the entity of a
    /// target (`None`: no such entity, or contents that cannot be resolved).
    fn resolve_text(&self, _target: &str, _text: &Nbt) -> Option<Nbt> {
        None
    }
    /// Number or angle environment attribute `key` at the place of the context.
    fn env_float(&self, _key: &str) -> Option<f32> {
        None
    }
    /// Components carried by the entity of a target (custom name, variants), registry order.
    fn entity_components(&self, _target: &str) -> Option<Vec<(String, Nbt)>> {
        None
    }
    /// Slots of an entity of a context target in a slot range (`container.*`…), in order.
    fn slots(&self, _target: &str, _range: &str) -> Option<Vec<Option<Stack>>> {
        None
    }
}

/// `RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT` (default 1; `0`: the old context, where the block's properties
/// are copied as owned strings, its block entity cloned, the table looked up twice by name and
/// the engine's inputs gathered in temporary lists), read once.
pub(crate) fn loot_context_borrowed() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT")
}

/// Properties of the block of a draw.
pub enum BlockProps {
    /// Those of a block state, read from the version data when a condition or a function asks
    /// for them: nothing is copied for the draw.
    State(u32),
    /// Written out by the caller (a block named without a state, or the old context).
    Listed(Vec<(String, String)>),
}

impl BlockProps {
    /// No property (a block named without a state; no allocation).
    pub const NONE: BlockProps = BlockProps::Listed(Vec::new());

    /// Properties of `state` for a draw: lent by state, or copied up front with
    /// `RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0`.
    pub fn of_state(data: &rc_data::VersionData, state: u32) -> BlockProps {
        if loot_context_borrowed() {
            BlockProps::State(state)
        } else {
            BlockProps::Listed(data.state_properties(state).map(|(k, v)| (k.to_owned(), v.to_owned())).collect())
        }
    }
}

impl From<Vec<(String, String)>> for BlockProps {
    fn from(list: Vec<(String, String)>) -> BlockProps {
        BlockProps::Listed(list)
    }
}

/// Tables being run in a draw, innermost last (identity of their data): one already running is
/// not entered again. Nesting is shallow, so the first levels are kept inline and a draw does not
/// allocate for them.
#[derive(Default)]
pub struct RunningTables {
    inline: [usize; 4],
    inline_len: usize,
    deeper: Vec<usize>,
}

impl RunningTables {
    fn contains(&self, table: usize) -> bool {
        self.inline[..self.inline_len].contains(&table) || self.deeper.contains(&table)
    }

    fn push(&mut self, table: usize) {
        // The old context kept every level in the list (`RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0`).
        if self.inline_len < self.inline.len() && loot_context_borrowed() {
            self.inline[self.inline_len] = table;
            self.inline_len += 1;
        } else {
            self.deeper.push(table);
        }
    }

    fn pop(&mut self) {
        // Inline levels are always the outer ones: the list holds the innermost.
        if self.deeper.pop().is_none() {
            self.inline_len = self.inline_len.saturating_sub(1);
        }
    }
}

/// Draw parameters.
#[derive(Default)]
pub struct Ctx<'a> {
    /// Block the draw is about: its id and its properties.
    pub block: Option<(&'a str, BlockProps)>,
    /// Tool (present, possibly empty, when a player breaks).
    pub tool: Option<Option<&'a Stack>>,
    /// Radius of the explosion the loot comes from (`survives_explosion`, `explosion_decay`).
    pub explosion: Option<f32>,
    /// Block entity of the block, lent to the draw.
    pub block_entity: Option<&'a Nbt>,
    pub luck: f32,
    /// Mob loot: killed by a player, the killed entity on fire, a baby.
    pub killed_by_player: bool,
    pub on_fire: bool,
    pub baby: bool,

    pub damage_type: Option<String>,
    /// Sheep: color (name) and sheared.
    pub sheep: Option<(String, bool)>,
    /// Known components of the killed entity (`minecraft:mooshroom/variant` → `red`…).
    pub comps: Vec<(String, String)>,
    /// Size of a slime (predicate `type_specific/cube_mob`).
    pub cube_size: Option<i32>,
    /// Raid raider: in a raid, captain (predicate `type_specific/raider`).
    pub raider: Option<(bool, bool)>,
    /// Source entity of the damage: type, known components (`damage_source_properties`).
    pub source_entity: Option<(String, Vec<(String, String)>)>,
    /// Fishing bobber in open water (predicate `type_specific/fishing_hook`).
    pub open_water: Option<bool>,
    /// Biome of the origin (`location_check` on `biomes`).
    pub biome: Option<String>,
    /// Type of the `this` entity (predicate `entity_type`, e.g. charged creeper heads).
    pub this_type: Option<String>,
    /// Author of the damage (`attacker`): entity type and type tags that contain it.
    pub attacker: Option<(String, Vec<String>)>,
    /// World lent to the draw: draw-free conditions this context does not know (offset
    /// location, direct attacker and its equipment, source tags…), scores, storage, entities.
    pub world: Option<&'a dyn LootWorld>,
    /// Tables being run: one already running is not entered again.
    pub visited: RefCell<RunningTables>,
    /// Type of the direct entity of the damage when it is not alive (projectile).
    pub direct_type: Option<String>,
    /// Furnace smelting result of a stack (`furnace_smelt`).
    pub smelt: Option<&'a SmeltFn<'a>>,
}

pub struct Loot<'a> {
    pub pack: &'a DataPack,
    pub items: &'a Items,
    /// Block tags (sorted ids) and block names (for `match_block`).
    pub block_tag: &'a dyn Fn(&str, &str) -> bool,
}

/// Shapes the loot context evaluates itself (the rest goes to the world when it is lent):
/// source = type and components of the source entity; attacker = its type; killed entity =
/// flags, components, sheep, slime, raider, bobber, type; location = biomes only.
fn locally_known(ty: &str, v: &Value) -> bool {
    let p = &v["predicate"];
    let keys_in =
        |o: &Value, allowed: &[&str]| o.as_object().is_some_and(|o| o.keys().all(|k| allowed.contains(&k.as_str())));
    match ty {
        "damage_source_properties" => {
            keys_in(p, &["source_entity"])
                && keys_in(&p["source_entity"], &["minecraft:entity_type", "minecraft:components"])
        }
        "entity_properties" => match v["entity"].as_str().unwrap_or("this") {
            "attacker" => keys_in(p, &["minecraft:entity_type"]),
            "this" => keys_in(
                p,
                &[
                    "minecraft:flags",
                    "minecraft:components",
                    "minecraft:type_specific/sheep",
                    "minecraft:type_specific/cube_mob",
                    "minecraft:type_specific/raider",
                    "minecraft:type_specific/fishing_hook",
                    "minecraft:entity_type",
                ],
            ),
            _ => false,
        },
        "location_check" => {
            keys_in(p, &["biomes"])
                && v.get("offsetX").is_none()
                && v.get("offsetY").is_none()
                && v.get("offsetZ").is_none()
        }
        _ => false,
    }
}

/// W8c: direct entity of a damage type carried by an entity: the author itself (melee
/// hit, thorns, guardian wave), the projectile of the type (`Some(type)`), or unknown.
pub fn direct_of(ty: &str) -> Option<Option<&'static str>> {
    Some(match ty {
        "minecraft:player_attack"
        | "minecraft:mob_attack"
        | "minecraft:mob_attack_no_aggro"
        | "minecraft:sting"
        | "minecraft:mace_smash"
        | "minecraft:spear"
        | "minecraft:thorns"
        | "minecraft:sonic_boom" => None,
        "minecraft:fireball" => Some("minecraft:fireball"),
        "minecraft:arrow" => Some("minecraft:arrow"),
        "minecraft:trident" => Some("minecraft:trident"),
        "minecraft:wither_skull" => Some("minecraft:wither_skull"),
        "minecraft:wind_charge" => Some("minecraft:wind_charge"),
        "minecraft:fireworks" => Some("minecraft:firework_rocket"),
        "minecraft:spit" => Some("minecraft:llama_spit"),
        _ => return None,
    })
}

/// Stack thrown by `discard` (the game's single empty stack).
const DISCARDED: &str = "minecraft:air";

/// Value of a provider, or the text of the arithmetic error the game raises computing it.
pub(crate) type Arith<T> = Result<T, String>;

/// Error texts of the game's checked integer arithmetic (Java standard library).
const OVERFLOW: &str = "integer overflow";
const BY_ZERO: &str = "/ by zero";

/// 64-bit value brought back to 32 bits, refused if it does not fit.
fn long_to_int(v: i64) -> Arith<i32> {
    i32::try_from(v).map_err(|_| format!("Value {v} can't be safely converted to int"))
}

/// Float truncated to an integer: refused if it is not finite or does not fit.
fn float_to_int(f: f32) -> Arith<i32> {
    if !f.is_finite() {
        return Err(format!("Value {} can't be safely converted to int", jf(f)));
    }
    long_to_int(f as i64)
}

/// Checked integer power, step for step like the game's: negative exponent refused, square
/// and final product checked, the partial products of the odd bits not checked.
fn pow_exact(mut x: i32, mut n: i32) -> Arith<i32> {
    if n < 0 {
        return Err("negative exponent".to_owned());
    }
    if n == 0 {
        return Ok(1);
    }
    if x == 0 || x == 1 {
        return Ok(x);
    }
    if x == -1 {
        return Ok(if n & 1 == 0 { 1 } else { -1 });
    }
    let mut p = 1i32;
    while n > 1 {
        if n & 1 != 0 {
            p = p.wrapping_mul(x);
        }
        x = x.checked_mul(x).ok_or_else(|| OVERFLOW.to_owned())?;
        n >>= 1;
    }
    p.checked_mul(x).ok_or_else(|| OVERFLOW.to_owned())
}

/// Minimum of two floats like the game's: NaN wins, -0 is below +0.
fn java_min(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else {
        a.min(b)
    }
}

/// Maximum of two floats like the game's: NaN wins, +0 is above -0.
fn java_max(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == b {
        if a.is_sign_negative() { b } else { a }
    } else {
        a.max(b)
    }
}

fn ench_name(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// Level of the enchantment `ench` the attacker of the context wears, asked of the world lent to
/// the draw (none without a world: nobody attacked).
fn attacker_level(ctx: &Ctx<'_>, ench: &Value) -> i32 {
    ctx.world.map_or(0, |w| w.attacker_level(ench_name(ench)))
}

/// Chance of a `table_bonus` at enchantment level `lvl`: the numbers of `chances` (other values
/// skipped), the last one beyond the list; `None` when there is none. Read in place.
fn table_bonus_chance(chances: &Value, lvl: i32) -> Option<f32> {
    let numbers = || chances.as_array().into_iter().flatten().filter_map(num);
    let count = numbers().count();
    numbers().nth((lvl as usize).min(count.saturating_sub(1))).map(|f| f as f32)
}

/// Old reading (`RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0`): the chances copied into a list first.
fn table_bonus_chance_listed(chances: &Value, lvl: i32) -> Option<f32> {
    let chances: Vec<f32> =
        chances.as_array().map(|a| a.iter().filter_map(num).map(|f| f as f32).collect()).unwrap_or_default();
    chances.get((lvl as usize).min(chances.len().saturating_sub(1))).copied()
}

/// Item predicate the loot engine judges alone: items by their full names, a count, and partial
/// predicates on enchantments by their full names.
fn ordinary_item_pred(p: &Value) -> bool {
    let full = |v: &Value| match v {
        Value::String(x) => x.contains(':'),
        Value::Array(a) => a.iter().all(|x| x.as_str().is_some_and(|x| x.contains(':'))),
        _ => false,
    };
    let enchantments = |v: &Value| full(v) && !v.as_str().is_some_and(|x| x.starts_with('#'));
    p.get("components").is_none()
        && p.get("items").is_none_or(full)
        && p.get("predicates").and_then(Value::as_object).is_none_or(|partial| {
            partial.iter().all(|(k, list)| {
                k == "minecraft:enchantments"
                    && list.as_array().is_some_and(|l| l.iter().all(|e| enchantments(&e["enchantments"])))
            })
        })
}

/// Enchantment ids an item predicate's `enchantments` field names (one id or a list), in order.
fn named_enchantments(v: &Value) -> impl Iterator<Item = &str> {
    let (one, list) = match v {
        Value::String(x) => (Some(x.as_str()), None),
        Value::Array(a) => (None, Some(a.iter().filter_map(Value::as_str))),
        _ => (None, None),
    };
    one.into_iter().chain(list.into_iter().flatten())
}

/// Numeric tag read as the game's boxed number, integer side: reals truncated and saturated
/// (NaN 0), a long cut to its low 32 bits; `None` if the tag is not numeric.
pub(crate) fn tag_int(n: &Nbt) -> Option<i32> {
    Some(match *n {
        Nbt::Byte(x) => x.into(),
        Nbt::Short(x) => x.into(),
        Nbt::Int(x) => x,
        Nbt::Long(x) => x as i32,
        Nbt::Float(x) => x as i32,
        Nbt::Double(x) => x as i32,
        _ => return None,
    })
}

/// Numeric tag read as the game's boxed number, float side (nearest float).
fn tag_float(n: &Nbt) -> Option<f32> {
    Some(match *n {
        Nbt::Byte(x) => x.into(),
        Nbt::Short(x) => x.into(),
        Nbt::Int(x) => x as f32,
        Nbt::Long(x) => x as f32,
        Nbt::Float(x) => x,
        Nbt::Double(x) => x as f32,
        _ => return None,
    })
}

impl Loot<'_> {
    fn tool_level(&self, ctx: &Ctx<'_>, ench: &str) -> i32 {
        match ctx.tool {
            Some(Some(t)) => self.items.enchantment(t, ench),
            _ => 0,
        }
    }

    /// Condition (inline form, reference to a named predicate, or list = all of them).
    pub fn cond(&self, v: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> bool {
        match v {
            Value::Null => true,
            Value::Array(a) => a.iter().all(|c| self.cond(c, ctx, rng)),
            Value::String(id) => match self.pack.enter("predicate", id) {
                Some(p) => self.cond(&p, ctx, rng),
                None => false,
            },
            Value::Object(o) => {
                let ty = o.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:");
                match ty {
                    "inverted" => !self.cond(&v["term"], ctx, rng),
                    "any_of" => !self.pack.every_holder("predicate", &v["terms"], &mut |c| !self.cond(c, ctx, rng)),
                    "all_of" => self.pack.every_holder("predicate", &v["terms"], &mut |c| self.cond(c, ctx, rng)),
                    "random_chance" => {
                        let p = self.float(&v["chance"], ctx, rng);
                        rng.next_float() < p
                    }
                    "survives_explosion" => match ctx.explosion {
                        Some(r) => rng.next_float() <= 1.0 / r,
                        None => true,
                    },
                    "table_bonus" => {
                        let lvl = self.tool_level(ctx, ench_name(&v["enchantment"]));
                        let chance = if loot_context_borrowed() {
                            table_bonus_chance(&v["chances"], lvl)
                        } else {
                            table_bonus_chance_listed(&v["chances"], lvl)
                        };
                        let Some(c) = chance else { return false };
                        rng.next_float() < c
                    }
                    // A world that knows the whole context answers for its tool, block and killer.
                    "match_tool" | "match_block" | "killed_by_player"
                        if let Some(w) = ctx.world
                            && w.knows_all() =>
                    {
                        w.condition(v)
                    }
                    "match_tool" => match ctx.tool {
                        Some(t) => self.item_pred(&v["predicate"], t, ctx),
                        None => false,
                    },
                    "match_block" => self.match_block(v, ctx),
                    "killed_by_player" => ctx.killed_by_player,
                    "random_chance_with_enchanted_bonus" => {
                        let lvl = attacker_level(ctx, &v["enchantment"]);
                        let c = if lvl > 0 {
                            crate::projectiles::ench::level_value(&v["enchanted_chance"], lvl)
                        } else {
                            num(&v["unenchanted_chance"]).unwrap_or(0.0) as f32
                        };
                        rng.next_float() < c
                    }
                    // F10: source entity of the damage (exact type, components).
                    // W8c: draw-free conditions entrusted to the world when it is lent.
                    // Value checks: the value then the bounds are providers (draws possible).
                    "int_value_check" => self.int_test(&v["test"], &v["value"], ctx, rng),
                    "float_value_check" => self.float_test(&v["test"], &v["value"], ctx, rng),
                    "damage_source_properties" | "entity_properties" | "location_check"
                        if let Some(w) = ctx.world
                            && (w.knows_all() || w.knows_entities() || !locally_known(ty, v)) =>
                    {
                        // Non-living direct entity (fireball…): its type tested here, the
                        // rest of the predicate by the world.
                        if ty == "damage_source_properties"
                            && let Some(dt) = &ctx.direct_type
                            && let Some(de) = v["predicate"].get("direct_entity")
                            && de.as_object().is_some_and(|o| o.keys().all(|k| k == "minecraft:entity_type"))
                        {
                            let ok = match &de["minecraft:entity_type"] {
                                Value::String(s) => s == dt,
                                Value::Array(a) => a.iter().any(|x| x.as_str() == Some(dt.as_str())),
                                _ => false,
                            };
                            let mut rest = v.clone();
                            if let Some(o) = rest["predicate"].as_object_mut() {
                                o.remove("direct_entity");
                            }
                            return ok && w.condition(&rest);
                        }
                        w.condition(v)
                    }
                    "damage_source_properties" => {
                        let p = &v["predicate"];
                        let only = p.as_object().is_some_and(|o| o.keys().all(|k| k == "source_entity"));
                        let e = &p["source_entity"];
                        let keys_ok = e.as_object().is_some_and(|o| {
                            o.keys().all(|k| k == "minecraft:entity_type" || k == "minecraft:components")
                        });
                        only && keys_ok
                            && ctx.source_entity.as_ref().is_some_and(|(ty, comps)| {
                                e["minecraft:entity_type"].as_str().is_none_or(|t| t == ty)
                                    && e["minecraft:components"].as_object().is_none_or(|o| {
                                        o.iter().all(|(k, want)| {
                                            comps.iter().any(|(ck, cv)| ck == k && want.as_str() == Some(cv.as_str()))
                                        })
                                    })
                            })
                    }
                    "entity_properties" if v["entity"].as_str() == Some("attacker") => {
                        // Author of the damage: only its type is known.
                        let p = &v["predicate"];
                        let only_type = p.as_object().is_some_and(|o| o.keys().all(|k| k == "minecraft:entity_type"));
                        only_type
                            && ctx.attacker.as_ref().is_some_and(|(name, tags)| match &p["minecraft:entity_type"] {
                                Value::String(t) => match t.strip_prefix('#') {
                                    Some(tag) => tags.iter().any(|x| x == tag),
                                    None => t == name,
                                },
                                Value::Array(a) => a.iter().any(|x| x.as_str() == Some(name.as_str())),
                                _ => true,
                            })
                    }
                    "entity_properties" => {
                        // Only the killed entity's flags are known (fire, baby).
                        let p = &v["predicate"];
                        let this = v["entity"].as_str() == Some("this");
                        let known = [
                            "minecraft:flags",
                            "minecraft:components",
                            "minecraft:type_specific/sheep",
                            "minecraft:type_specific/cube_mob",
                            "minecraft:type_specific/raider",
                            "minecraft:type_specific/fishing_hook",
                            "minecraft:entity_type",
                        ];
                        let only_known = p.as_object().is_some_and(|o| o.keys().all(|k| known.contains(&k.as_str())));
                        this && only_known && {
                            let fl = &p["minecraft:flags"];
                            let comps = &p["minecraft:components"];
                            let color_ok = comps["minecraft:sheep/color"]
                                .as_str()
                                .is_none_or(|c| ctx.sheep.as_ref().is_some_and(|s| s.0 == c));
                            let sheared_ok = p["minecraft:type_specific/sheep"]["sheared"]
                                .as_bool()
                                .is_none_or(|b| ctx.sheep.as_ref().is_some_and(|s| s.1 == b));
                            let comps_ok = comps.as_object().is_none_or(|o| {
                                o.iter().all(|(k, want)| {
                                    k == "minecraft:sheep/color"
                                        || ctx
                                            .comps
                                            .iter()
                                            .any(|(ck, cv)| ck == k && want.as_str() == Some(cv.as_str()))
                                })
                            });
                            let cube = &p["minecraft:type_specific/cube_mob"];
                            let cube_ok = cube.is_null() || ctx.cube_size.is_some_and(|s| int_bounds(&cube["size"], s));
                            let raider = &p["minecraft:type_specific/raider"];
                            // Absent fields = false (not "don't care"), like the game.
                            let raider_ok = raider.is_null()
                                || ctx.raider.is_some_and(|(has, cap)| {
                                    raider["has_raid"].as_bool().unwrap_or(false) == has
                                        && raider["is_captain"].as_bool().unwrap_or(false) == cap
                                });
                            // S8: fishing bobber (open water); without `in_open_water`, true
                            // for any entity.
                            let hook = &p["minecraft:type_specific/fishing_hook"];
                            let hook_ok = hook["in_open_water"].as_bool().is_none_or(|w| ctx.open_water == Some(w));
                            // Exact type or list (entity tags are not known here).
                            let ty_ok = match &p["minecraft:entity_type"] {
                                Value::Null => true,
                                Value::String(s) => ctx.this_type.as_deref() == Some(s.as_str()),
                                Value::Array(a) => {
                                    ctx.this_type.as_deref().is_some_and(|t| a.iter().any(|x| x.as_str() == Some(t)))
                                }
                                _ => false,
                            };
                            raider_ok
                                && ty_ok
                                && hook_ok
                                && fl["is_on_fire"].as_bool().is_none_or(|b| b == ctx.on_fire)
                                && fl["is_baby"].as_bool().is_none_or(|b| b == ctx.baby)
                                && color_ok
                                && sheared_ok
                                && comps_ok
                                && cube_ok
                        }
                    }
                    // S8: location limited to biomes (fishing loot).
                    "location_check" => {
                        let p = &v["predicate"];
                        let only_biomes = p.as_object().is_some_and(|o| o.keys().all(|k| k == "biomes"));
                        only_biomes
                            && ctx.biome.as_deref().is_some_and(|b| match &p["biomes"] {
                                Value::String(s) => s == b,
                                Value::Array(a) => a.iter().any(|x| x.as_str() == Some(b)),
                                _ => false,
                            })
                    }
                    // W8c: other draw-free conditions (weather, time, scores…): the world.
                    _ => ctx.world.is_some_and(|w| w.condition(v)),
                }
            }
            _ => false,
        }
    }

    /// Integer test `t` of a value check on the provider `value`: a provider the value must
    /// equal, or `{min, max}` bounds (providers). The value is read first, then each bound only
    /// when the previous one passed; bounds with neither `min` nor `max` pass without reading
    /// the value (no draw), like the game's.
    pub(crate) fn int_test(&self, t: &Value, value: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> bool {
        if t.is_object() && t.get("type").is_none() {
            let (min, max) = (t.get("min"), t.get("max"));
            if min.is_none() && max.is_none() {
                return true;
            }
            let x = self.int(value, ctx, rng);
            min.is_none_or(|m| x >= self.int(m, ctx, rng)) && max.is_none_or(|m| x <= self.int(m, ctx, rng))
        } else {
            let x = self.int(value, ctx, rng);
            self.int(t, ctx, rng) == x
        }
    }

    /// Float test of a value check (same shapes and order as [`Self::int_test`]).
    pub(crate) fn float_test(&self, t: &Value, value: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> bool {
        if t.is_object() && t.get("type").is_none() {
            let (min, max) = (t.get("min"), t.get("max"));
            if min.is_none() && max.is_none() {
                return true;
            }
            let x = self.float(value, ctx, rng);
            min.is_none_or(|m| x >= self.float(m, ctx, rng)) && max.is_none_or(|m| x <= self.float(m, ctx, rng))
        } else {
            let x = self.float(value, ctx, rng);
            self.float(t, ctx, rng) == x
        }
    }

    fn match_block(&self, v: &Value, ctx: &Ctx<'_>) -> bool {
        let Some((name, props)) = &ctx.block else { return false };
        let in_set = |b: &Value| match b {
            Value::String(s) => match s.strip_prefix('#') {
                Some(tag) => (self.block_tag)(tag, name),
                None => s == name,
            },
            Value::Array(a) => a.iter().any(|x| x.as_str() == Some(name)),
            _ => true,
        };
        if !v["blocks"].is_null() && !in_set(&v["blocks"]) {
            return false;
        }
        if let Some(state) = v["state"].as_object() {
            for (k, want) in state {
                let Some(have) = self.block_prop(props, k) else { return false };
                let ok = match want {
                    Value::String(s) => s == have,
                    Value::Object(r) => {
                        let num =
                            |x: &Value| x.as_str().map(str::to_owned).or_else(|| x.as_i64().map(|i| i.to_string()));
                        let h: i64 = have.parse().unwrap_or(i64::MIN);
                        r.get("min").and_then(num).is_none_or(|m| m.parse::<i64>().is_ok_and(|m| h >= m))
                            && r.get("max").and_then(num).is_none_or(|m| m.parse::<i64>().is_ok_and(|m| h <= m))
                    }
                    other => other.as_i64().map(|i| i.to_string()).as_deref() == Some(have),
                };
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    /// Value of property `key` of the draw's block.
    fn block_prop<'s>(&'s self, props: &'s BlockProps, key: &str) -> Option<&'s str> {
        match props {
            BlockProps::State(state) => {
                self.items.data.state_properties(*state).find(|(k, _)| *k == key).map(|(_, v)| v)
            }
            BlockProps::Listed(list) => list.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()),
        }
    }

    /// Every property of the draw's block, in the block's order.
    fn for_each_block_prop(&self, props: &BlockProps, mut f: impl FnMut(&str, &str)) {
        match props {
            BlockProps::State(state) => self.items.data.state_properties(*state).for_each(|(k, v)| f(k, v)),
            BlockProps::Listed(list) => list.iter().for_each(|(k, v)| f(k, v)),
        }
    }

    /// Item predicate, on a stack or an empty slot (read as air of count 0). What an ordinary table
    /// asks (full names, `count`, enchantments by name) is judged here, without an allocation; the
    /// rest by the world when it is lent.
    pub fn item_pred(&self, p: &Value, s: Option<&Stack>, ctx: &Ctx<'_>) -> bool {
        use crate::progress::pred::ints;
        if !ordinary_item_pred(p)
            && let Some(answer) = ctx.world.and_then(|w| w.item_test(p, s))
        {
            return answer;
        }
        let (item, count) = s.map_or(("minecraft:air", 0), |s| (s.id.as_str(), s.count));
        if let Some(items) = p.get("items") {
            let ok = match items {
                Value::String(x) => match x.strip_prefix('#') {
                    Some(tag) => self.items.has_tag(tag, item),
                    None => x == item,
                },
                Value::Array(a) => a.iter().any(|x| x.as_str() == Some(item)),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        if !ints(p.get("count"), i64::from(count)) {
            return false;
        }
        if let Some(list) = p.get("predicates").and_then(|x| x.get("minecraft:enchantments")).and_then(Value::as_array)
        {
            let Some(s) = s else { return false };
            for e in list {
                let hit = |id: &str| {
                    let lvl = self.items.enchantment(s, id);
                    lvl != 0 && ints(e.get("levels"), i64::from(lvl))
                };
                let ok = if loot_context_borrowed() {
                    named_enchantments(&e["enchantments"]).any(hit)
                } else {
                    // Old reading: the ids copied into a list first.
                    let ids: Vec<String> = named_enchantments(&e["enchantments"]).map(str::to_owned).collect();
                    ids.iter().any(|id| hit(id))
                };
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    /// Integer provider (`context_int_provider`): 0 if a computation overflows or makes no
    /// sense (division by zero, impossible conversion), like reading an integer.
    pub fn int(&self, v: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> i32 {
        self.int_checked(v, ctx, rng).unwrap_or(0)
    }

    /// Float provider (`context_float_provider`): 0 if the computation fails or is not
    /// finite, like reading a float.
    pub fn float(&self, v: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> f32 {
        self.float_checked(v, ctx, rng).ok().filter(|f| f.is_finite()).unwrap_or(0.0)
    }

    /// Values of the entries of an aggregate provider (`inputs`: list, reference or tag of
    /// providers), evaluated in order where they are (no copy of the entries).
    fn each_input<T>(&self, v: &Value, reg: &str, mut f: impl FnMut(&Value) -> Arith<T>) -> Arith<Vec<T>> {
        let mut values = Vec::new();
        let mut failure = None;
        self.pack.every_holder(reg, v, &mut |x| {
            match f(x) {
                Ok(value) => values.push(value),
                Err(e) => failure = Some(e),
            }
            failure.is_none()
        });
        failure.map_or(Ok(values), Err)
    }

    /// Value drawn from a weighted distribution (`distribution`: `data`, `weight`).
    fn weighted<'v>(&self, v: &'v Value, rng: &mut dyn Rand) -> Option<&'v Value> {
        let list = v["distribution"].as_array()?;
        let total: i64 = list.iter().map(|e| whole(&e["weight"]).unwrap_or(0)).sum();
        if total <= 0 || total > i64::from(i32::MAX) {
            return None;
        }
        let mut k = i64::from(rng.next_int_bound(total as i32));
        for e in list {
            k -= whole(&e["weight"]).unwrap_or(0);
            if k < 0 {
                return Some(&e["data"]);
            }
        }
        None
    }

    /// Case chosen by a switch (`cases`: `condition`, `value`; otherwise `default`).
    fn dispatch<'v>(&self, v: &'v Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Option<&'v Value> {
        for c in v["cases"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            if self.cond(&c["condition"], ctx, rng) {
                return Some(&c["value"]);
            }
        }
        v.get("default")
    }

    /// Value of a `score` provider: holder (context target, inline or `context`, or `fixed`
    /// name) in the objective `score`, read from the lent world.
    fn score(&self, v: &Value, ctx: &Ctx<'_>) -> Option<i32> {
        let w = ctx.world?;
        let t = &v["target"];
        let holder = match t {
            Value::String(s) => ScoreHolder::Target(s),
            _ => match t["type"].as_str().map(|x| x.trim_start_matches("minecraft:")) {
                Some("fixed") => ScoreHolder::Name(t["name"].as_str()?),
                Some("context") => ScoreHolder::Target(t["target"].as_str()?),
                _ => return None,
            },
        };
        w.score(holder, v["score"].as_str()?)
    }

    /// Tag read by a `storage` provider: the single tag found at `path` in the command storage
    /// `storage`, when it is numeric.
    fn stored(&self, v: &Value, ctx: &Ctx<'_>) -> Option<Nbt> {
        let root = ctx.world?.storage(v["storage"].as_str()?)?;
        let mut found = crate::commands::cmds_data::path_get(root, v["path"].as_str()?);
        if found.len() != 1 {
            return None;
        }
        found.pop().filter(|n| tag_int(n).is_some())
    }

    /// Integer provider read without the safety net: `Err` carries the text of the arithmetic
    /// error the game raises (overflow, division by zero, impossible conversion), shown by
    /// `/compute`; it propagates up to the first call.
    pub(crate) fn int_checked(&self, v: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Arith<i32> {
        match v {
            Value::Number(n) => Ok(n.as_i64().map_or_else(|| n.as_f64().unwrap_or(0.0) as i32, |i| i as i32)),
            // The byte 0 or 1 of a provider written in a command.
            Value::Bool(b) => Ok(i32::from(*b)),
            Value::String(id) => match self.pack.enter("context_int_provider", id) {
                Some(p) => self.int_checked(&p, ctx, rng),
                None => Ok(0),
            },
            Value::Object(o) => {
                let ty = o.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:");
                let reg = "context_int_provider";
                let all = |s: &Self, rng: &mut dyn Rand| -> Arith<Vec<i32>> {
                    s.each_input(&v["inputs"], reg, |x| s.int_checked(x, ctx, rng))
                };
                let two = |s: &Self, rng: &mut dyn Rand| -> Arith<(i32, i32)> {
                    let a = s.int_checked(&v["left"], ctx, rng)?;
                    let b = s.int_checked(&v["right"], ctx, rng)?;
                    Ok((a, b))
                };
                let one = |s: &Self, rng: &mut dyn Rand| s.int_checked(&v["input"], ctx, rng);
                let nonzero = |b: i32| if b == 0 { Err(BY_ZERO.to_owned()) } else { Ok(b) };
                match ty {
                    "constant" => Ok(crate::progress::pred::num(&v["value"]).map_or(0, |x| x as i64 as i32)),
                    "uniform" => {
                        let a = self.int_checked(&v["min"], ctx, rng)?;
                        let b = self.int_checked(&v["max"], ctx, rng)?;
                        Ok(rng.between(a, b))
                    }
                    "binomial" => {
                        let n = self.int_checked(&v["n"], ctx, rng)?;
                        // The probability must be a finite number (otherwise an error, not 0).
                        let p = self.float_checked(&v["p"], ctx, rng)?;
                        if !p.is_finite() {
                            return Err(format!("Invalid value: {}", jf(p)));
                        }
                        Ok((0..n).filter(|_| rng.next_float() < p).count() as i32)
                    }
                    "conditional" => {
                        if self.cond(&v["condition"], ctx, rng) {
                            self.int_checked(&v["on_true"], ctx, rng)
                        } else {
                            match v.get("on_false") {
                                Some(f) => self.int_checked(f, ctx, rng),
                                None => Ok(0),
                            }
                        }
                    }
                    "number_dispatcher" => match self.dispatch(v, ctx, rng) {
                        Some(x) => self.int_checked(x, ctx, rng),
                        None => Ok(0),
                    },
                    // Empty or oversized distribution: refused when the data is read, never drawn.
                    "weighted_list" => match self.weighted(v, rng) {
                        Some(x) => self.int_checked(x, ctx, rng),
                        None => Err(String::new()),
                    },
                    // Sums and products accumulated on 64 bits, then brought back to 32 bits.
                    "add" => long_to_int(all(self, rng)?.iter().map(|&x| i64::from(x)).sum::<i64>()),
                    "mul" => long_to_int(all(self, rng)?.iter().fold(1i64, |p, &x| p.wrapping_mul(i64::from(x)))),
                    "min" => Ok(all(self, rng)?.into_iter().fold(i32::MAX, i32::min)),
                    "max" => Ok(all(self, rng)?.into_iter().fold(i32::MIN, i32::max)),
                    "avg" => {
                        let xs = all(self, rng)?;
                        let sum: i64 = xs.iter().map(|&x| i64::from(x)).sum();
                        let n = xs.len() as i64;
                        if n == 0 {
                            return Err(BY_ZERO.to_owned());
                        }
                        long_to_int(sum / n)
                    }
                    "sub" => {
                        let (a, b) = two(self, rng)?;
                        a.checked_sub(b).ok_or_else(|| OVERFLOW.to_owned())
                    }
                    // Plain 32-bit division and remainder: the minimum divided by -1 wraps.
                    "div" => {
                        let (a, b) = two(self, rng)?;
                        Ok(a.wrapping_div(nonzero(b)?))
                    }
                    "mod" => {
                        let (a, b) = two(self, rng)?;
                        Ok(a.wrapping_rem(nonzero(b)?))
                    }
                    "floor_div" => {
                        let (a, b) = two(self, rng)?;
                        let b = nonzero(b)?;
                        if a == i32::MIN && b == -1 {
                            return Err(OVERFLOW.to_owned());
                        }
                        let q = a / b;
                        Ok(if a % b != 0 && ((a ^ b) < 0) { q - 1 } else { q })
                    }
                    "floor_mod" => {
                        let (a, b) = two(self, rng)?;
                        let b = nonzero(b)?;
                        let r = a.wrapping_rem(b);
                        Ok(if r != 0 && ((r ^ b) < 0) { r + b } else { r })
                    }
                    "abs" => {
                        let x = one(self, rng)?;
                        x.checked_abs().ok_or_else(|| "Overflow to represent absolute value of Integer.MIN_VALUE".to_owned())
                    }
                    "negate" => one(self, rng)?.checked_neg().ok_or_else(|| OVERFLOW.to_owned()),
                    "pow" => {
                        let base = self.int_checked(&v["base"], ctx, rng)?;
                        let e = self.int_checked(&v["exponent"], ctx, rng)?;
                        if base == 0 && e == 0 {
                            return Err("Result of 0 to the power of 0 is undefined".to_owned());
                        }
                        pow_exact(base, e)
                    }
                    "from_float" => float_to_int(self.float_checked(&v["input"], ctx, rng)?),
                    // Score of the holder; no holder, objective or score: the fallback.
                    "score" => match self.score(v, ctx) {
                        Some(x) => Ok(x),
                        None => self.int_checked(&v["fallback"], ctx, rng),
                    },
                    // A single numeric tag at the storage path, otherwise the fallback.
                    "storage" => match self.stored(v, ctx).as_ref().and_then(tag_int) {
                        Some(x) => Ok(x),
                        None => self.int_checked(&v["fallback"], ctx, rng),
                    },
                    // `environment_attribute` included: no attribute of the game is an integer.
                    _ => Ok(0),
                }
            }
            _ => Ok(0),
        }
    }

    /// Float provider read without the safety net: `Err` = arithmetic error of an integer
    /// provider inside; a non-finite result is a value (the caller decides).
    pub(crate) fn float_checked(&self, v: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Arith<f32> {
        match v {
            Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0) as f32),
            Value::Bool(b) => Ok(f32::from(u8::from(*b))),
            Value::String(id) => match self.pack.enter("context_float_provider", id) {
                Some(p) => self.float_checked(&p, ctx, rng),
                None => Ok(0.0),
            },
            Value::Object(o) => {
                let ty = o.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:");
                let reg = "context_float_provider";
                let all = |s: &Self, rng: &mut dyn Rand| -> Arith<Vec<f32>> {
                    s.each_input(&v["inputs"], reg, |x| s.float_checked(x, ctx, rng))
                };
                let two = |s: &Self, rng: &mut dyn Rand| -> Arith<(f32, f32)> {
                    let a = s.float_checked(&v["left"], ctx, rng)?;
                    let b = s.float_checked(&v["right"], ctx, rng)?;
                    Ok((a, b))
                };
                let one = |s: &Self, rng: &mut dyn Rand| s.float_checked(&v["input"], ctx, rng);
                Ok(match ty {
                    "constant" => crate::progress::pred::num(&v["value"]).unwrap_or(0.0) as f32,
                    "uniform" => {
                        let a = self.float_checked(&v["min"], ctx, rng)?;
                        let b = self.float_checked(&v["max"], ctx, rng)?;
                        if a >= b { a } else { rng.next_float() * (b - a) + a }
                    }
                    "conditional" => {
                        return if self.cond(&v["condition"], ctx, rng) {
                            self.float_checked(&v["on_true"], ctx, rng)
                        } else {
                            match v.get("on_false") {
                                Some(f) => self.float_checked(f, ctx, rng),
                                None => Ok(0.0),
                            }
                        };
                    }
                    "number_dispatcher" => {
                        return match self.dispatch(v, ctx, rng) {
                            Some(x) => self.float_checked(x, ctx, rng),
                            None => Ok(0.0),
                        };
                    }
                    "weighted_list" => {
                        return match self.weighted(v, rng) {
                            Some(x) => self.float_checked(x, ctx, rng),
                            None => Err(String::new()),
                        };
                    }
                    "add" => all(self, rng)?.into_iter().fold(0.0, |a, x| a + x),
                    "mul" => all(self, rng)?.into_iter().fold(1.0, |a, x| a * x),
                    // The game's minimum and maximum: NaN wins, -0 is below +0.
                    "min" => all(self, rng)?.into_iter().fold(f32::MAX, java_min),
                    "max" => all(self, rng)?.into_iter().fold(-f32::MAX, java_max),
                    "avg" => {
                        let xs = all(self, rng)?;
                        xs.iter().fold(0.0f32, |a, x| a + x) / xs.len() as f32
                    }
                    "length" => all(self, rng)?.into_iter().fold(0.0f32, |a, x| a + x * x).sqrt(),
                    "sub" => {
                        let (a, b) = two(self, rng)?;
                        a - b
                    }
                    "div" => {
                        let (a, b) = two(self, rng)?;
                        a / b
                    }
                    // Divisor read first; zero gives NaN without reading the dividend.
                    "mod" => {
                        let b = self.float_checked(&v["right"], ctx, rng)?;
                        if b == 0.0 { f32::NAN } else { self.float_checked(&v["left"], ctx, rng)? % b }
                    }
                    "pow" => {
                        let base = self.float_checked(&v["base"], ctx, rng)?;
                        let e = self.float_checked(&v["exponent"], ctx, rng)?;
                        if base == 0.0 && e == 0.0 { f32::NAN } else { f64::from(base).powf(f64::from(e)) as f32 }
                    }
                    "abs" => one(self, rng)?.abs(),
                    "negate" => -one(self, rng)?,
                    "floor" => one(self, rng)?.floor(),
                    // Ceiling and rounding go through a 32-bit integer: saturated, NaN gives 0.
                    "ceil" => (f64::from(one(self, rng)?).ceil() as i32) as f32,
                    "round" => ((f64::from(one(self, rng)?) + 0.5).floor() as i32) as f32,
                    "truncate" => {
                        let x = one(self, rng)?;
                        if x > 0.0 { x.floor() } else { x.ceil() }
                    }
                    "sqrt" => one(self, rng)?.sqrt(),
                    "sin" => crate::mobs::mth::sin(one(self, rng)?),
                    "cos" => crate::mobs::mth::cos(one(self, rng)?),
                    "from_int" => self.int_checked(&v["input"], ctx, rng)? as f32,
                    // A single numeric tag at the storage path, otherwise the fallback.
                    "storage" => match self.stored(v, ctx).as_ref().and_then(tag_float) {
                        Some(x) => x,
                        None => return self.float_checked(&v["fallback"], ctx, rng),
                    },
                    // Value per level at the context's enchantment level: no loot context
                    // carries one, so level 0.
                    "enchantment_level" => crate::projectiles::ench::level_value(&v["amount"], 0),
                    "environment_attribute" => {
                        ctx.world.zip(v["attribute"].as_str()).and_then(|(w, key)| w.env_float(key)).unwrap_or(0.0)
                    }
                    _ => 0.0,
                })
            }
            _ => Ok(0.0),
        }
    }

    /// Item functions applied to a stack (trades, F05).
    pub(crate) fn apply_fn(&self, f: &Value, s: Stack, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Stack {
        self.apply(f, s, ctx, rng)
    }

    /// Item functions (one, a list, or an `item_modifier` reference).
    pub(crate) fn apply(&self, f: &Value, mut s: Stack, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Stack {
        match f {
            Value::Null => s,
            Value::Array(a) => {
                for x in a {
                    s = self.apply(x, s, ctx, rng);
                }
                s
            }
            Value::String(id) => match self.pack.enter("item_modifier", id) {
                Some(m) => self.apply(&m, s, ctx, rng),
                None => s,
            },
            Value::Object(o) => {
                if o.contains_key("condition") && !self.cond(&f["condition"], ctx, rng) {
                    return s;
                }
                let ty = o.get("type").and_then(Value::as_str).unwrap_or("").trim_start_matches("minecraft:");
                match ty {
                    "set_count" => {
                        let base = if flag(&f["add"]).unwrap_or(false) { s.count } else { 0 };
                        // Below zero there is nothing, and nothing is what a later function adds to.
                        s.count = (base + self.int(&f["count"], ctx, rng)).max(0);
                    }
                    "apply_bonus" => {
                        if let Some(tool) = ctx.tool {
                            let lvl = tool.map_or(0, |t| self.items.enchantment(t, ench_name(&f["enchantment"])));
                            let formula = f["formula"].as_str().unwrap_or("").trim_start_matches("minecraft:");
                            let params = &f["parameters"];
                            s.count = match formula {
                                "ore_drops" => {
                                    if lvl > 0 {
                                        let bonus = (rng.next_int_bound(lvl + 2) - 1).max(0);
                                        s.count * (bonus + 1)
                                    } else {
                                        s.count
                                    }
                                }
                                "uniform_bonus_count" => {
                                    let m = whole(&params["bonusMultiplier"]).unwrap_or(1) as i32;
                                    s.count + rng.next_int_bound(m * lvl + 1)
                                }
                                "binomial_with_bonus_count" => {
                                    let extra = whole(&params["extra"]).unwrap_or(0) as i32;
                                    let p = crate::progress::pred::num(&params["probability"]).unwrap_or(0.0) as f32;
                                    let mut c = s.count;
                                    for _ in 0..lvl + extra {
                                        if rng.next_float() < p {
                                            c += 1;
                                        }
                                    }
                                    c
                                }
                                _ => s.count,
                            };
                        }
                    }
                    "explosion_decay" => {
                        if let Some(r) = ctx.explosion {
                            let p = 1.0 / r;
                            s.count = (0..s.count).filter(|_| rng.next_float() <= p).count() as i32;
                        }
                    }
                    "limit_count" => {
                        let lim = &f["limit"];
                        if let Some(min) = lim.get("min").filter(|m| !m.is_null()) {
                            s.count = s.count.max(self.int(min, ctx, rng));
                        }
                        if let Some(max) = lim.get("max").filter(|m| !m.is_null()) {
                            s.count = s.count.min(self.int(max, ctx, rng));
                        }
                    }
                    "copy_components" => s = self.copy_components(f, s, ctx),
                    "copy_state" => {
                        if let Some((_, props)) = &ctx.block {
                            let keep: Vec<&str> = f["properties"]
                                .as_array()
                                .map(|a| a.iter().filter_map(Value::as_str).collect())
                                .unwrap_or_default();
                            let mut fields: Vec<(String, Nbt)> = Vec::new();
                            self.for_each_block_prop(props, |k, v| {
                                if keep.contains(&k) {
                                    fields.push((k.to_owned(), Nbt::String(v.to_owned())));
                                }
                            });
                            // Added to the properties the stack already carries.
                            if !fields.is_empty() {
                                let mut state = match crate::items::component(&s, "minecraft:block_state") {
                                    Some(Nbt::Compound(held)) => Nbt::Compound(held.clone()),
                                    _ => Nbt::Compound(Vec::new()),
                                };
                                for (k, v) in fields {
                                    crate::nbtio::set(&mut state, &k, v);
                                }
                                crate::items::set_component(&mut s, "minecraft:block_state", state);
                            }
                        }
                    }
                    // Patch applied (`!name` removes), then checked strictly: an invalid result
                    // (damageable and stackable, quantity over the maximum…) keeps the old patch.
                    "set_components" => {
                        if let Some(c) = f["components"].as_object() {
                            let before = s.components.clone();
                            for (k, v) in c {
                                match k.strip_prefix('!') {
                                    Some(r) => crate::items::unset_component(&mut s, &crate::commands::args::id(r)),
                                    None => crate::items::set_component(
                                        &mut s,
                                        &crate::commands::args::id(k),
                                        crate::items::json_data(v),
                                    ),
                                }
                            }
                            if !self.items.valid_strict(&s) {
                                s.components = before;
                            }
                        }
                    }
                    "sequence" => {
                        self.pack.every_holder("item_modifier", &f["functions"], &mut |x| {
                            let taken = std::mem::replace(&mut s, Stack { id: String::new(), count: 0, components: None });
                            s = self.apply(x, taken, ctx, rng);
                            true
                        });
                    }
                    // Final empty stack: a following function does not revive it.
                    "discard" => {
                        s.id = DISCARDED.to_owned();
                        s.count = 0;
                        s.components = None;
                    }
                    "enchanted_count_increase" => {
                        let level = attacker_level(ctx, &f["enchantment"]);
                        if level > 0 {
                            let k = level as f32 * self.float(&f["count"], ctx, rng);
                            s.count = (s.count + (k + 0.5).floor() as i32).max(0);
                            if let Some(l) = whole(&f["limit"]).filter(|l| *l > 0) {
                                s.count = s.count.min(l as i32);
                            }
                        }
                    }
                    // W8c: smelting recipe of the world when it is lent (quantity × input
                    // if `use_input_count`, capped at the result's stack).
                    "furnace_smelt" if ctx.smelt.is_some() => {
                        if let Some(r) = ctx.smelt.and_then(|f| f(&s)).filter(|r| r.count > 0) {
                            let n = if flag(&f["use_input_count"]).unwrap_or(true) { s.count } else { 1 };
                            let max = self.items.max_stack(&r);
                            s = Stack { count: (n.saturating_mul(r.count)).min(max), ..r };
                        }
                    }
                    "furnace_smelt" => {
                        let cooked = match s.id.as_str() {
                            "minecraft:beef" => "minecraft:cooked_beef",
                            "minecraft:porkchop" => "minecraft:cooked_porkchop",
                            "minecraft:chicken" => "minecraft:cooked_chicken",
                            "minecraft:mutton" => "minecraft:cooked_mutton",
                            "minecraft:rabbit" => "minecraft:cooked_rabbit",
                            "minecraft:cod" => "minecraft:cooked_cod",
                            "minecraft:salmon" => "minecraft:cooked_salmon",
                            "minecraft:potato" => "minecraft:baked_potato",
                            _ => "",
                        };
                        if !cooked.is_empty() {
                            s.id = cooked.to_owned();
                        }
                    }
                    // S7: functions of structure chests.
                    _ => s = self.apply_s7(ty, f, s, ctx, rng),
                }
                s
            }
            _ => s,
        }
    }

    /// `copy_components`: from the block entity (its collected components, each written), from
    /// the tool or an entity of the context (every component type, or the `include` list, with
    /// the value it carries, defaults included); `exclude` left out.
    fn copy_components(&self, f: &Value, mut s: Stack, ctx: &Ctx<'_>) -> Stack {
        let ids = |k: &str| -> Option<Vec<String>> {
            f[k].as_array().map(|a| a.iter().filter_map(Value::as_str).map(crate::commands::args::id).collect())
        };
        let include = ids("include");
        let exclude = ids("exclude").unwrap_or_default();
        let set = crate::items::set_component;
        match f["source"].as_str().unwrap_or("") {
            "block_entity" => {
                if let Some(be) = ctx.block_entity {
                    // W8c: collected components (contents, lock, patterns, bees…) then those the
                    // block entity keeps as they are.
                    for (k, v) in be::collect(be) {
                        let id = crate::commands::args::id(&k);
                        if !exclude.contains(&id) && include.as_ref().is_none_or(|i| i.contains(&id)) {
                            set(&mut s, &k, v);
                        }
                    }
                }
            }
            "tool" => {
                if let Some(Some(t)) = ctx.tool {
                    let all;
                    let types: &[String] = match &include {
                        Some(i) => i,
                        None => {
                            all = self.component_types();
                            &all
                        }
                    };
                    for k in types {
                        if !exclude.contains(k)
                            && let Some(v) = crate::items::effective_component(t, k)
                        {
                            set(&mut s, k, v);
                        }
                    }
                }
            }
            target => {
                if let Some(list) = ctx.world.and_then(|w| w.entity_components(target)) {
                    match &include {
                        Some(i) => {
                            for k in i {
                                if !exclude.contains(k)
                                    && let Some((_, v)) = list.iter().find(|(x, _)| x == k)
                                {
                                    set(&mut s, k, v.clone());
                                }
                            }
                        }
                        None => {
                            for (k, v) in list {
                                if !exclude.contains(&k) {
                                    set(&mut s, &k, v);
                                }
                            }
                        }
                    }
                }
            }
        }
        s
    }

    /// Identifiers of every item component type, registry order.
    pub(crate) fn component_types(&self) -> Vec<String> {
        self.items.data.registry("minecraft:data_component_type").map(|r| r.entries.clone()).unwrap_or_default()
    }

    /// Expands an entry into candidates (entry, weight, part, composite modifiers above it),
    /// each passed to `out` as soon as it is accepted, before the next entry's condition is
    /// tested (a pool collects them, container contents create each one at once, like the
    /// game's). `mods`: modifiers of the enclosing composite entries, outermost first. `all`:
    /// weightless candidates kept too (container contents take them all; a pool draws among
    /// the positive).
    fn expand<'v>(
        &self,
        e: &'v Value,
        ctx: &Ctx<'_>,
        rng: &mut dyn Rand,
        all: bool,
        mods: &mut Vec<&'v Value>,
        out: &mut dyn FnMut(Cand<'v>, &mut dyn Rand),
    ) -> bool {
        if !self.cond(&e["condition"], ctx, rng) {
            return false;
        }
        let ty = e["type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
        if !matches!(ty, "alternatives" | "sequence" | "group") {
            let weight = whole(&e["weight"]).unwrap_or(1) as f32;
            let quality = whole(&e["quality"]).unwrap_or(0) as f32;
            let w = ((weight + quality * ctx.luck).floor() as i32).max(0);
            if w == 0 && !all {
                return true;
            }
            let expanded = flag(&e["expand"]) == Some(true);
            let chain = (!mods.is_empty()).then(|| mods.clone().into_boxed_slice());
            let mut push = |pick, rng: &mut dyn Rand| out(Cand { e, w, pick, mods: chain.clone() }, rng);
            match ty {
                // Expanded tag: one candidate per item, each with the weight of the entry.
                "tag" if expanded => self.for_each_tag_item(e, &mut |name| {
                    if let Some(i) = self.items.id(name) {
                        push(Pick::Item(i), &mut *rng);
                    }
                }),
                // Expanded nested set: one candidate per table.
                "loot_table" if expanded => {
                    (0..self.tables(&e["value"]).len() as u32).for_each(|i| push(Pick::Table(i), rng));
                }
                _ => push(Pick::All, rng),
            }
            return true;
        }
        // The composite's modifier decorates whatever its children produce.
        let m = &e["modifier"];
        if !m.is_null() {
            mods.push(m);
        }
        let children = e["children"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let r = match ty {
            "alternatives" => children.iter().any(|c| self.expand(c, ctx, rng, all, mods, out)),
            "sequence" => children.iter().all(|c| self.expand(c, ctx, rng, all, mods, out)),
            // A group of one stands for its child, whose failure it passes on; any other group
            // always succeeds.
            _ if children.len() == 1 => self.expand(&children[0], ctx, rng, all, mods, out),
            _ => {
                for c in children {
                    self.expand(c, ctx, rng, all, mods, out);
                }
                true
            }
        };
        if !m.is_null() {
            mods.pop();
        }
        r
    }

    /// Items of a set (`#tag`, single id or list), by name, in the tag's order.
    fn for_each_holder_item(&self, v: &Value, f: &mut dyn FnMut(&str)) {
        match v {
            Value::String(x) => match x.strip_prefix('#') {
                Some(tag) => self.for_each_tagged_item(tag, f),
                None => f(x),
            },
            Value::Array(a) => a.iter().filter_map(Value::as_str).for_each(f),
            _ => {}
        }
    }

    /// Items of the item tag `tag` (`minecraft:` optional), by name, in the tag's order.
    fn for_each_tagged_item(&self, tag: &str, f: &mut dyn FnMut(&str)) {
        let ids = self.items.tags.get(tag.trim_start_matches("minecraft:")).or_else(|| self.items.tags.get(tag));
        for &id in ids.into_iter().flatten() {
            if let Some(name) = self.items.name(id) {
                f(name);
            }
        }
    }

    /// Items of a `tag` entry, by name: its `items` set (tag, item or list); the old `name`
    /// field names a tag.
    fn for_each_tag_item(&self, e: &Value, f: &mut dyn FnMut(&str)) {
        match e.get("items") {
            Some(v) => self.for_each_holder_item(v, f),
            None => match &e["name"] {
                Value::String(x) if !x.starts_with('#') => self.for_each_tagged_item(x, f),
                v => self.for_each_holder_item(v, f),
            },
        }
    }

    /// Tables of a nested set (`value`): identifier, `#tag` of tables, inline table, or a
    /// list of identifiers and inline tables, in order; an unknown identifier is skipped.
    fn tables<'v>(&self, v: &'v Value) -> Vec<Table<'v>> {
        let mut out = Vec::new();
        match v {
            Value::String(s) => match s.strip_prefix('#') {
                Some(tag) => self.tag_tables(tag, &mut out),
                None => out.extend(self.pack.get("loot_table", s).map(Table::Pack)),
            },
            Value::Array(a) => {
                for x in a {
                    match x {
                        Value::String(s) => out.extend(self.pack.get("loot_table", s).map(Table::Pack)),
                        o @ Value::Object(_) => out.push(Table::Inline(o)),
                        _ => {}
                    }
                }
            }
            o @ Value::Object(_) => out.push(Table::Inline(o)),
            _ => {}
        }
        out
    }

    /// Members of a loot table tag, resolved like the game's tags (`DataPack::tag`), in order.
    fn tag_tables(&self, tag: &str, out: &mut Vec<Table<'_>>) {
        out.extend(
            self.pack.tag("loot_table", tag).iter().filter_map(|id| self.pack.get("loot_table", id)).map(Table::Pack),
        );
    }

    /// Copies of the slots a slot source provides (`slots` entry), in order; `None` = empty slot.
    fn slot_source(&self, v: &Value, ctx: &Ctx<'_>) -> Vec<Option<Stack>> {
        let ty = v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
        match v {
            Value::String(id) => match id.strip_prefix('#') {
                // Members of the tag, resolved like the game's tags (`{id, required}` included).
                Some(tag) => self
                    .pack
                    .tag("slot_source", tag)
                    .iter()
                    .filter_map(|m| self.pack.enter("slot_source", m))
                    .flat_map(|p| self.slot_source(&p, ctx))
                    .collect(),
                None => match self.pack.enter("slot_source", id) {
                    Some(p) => self.slot_source(&p, ctx),
                    None => Vec::new(),
                },
            },
            Value::Array(a) => a.iter().flat_map(|x| self.slot_source(x, ctx)).collect(),
            Value::Object(_) => match ty {
                "group" => self.slot_source(&v["terms"], ctx),
                "filtered" => {
                    let mut l = self.slot_source(&v["slot_source"], ctx);
                    l.retain(|s| self.item_pred(&v["item_filter"], s.as_ref(), ctx));
                    l
                }
                "limit_slots" => {
                    let mut l = self.slot_source(&v["slot_source"], ctx);
                    l.truncate(usize::try_from(whole(&v["limit"]).unwrap_or(0)).unwrap_or(0));
                    l
                }
                // Slots of the block entity of the context, of one of its entities; the command
                // container is never part of a loot context.
                "slot_range" => {
                    let range = v["slots"].as_str().unwrap_or("");
                    match v["source"].as_str().unwrap_or("container") {
                        "block_entity" => ctx
                            .block_entity
                            .map(|be| crate::commands::cmds_s9b::be_slot_range(be, range))
                            .unwrap_or_default(),
                        source => ctx.world.and_then(|w| w.slots(source, range)).unwrap_or_default(),
                    }
                }
                "contents" => {
                    let key = crate::commands::args::id(v["component"].as_str().unwrap_or(""));
                    let held = self.slot_source(&v["slot_source"], ctx);
                    held.iter().flatten().flat_map(|s| held_stacks(s, &key)).collect()
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Creates the stacks of a candidate and passes each one, decorated by the entry's modifier
    /// then those of the composites above it (innermost first), to `sink`.
    fn create(&self, c: &Cand<'_>, ctx: &Ctx<'_>, rng: &mut dyn Rand, sink: &mut Sink<'_>) {
        let e = c.e;
        let mut out = |s: Stack, rng: &mut dyn Rand| {
            let mut s = self.apply(&e["modifier"], s, ctx, rng);
            for m in c.mods.iter().flat_map(|m| m.iter().rev()) {
                s = self.apply(m, s, ctx, rng);
            }
            sink(s, rng);
        };
        let one = |id: &str| Stack { id: id.to_owned(), count: 1, components: None };
        match e["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "item" => {
                if let Some(name) = e["name"].as_str() {
                    out(one(name), rng);
                }
            }
            "tag" => match c.pick {
                Pick::Item(i) => out(one(self.items.name(i).unwrap_or("minecraft:air")), rng),
                _ => self.for_each_tag_item(e, &mut |name| out(one(name), &mut *rng)),
            },
            // Nested set: the table drawn (expanded) or every table in order, each one run
            // with this context (a table already running is refused).
            "loot_table" => {
                let tables = self.tables(&e["value"]);
                match c.pick {
                    Pick::Table(i) => {
                        if let Some(t) = tables.get(i as usize) {
                            self.run_raw(t.value(), ctx, rng, &mut out);
                        }
                    }
                    _ => {
                        for t in &tables {
                            self.run_raw(t.value(), ctx, rng, &mut out);
                        }
                    }
                }
            }
            // Non-empty copies of the slots of the source.
            "slots" => {
                for s in self.slot_source(&e["slot_source"], ctx).into_iter().flatten() {
                    out(s, rng);
                }
            }
            "dynamic" => {
                // Contents supplied by the block, by name: `sherds` (decorated pot: every face
                // present, bricks included), `contents` (Shulker box: slots in order).
                if let Some(be) = ctx.block_entity {
                    match e["name"].as_str().map(|n| n.trim_start_matches("minecraft:")) {
                        Some("sherds") => {
                            for face in pot_faces(be) {
                                out(face, rng);
                            }
                        }
                        Some("contents") => {
                            for it in crate::nbtio::list(be.get("Items")) {
                                if let Some(st) = Stack::from_nbt(it) {
                                    out(st, rng);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// Every candidate of a list of entries, created in order whatever its weight (contents of
    /// `set_contents`), each one as soon as it is expanded (its stacks' draws come before the
    /// next candidate's condition), each stack passed to `sink`.
    pub(crate) fn create_all(&self, entries: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand, sink: &mut Sink<'_>) {
        for e in entries.as_array().map(Vec::as_slice).unwrap_or(&[]) {
            self.expand(e, ctx, rng, true, &mut Vec::new(), &mut |c, rng| self.create(&c, ctx, rng, sink));
        }
    }

    /// Runs a table: items produced (not yet split into max-size stacks), empty
    /// stacks removed.
    pub fn run(&self, table: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Vec<Stack> {
        let mut out = Vec::new();
        self.run_raw(table, ctx, rng, &mut |s, _| {
            if s.count > 0 && s.id != DISCARDED {
                out.push(s);
            }
        });
        out
    }

    /// Raw table: each stack (empty ones included, as a `loot_table` entry that nests it
    /// receives them) passes through the pool's then the table's modifier into `sink`, as soon
    /// as it is made (the draws of the functions interleave with those of the entries, like the
    /// game's). A table already running in this context is not entered again.
    fn run_raw(&self, table: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand, sink: &mut Sink<'_>) {
        let id = std::ptr::from_ref(table) as usize;
        if ctx.visited.borrow().contains(id) {
            return;
        }
        ctx.visited.borrow_mut().push(id);
        let mut to_table = |s: Stack, rng: &mut dyn Rand| {
            let s = self.apply(&table["modifier"], s, ctx, rng);
            sink(s, rng);
        };
        // Candidates of a roll, the buffer kept from one roll and one pool to the next.
        let mut cands = Candidates::default();
        for pool in table["pools"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            if !self.cond(&pool["condition"], ctx, rng) {
                continue;
            }
            let mut to_pool = |s: Stack, rng: &mut dyn Rand| {
                let s = self.apply(&pool["modifier"], s, ctx, rng);
                to_table(s, rng);
            };
            let rolls = self.int(&pool["rolls"], ctx, rng)
                + (self.float(&pool["bonus_rolls"], ctx, rng) * ctx.luck).floor() as i32;
            for _ in 0..rolls {
                cands.clear();
                for e in pool["entries"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                    self.expand(e, ctx, rng, false, &mut Vec::new(), &mut |c, _| cands.push(c));
                }
                let total: i32 = cands.iter().map(|c| c.w).sum();
                if total == 0 || cands.is_empty() {
                    continue;
                }
                let chosen = if cands.len() == 1 {
                    cands.iter().next()
                } else {
                    let mut r = rng.next_int_bound(total);
                    cands.iter().find(|c| {
                        r -= c.w;
                        r < 0
                    })
                };
                if let Some(c) = chosen {
                    self.create(c, ctx, rng, &mut to_pool);
                }
            }
        }
        ctx.visited.borrow_mut().pop();
    }

    /// Table named `id`, looked up in the pack here, stacks split to their maximum size.
    pub fn drops(&self, id: &str, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Vec<Stack> {
        let Some(t) = self.pack.get("loot_table", id) else { return Vec::new() };
        self.drops_of_table(&t, ctx, rng)
    }

    /// Table named `id` that the caller already looked up (`table`; `None`: no such table), stacks
    /// split to their maximum size. With `RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0` it is looked up
    /// again by name, as before.
    pub fn drops_of_looked_up_table(&self, id: &str, table: Option<&Value>, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Vec<Stack> {
        if !loot_context_borrowed() {
            return self.drops(id, ctx, rng);
        }
        table.map_or_else(Vec::new, |t| self.drops_of_table(t, ctx, rng))
    }

    /// Table already read (not looked up by name), stacks split to their maximum size.
    pub fn drops_of_table(&self, table: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Vec<Stack> {
        if !loot_context_borrowed() {
            return self.split_after_run(table, ctx, rng);
        }
        // Each stack split as soon as the table makes it: no second list.
        let mut out = Vec::new();
        self.run_raw(table, ctx, rng, &mut |s, _| {
            if s.count > 0 && s.id != DISCARDED {
                self.push_split(&mut out, s);
            }
        });
        out
    }

    /// Old splitting (`RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0`): the table's stacks gathered in a list,
    /// then split into a second one.
    fn split_after_run(&self, table: &Value, ctx: &Ctx<'_>, rng: &mut dyn Rand) -> Vec<Stack> {
        let mut out = Vec::new();
        for s in self.run(table, ctx, rng) {
            self.push_split(&mut out, s);
        }
        out
    }

    /// `s` pushed in stacks of at most its maximum size, full ones first.
    fn push_split(&self, out: &mut Vec<Stack>, mut s: Stack) {
        let max = self.items.max_stack(&s);
        while s.count > max {
            out.push(Stack { count: max, ..s.clone() });
            s.count -= max;
        }
        if s.count > 0 {
            out.push(s);
        }
    }
}

/// Item components that hold stacks (the targets of `set_contents`, `modify_contents` and of
/// the `contents` slot source).
pub(crate) const HOLDERS: [&str; 3] = ["minecraft:container", "minecraft:bundle_contents", "minecraft:charged_projectiles"];

/// Copies of the stacks a holding component of `s` carries: `container` keeps the slot
/// positions (empty slot = `None`), a bundle or a loaded crossbow lists its stacks.
pub(crate) fn held_stacks(s: &Stack, key: &str) -> Vec<Option<Stack>> {
    if !HOLDERS.contains(&key) {
        return Vec::new();
    }
    let Some(Nbt::List(l)) = crate::items::effective_component(s, key) else { return Vec::new() };
    if key != "minecraft:container" {
        return l.iter().map(Stack::from_nbt).collect();
    }
    let mut out: Vec<Option<Stack>> = Vec::new();
    for e in &l {
        let Some(i) = e.get("slot").and_then(Nbt::as_i64).and_then(|i| usize::try_from(i).ok()).filter(|&i| i < 256)
        else {
            continue;
        };
        if out.len() <= i {
            out.resize(i + 1, None);
        }
        out[i] = e.get("item").and_then(Stack::from_nbt);
    }
    out
}

/// The faces of a decorated pot's block entity dropped when it shatters, in the game's order
/// (left, back, front, right), bricks included. Each face of the `sherds` compound is a stack
/// template: `{id, count, components}`, or the item's id alone.
pub(crate) fn pot_faces(be: &Nbt) -> impl Iterator<Item = Stack> + '_ {
    let faces = be.get("sherds");
    ["left", "back", "front", "right"].into_iter().filter_map(move |side| match faces?.get(side)? {
        Nbt::String(id) if id != "minecraft:air" => Some(Stack { id: id.clone(), count: 1, components: None }),
        Nbt::String(_) => None,
        template => Stack::from_nbt(template),
    })
}

/// F03: integer bounds of a predicate (exact number or `{min, max}`).
fn int_bounds(v: &Value, x: i32) -> bool {
    crate::progress::pred::ints(Some(v), i64::from(x))
}

// ---------- W8c: components of a block entity (collecting the components / applying the components) ----------

#[path = "loot_be.rs"]
pub mod be;

#[cfg(test)]
#[path = "loot_bench_tests.rs"]
mod bench_tests;

#[cfg(test)]
#[path = "loot_block_context_tests.rs"]
mod block_context_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Ctx, Loot};

    /// G3-F08: checked integer power, compared with the Java standard library's over a grid
    /// (x in -40..=40 plus extremes, n in -2..=40): text `x,n=result;` or `x,n!message;`,
    /// length and Java string hash recorded with the launcher's JDK 25.
    #[test]
    fn pow_exact_matches_java() {
        let mut xs: Vec<i32> = (-40..=40).collect();
        xs.extend([i32::MIN, i32::MAX, 46340, 46341, -46341, 1290, -1291, 65536]);
        let mut s = String::new();
        for &x in &xs {
            for n in -2..=40 {
                match super::pow_exact(x, n) {
                    Ok(v) => s.push_str(&format!("{x},{n}={v};")),
                    Err(e) => s.push_str(&format!("{x},{n}!{e};")),
                }
            }
        }
        let hash = s.encode_utf16().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)));
        assert_eq!((s.len(), hash), (79_972, 1_696_459_921), "checked power grid differs from Java");
    }

    /// G3-F08: float minimum and maximum like Java's (NaN wins, signed zeros ordered).
    #[test]
    fn java_float_min_max() {
        use super::{java_max, java_min};
        assert!(java_min(1.0, f32::NAN).is_nan() && java_max(f32::NAN, 1.0).is_nan());
        assert!(java_min(0.0, -0.0).is_sign_negative() && java_min(-0.0, 0.0).is_sign_negative());
        assert!(java_max(0.0, -0.0).is_sign_positive() && java_max(-0.0, 0.0).is_sign_positive());
        assert_eq!((java_min(2.0, 3.0), java_max(2.0, 3.0)), (2.0, 3.0));
    }

    #[test]
    fn emptied_stack_still_goes_through_pool_and_table_functions() {
        // Stack set to 0 by its entry: the pool's function (adding 2) revives it,
        // like the game, which only sorts out empty stacks at the end; `discard` stays final.
        let Some((s, dir)) = crate::portal_tests::open_new_world("loot0", 7) else { return };
        let no_tag = |_: &str, _: &str| false;
        let loot = Loot { pack: &s.life.pack, items: &s.life.items, block_tag: &no_tag };
        let ctx = Ctx::default();
        let mut rng = crate::mobs::jrand::JRand::new(1);
        let table = |entry_fn: serde_json::Value| {
            json!({"pools": [{"rolls": 1, "entries": [{"type": "minecraft:item", "name": "minecraft:stone", "modifier": entry_fn}],
                "modifier": {"type": "minecraft:set_count", "count": 2, "add": true}}]})
        };
        let out = loot.run(&table(json!({"type": "minecraft:set_count", "count": 0})), &ctx, &mut rng);
        assert_eq!(out.iter().map(|x| (x.id.as_str(), x.count)).collect::<Vec<_>>(), [("minecraft:stone", 2)]);
        let out = loot.run(&table(json!({"type": "minecraft:discard"})), &ctx, &mut rng);
        assert!(out.is_empty(), "{out:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// G1-F07: `type_specific/raider` reads its absent fields as false (old: don't care);
    /// `type_specific/fishing_hook` without `in_open_water` is true for any entity (old: false).
    #[test]
    fn raider_and_hook_entity_conditions_defaults() {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data 26.3 missing"));
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-loot-g1f07-{}", std::process::id())));
        let mut w = crate::newworld::NewWorld::new("g1f07");
        w.preset = crate::newworld::Preset::Flat;
        // Fixed seed, no structures: a random seed let a village land under the test now and then.
        w.seed = 0;
        w.generate_structures = false;
        crate::newworld::create_world(&dir, &data, &w).expect("world creation");
        let p = crate::blocks::probe::Probe::open(&dir, data);
        let s = &p.s;
        let no_tag = |_: &str, _: &str| false;
        let loot = Loot { pack: &s.life.pack, items: &s.life.items, block_tag: &no_tag };
        let mut rng = crate::mobs::jrand::JRand::new(1);
        let cond = |pred: serde_json::Value| json!({"type": "minecraft:entity_properties", "entity": "this", "predicate": pred});
        let raider = cond(json!({"minecraft:type_specific/raider": {}}));
        let in_raid = Ctx { raider: Some((true, false)), ..Ctx::default() };
        let calm = Ctx { raider: Some((false, false)), ..Ctx::default() };
        let mut fails = Vec::new();
        if loot.cond(&raider, &in_raid, &mut rng) || !loot.cond(&raider, &calm, &mut rng) {
            fails.push("raider: has_raid absent = false");
        }
        let hook = cond(json!({"minecraft:type_specific/fishing_hook": {}}));
        let open = cond(json!({"minecraft:type_specific/fishing_hook": {"in_open_water": true}}));
        if !loot.cond(&hook, &Ctx::default(), &mut rng) || loot.cond(&open, &Ctx::default(), &mut rng) {
            fails.push("bobber without field = true");
        }
        drop(p);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(fails.is_empty(), "{fails:?}");
    }
}
