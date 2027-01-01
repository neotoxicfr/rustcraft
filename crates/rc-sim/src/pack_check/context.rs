//! What a loot definition may read. Each loot table names the situation it is drawn in (`type`), and
//! a situation gives some things only: the tool, the block, who struck… Since 26.4.1 a definition
//! that reads one its situation does not give refuses the whole reload, as one that reaches itself
//! already did. Predicates, modifiers, slot sources and number providers of their own may read
//! everything; a definition a table names is judged in the situation of the table. A condition
//! that asks for a missing thing is never met: what it guards is not looked at. A definition a
//! command names or holds is judged the same way, in the situation of the command.

use hashbrown::HashMap;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use super::{Checked, Definition, FLOATS, FolderTags, INTS, MODIFIER, PREDICATE, SLOTS, TABLE, id};
use crate::registries::Jar;

const THIS: u32 = 1;
const LAST_DAMAGE_PLAYER: u32 = 1 << 1;
const DAMAGE_SOURCE: u32 = 1 << 2;
const ATTACKER: u32 = 1 << 3;
const DIRECT_ATTACKER: u32 = 1 << 4;
const ORIGIN: u32 = 1 << 5;
const BLOCK_STATE: u32 = 1 << 6;
const BLOCK_ENTITY: u32 = 1 << 7;
const TOOL: u32 = 1 << 8;
const EXPLOSION: u32 = 1 << 9;
const EXTRA_COST: u32 = 1 << 10;
const CONTAINER: u32 = 1 << 11;
const INTERACTING: u32 = 1 << 12;
const TARGET: u32 = 1 << 13;
const ENCHANTMENT_ACTIVE: u32 = 1 << 14;
const ENCHANTMENT_LEVEL: u32 = 1 << 15;
const EVERYTHING: u32 = (1 << 16) - 1;

/// The folders whose definitions are followed; the others name no loot definition that reads
/// anything here.
pub(super) const FOLLOWED: [&str; 6] = [PREDICATE, MODIFIER, SLOTS, TABLE, FLOATS, INTS];

/// The folder of `registry`, when its definitions are followed.
pub(super) fn followed(registry: &str) -> Option<&'static str> {
    FOLLOWED.into_iter().find(|folder| registry.strip_prefix("minecraft:") == Some(folder))
}

/// The definitions of a pack stack, for the commands that name one or hold one.
pub(crate) struct Definitions {
    files: HashMap<Definition, Arc<[u8]>>,
    tags: FolderTags,
    /// Answers already given for the definitions named by their id, by situation.
    named: Mutex<HashMap<(Definition, String), Checked>>,
}

impl Definitions {
    pub(crate) fn of(jar: &Jar) -> Definitions {
        let mut files = HashMap::new();
        let mut tags = FolderTags::new();
        for folder in FOLLOWED {
            for (id, file, bytes) in jar.resources_in(folder) {
                if file.ends_with(".json") {
                    files.insert((folder, id), bytes.clone());
                }
            }
            let raw = crate::packs::raw_tags(jar, folder);
            let raw: BTreeMap<_, _> =
                raw.iter().map(|(n, v)| (n.clone(), v.as_array().map_or(&[][..], Vec::as_slice))).collect();
            let known = |id: &str| files.contains_key(&(folder, id.to_owned())).then(|| id.to_owned());
            tags.insert(folder, crate::packs::resolve_tags(&raw, &known));
        }
        Definitions { files, tags, named: Mutex::default() }
    }

    /// Whether the definition `text` of an argument (an id, or written in place; already read)
    /// only reads what `situation` gives, and does not reach itself.
    pub(crate) fn check(&self, registry: &str, text: &str, situation: &str) -> Checked {
        let Some(folder) = followed(registry) else { return Ok(()) };
        let Some(name) = id(text) else {
            let chars: Vec<char> = text.chars().collect();
            let read = rc_commands::snbt::parse_argument(&mut rc_commands::reader::Reader::new(&chars, 0));
            return read.map_or(Ok(()), |v| self.judge(folder, None, &super::json(&v), situation));
        };
        let key = ((folder, name), situation.to_owned());
        if let Some(known) = self.named.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return known.clone();
        }
        let answer = match self.read(&key.0) {
            Some(v) => self.judge(folder, Some(&key.0.1), &v, situation),
            None => Ok(()),
        };
        self.named.lock().unwrap_or_else(PoisonError::into_inner).insert(key, answer.clone());
        answer
    }

    fn read(&self, of: &Definition) -> Option<Value> {
        super::parse(self.files.get(of)?).ok()?
    }

    fn judge(&self, folder: &'static str, name: Option<&str>, v: &Value, situation: &str) -> Checked {
        let mut files = HashMap::new();
        self.gather(v, &mut files);
        let path = name.map(|name| (folder, name)).into_iter().collect();
        let mut walk = Walk { files: &files, tags: &self.tags, given: given(situation), path };
        // Like a field that holds it: a list, or an id between quotes, is one too.
        walk.field(folder, v).map_err(|why| format!("{folder} {}: {why}", name.unwrap_or("[unregistered]")))
    }

    /// Reads every definition `v` may name, and those they name in turn: each text of it that is
    /// the id or the tag of one, wherever it stands.
    fn gather(&self, v: &Value, files: &mut HashMap<Definition, Value>) {
        match v {
            Value::String(s) => {
                for folder in FOLLOWED {
                    let tag = s.strip_prefix('#').and_then(id);
                    let members = tag.and_then(|tag| self.tags.get(folder)?.get(&tag));
                    let one = id(s).into_iter();
                    for name in members.into_iter().flatten().cloned().chain(one) {
                        let named = (folder, name);
                        if !files.contains_key(&named)
                            && let Some(v) = self.read(&named)
                        {
                            files.insert(named, v.clone());
                            self.gather(&v, files);
                        }
                    }
                }
            }
            Value::Array(all) => all.iter().for_each(|v| self.gather(v, files)),
            Value::Object(fields) => fields.values().for_each(|v| self.gather(v, files)),
            _ => {}
        }
    }
}

/// What the situation `kind` of a loot table gives, what it may lack included; an unknown name is
/// left out, like none at all.
fn given(kind: &str) -> u32 {
    match short(kind) {
        "empty" => 0,
        "chest" | "command_predicate" | "command_modifier" | "command_compute_default" | "selector" | "equipment"
        | "gift" | "advancement_reward" | "advancement_entity" => ORIGIN | THIS,
        "command_slot_source" => ORIGIN | CONTAINER | THIS,
        "command_compute_position" => ORIGIN | THIS | BLOCK_STATE | BLOCK_ENTITY,
        "command_compute_entity" => ORIGIN | THIS | TARGET,
        "villager_trade" => ORIGIN | THIS | EXTRA_COST,
        "fishing" | "archaeology" | "shearing" | "vault" => ORIGIN | THIS | TOOL,
        "entity" => THIS | ORIGIN | DAMAGE_SOURCE | ATTACKER | DIRECT_ATTACKER | LAST_DAMAGE_PLAYER,
        "barter" => THIS,
        "advancement_location" => THIS | ORIGIN | TOOL | BLOCK_STATE | BLOCK_ENTITY,
        "block_use" => THIS | ORIGIN | BLOCK_STATE,
        "block" => BLOCK_STATE | ORIGIN | TOOL | THIS | BLOCK_ENTITY | EXPLOSION,
        "entity_interact" => TARGET | INTERACTING | TOOL,
        "block_interact" => BLOCK_STATE | ORIGIN | BLOCK_ENTITY | INTERACTING | TOOL,
        "container_process" => BLOCK_ENTITY | BLOCK_STATE | CONTAINER | ORIGIN,
        "enchanted_damage" => THIS | ENCHANTMENT_LEVEL | ORIGIN | DAMAGE_SOURCE | DIRECT_ATTACKER | ATTACKER,
        "enchanted_item" => TOOL | ENCHANTMENT_LEVEL,
        "enchanted_location" => THIS | ENCHANTMENT_LEVEL | ORIGIN | ENCHANTMENT_ACTIVE,
        "enchanted_entity" => THIS | ENCHANTMENT_LEVEL | ORIGIN,
        "hit_block" => THIS | ENCHANTMENT_LEVEL | ORIGIN | BLOCK_STATE,
        _ => EVERYTHING,
    }
}

/// What reading `who` asks for.
fn source(who: &Value) -> u32 {
    match who.as_str() {
        Some("this") => THIS,
        Some("attacker") => ATTACKER,
        Some("direct_attacker") => DIRECT_ATTACKER,
        Some("attacking_player") => LAST_DAMAGE_PLAYER,
        Some("target_entity") => TARGET,
        Some("interacting_entity") => INTERACTING,
        Some("block_entity") => BLOCK_ENTITY,
        Some("tool") => TOOL,
        Some("container") => CONTAINER,
        // `{type: context, target}`. A storage or a fixed name asks for nothing, whatever else is
        // written with it.
        _ if kind(who) == "context" => source(&who["target"]),
        _ => 0,
    }
}

/// What an environment attribute asks for: most of them depend on the place.
fn attribute(v: &Value) -> u32 {
    let name = v["attribute"].as_str().unwrap_or("");
    if crate::env_attr::NOT_POSITIONAL.contains(&short(name)) { 0 } else { ORIGIN }
}

/// An id of the game without its namespace.
fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").or_else(|| id.strip_prefix(':')).unwrap_or(id)
}

fn kind(v: &Value) -> &str {
    v["type"].as_str().map_or("", short)
}

/// The elements of a list; none for anything else.
fn all(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// First definition of `files` that reads what its situation does not give, or that reaches itself.
/// Every file is already well formed.
pub(super) fn refusal(files: &HashMap<Definition, Value>, tags: &FolderTags) -> Option<String> {
    for ((folder, name), v) in files {
        let given = if *folder == TABLE { v["type"].as_str().map_or(EVERYTHING, given) } else { EVERYTHING };
        let mut walk = Walk { files, tags, given, path: vec![(*folder, name.as_str())] };
        if let Err(why) = walk.definition(folder, v) {
            return Some(format!("{folder} {name}: {why}"));
        }
    }
    None
}

struct Walk<'a> {
    files: &'a HashMap<Definition, Value>,
    tags: &'a FolderTags,
    given: u32,
    /// The definitions being read, each named by the one before it.
    path: Vec<(&'static str, &'a str)>,
}

impl<'a> Walk<'a> {
    fn needs(&self, what: u32) -> Checked {
        if what & !self.given == 0 { Ok(()) } else { Err("reads what its context does not give".into()) }
    }

    /// The definition `name` of the folder; `None` for a file our reader cannot read.
    fn named(&self, folder: &'static str, name: &str) -> Option<(&'a str, &'a Value)> {
        let ((_, name), v) = self.files.get_key_value(&(folder, id(name)?))?;
        Some((name, v))
    }

    fn members(&self, folder: &'static str, tag: &str) -> &'a [String] {
        let members = id(tag).and_then(|tag| self.tags.get(folder)?.get(&tag));
        members.map_or(&[], Vec::as_slice)
    }

    /// What a field holds: an id, a tag, a list, or a definition written in place.
    fn field(&mut self, folder: &'static str, v: &'a Value) -> Checked {
        match v {
            Value::Null => Ok(()),
            Value::String(s) => match s.strip_prefix('#') {
                Some(tag) => self.members(folder, tag).iter().try_for_each(|name| self.reference(folder, name)),
                None => self.reference(folder, s),
            },
            Value::Array(list) => list.iter().try_for_each(|v| self.field(folder, v)),
            _ => self.definition(folder, v),
        }
    }

    fn reference(&mut self, folder: &'static str, name: &str) -> Checked {
        let Some((name, v)) = self.named(folder, name) else { return Ok(()) };
        if self.path.contains(&(folder, name)) {
            return Err(format!("{folder} {name} reaches itself"));
        }
        self.path.push((folder, name));
        self.definition(folder, v)?;
        self.path.pop();
        Ok(())
    }

    fn definition(&mut self, folder: &'static str, v: &'a Value) -> Checked {
        match folder {
            TABLE => self.table(v),
            PREDICATE => self.condition(v),
            MODIFIER => self.modifier(v),
            SLOTS => self.slots(v),
            _ => self.number(folder, v),
        }
    }

    fn table(&mut self, v: &'a Value) -> Checked {
        for pool in all(&v["pools"]) {
            if self.passes(&pool["condition"])? {
                self.field(MODIFIER, &pool["modifier"])?;
                all(&pool["entries"]).try_for_each(|e| self.entry(e))?;
                self.field(INTS, &pool["rolls"])?;
                self.field(FLOATS, &pool["bonus_rolls"])?;
            }
        }
        self.field(MODIFIER, &v["modifier"])
    }

    /// Only the modifier of an entry that groups others is guarded by its condition.
    fn entry(&mut self, v: &'a Value) -> Checked {
        let passes = self.passes(&v["condition"])?;
        if passes || !matches!(kind(v), "alternatives" | "sequence" | "group") {
            self.field(MODIFIER, &v["modifier"])?;
        }
        match kind(v) {
            "alternatives" | "sequence" | "group" => all(&v["children"]).try_for_each(|e| self.entry(e)),
            "loot_table" => self.field(TABLE, &v["value"]),
            "slots" => self.field(SLOTS, &v["slot_source"]),
            _ => Ok(()),
        }
    }

    fn slots(&mut self, v: &'a Value) -> Checked {
        match kind(v) {
            "group" => self.field(SLOTS, &v["terms"]),
            "slot_range" if v["source"].is_null() => self.needs(CONTAINER),
            "slot_range" => self.needs(source(&v["source"])),
            _ => self.field(SLOTS, &v["slot_source"]),
        }
    }

    fn modifier(&mut self, v: &'a Value) -> Checked {
        if !self.passes(&v["condition"])? {
            return Ok(());
        }
        // In a command, a boolean is a number.
        let extra_cost = match &v["include_additional_cost_component"] {
            Value::Bool(true) => EXTRA_COST,
            Value::Number(n) if n.as_f64().is_some_and(|n| n as i64 as i8 != 0) => EXTRA_COST,
            _ => 0,
        };
        match kind(v) {
            "apply_bonus" => self.needs(TOOL),
            "copy_state" => self.needs(BLOCK_STATE),
            "copy_components" | "copy_custom_data" | "copy_name" => self.needs(source(&v["source"])),
            "enchant_randomly" => self.needs(extra_cost),
            "enchant_with_levels" => {
                self.needs(extra_cost)?;
                self.field(INTS, &v["levels"])
            }
            "enchanted_count_increase" => {
                self.needs(ATTACKER)?;
                self.field(FLOATS, &v["count"])
            }
            "exploration_map" => self.needs(ORIGIN),
            "fill_player_head" | "set_lore" | "set_name" => self.needs(source(&v["entity"])),
            "filtered" => {
                self.field(MODIFIER, &v["on_pass"])?;
                self.field(MODIFIER, &v["on_fail"])
            }
            "limit_count" => self.limits(INTS, &v["limit"]),
            "modify_contents" => self.field(MODIFIER, &v["modifier"]),
            "sequence" => self.field(MODIFIER, &v["functions"]),
            "set_attributes" => all(&v["modifiers"]).try_for_each(|m| self.field(FLOATS, &m["amount"])),
            "set_contents" => all(&v["entries"]).try_for_each(|e| self.entry(e)),
            "set_count" => self.field(INTS, &v["count"]),
            "set_custom_model_data" => {
                self.field(FLOATS, &v["floats"]["values"])?;
                // A colour written as three numbers is not a provider.
                all(&v["colors"]["values"]).filter(|c| !c.is_array()).try_for_each(|c| self.field(INTS, c))
            }
            "set_damage" => self.field(FLOATS, &v["damage"]),
            "set_enchantments" => {
                let levels = v["enchantments"].as_object();
                levels.into_iter().flat_map(|l| l.values()).try_for_each(|level| self.field(INTS, level))
            }
            "set_ominous_bottle_amplifier" => self.field(INTS, &v["amplifier"]),
            "set_random_dyes" => self.field(INTS, &v["number_of_dyes"]),
            "set_stew_effect" => all(&v["effects"]).try_for_each(|e| self.field(INTS, &e["duration"])),
            _ => Ok(()),
        }
    }

    fn number(&mut self, folder: &'static str, v: &'a Value) -> Checked {
        match kind(v) {
            "conditional" => {
                self.field(PREDICATE, &v["condition"])?;
                let met = self.known(&v["condition"]);
                if met != Some(false) {
                    self.field(folder, &v["on_true"])?;
                }
                if met != Some(true) {
                    self.field(folder, &v["on_false"])?;
                }
                Ok(())
            }
            "number_dispatcher" => {
                for case in all(&v["cases"]) {
                    if self.passes(&case["condition"])? {
                        self.field(folder, &case["value"])?;
                    }
                }
                self.field(folder, &v["default"])
            }
            "weighted_list" => all(&v["distribution"]).try_for_each(|c| self.field(folder, &c["data"])),
            "storage" => self.field(folder, &v["fallback"]),
            "score" => {
                self.needs(source(&v["target"]))?;
                self.field(folder, &v["fallback"])
            }
            "environment_attribute" => self.needs(attribute(v)),
            "enchantment_level" => self.needs(ENCHANTMENT_LEVEL),
            "from_int" => self.field(INTS, &v["input"]),
            "from_float" => self.field(FLOATS, &v["input"]),
            "binomial" => {
                self.field(INTS, &v["n"])?;
                self.field(FLOATS, &v["p"])
            }
            "constant" => Ok(()),
            _ => ["input", "inputs", "left", "right", "base", "exponent", "min", "max"]
                .iter()
                .try_for_each(|field| self.field(folder, &v[*field])),
        }
    }

    /// `{min, max}`, or a value alone.
    fn limits(&mut self, folder: &'static str, v: &'a Value) -> Checked {
        if v.is_object() && v["type"].is_null() {
            self.field(folder, &v["min"])?;
            self.field(folder, &v["max"])
        } else {
            self.field(folder, v)
        }
    }

    /// A condition that asks for a missing thing is no fault: it is never met.
    fn condition(&mut self, v: &'a Value) -> Checked {
        match kind(v) {
            "all_of" | "any_of" => self.field(PREDICATE, &v["terms"]),
            "inverted" => self.field(PREDICATE, &v["term"]),
            "entity_scores" => {
                let scores = v["scores"].as_object();
                scores.into_iter().flat_map(|s| s.values()).try_for_each(|range| self.limits(INTS, range))
            }
            "float_value_check" => {
                self.field(FLOATS, &v["value"])?;
                self.limits(FLOATS, &v["test"])
            }
            "int_value_check" => {
                self.field(INTS, &v["value"])?;
                self.limits(INTS, &v["test"])
            }
            "time_check" => self.limits(INTS, &v["value"]),
            _ => Ok(()),
        }
    }

    /// Checks a condition; false if it is never met here.
    fn passes(&mut self, v: &'a Value) -> Result<bool, String> {
        self.field(PREDICATE, v)?;
        Ok(v.is_null() || self.known(v) != Some(false))
    }

    /// The answer of a condition when the situation alone settles it. The condition is already
    /// checked: it does not reach itself.
    fn known(&self, v: &'a Value) -> Option<bool> {
        if let Some(name) = v.as_str() {
            return self.known(self.named(PREDICATE, name)?.1);
        }
        let asked = match kind(v) {
            "all_of" => {
                let terms = self.terms(&v["terms"]);
                return if terms.contains(&Some(false)) {
                    Some(false)
                } else {
                    (!terms.contains(&None)).then_some(true)
                };
            }
            "any_of" => {
                let terms = self.terms(&v["terms"]);
                return if terms.contains(&Some(true)) { Some(true) } else { (!terms.contains(&None)).then_some(false) };
            }
            "inverted" => return self.known(&v["term"]).map(|met| !met),
            "survives_explosion" => return (self.given & EXPLOSION == 0).then_some(true),
            "damage_source_properties" => ORIGIN | DAMAGE_SOURCE,
            "enchantment_active_check" => ENCHANTMENT_ACTIVE,
            "entity_scores" | "entity_properties" => source(&v["entity"]),
            "environment_attribute_check" => attribute(v),
            "location_check" => ORIGIN,
            "killed_by_player" => LAST_DAMAGE_PLAYER,
            "match_block" => {
                let set = |field: &str| v[field].as_object().is_some_and(|o| !o.is_empty());
                let holds = !v["nbt"].is_null() || set("components") || set("predicates");
                if holds { BLOCK_STATE | BLOCK_ENTITY } else { BLOCK_STATE }
            }
            "match_tool" => TOOL,
            _ => 0,
        };
        (asked & !self.given != 0).then_some(false)
    }

    fn terms(&self, v: &'a Value) -> Vec<Option<bool>> {
        match v.as_str().and_then(|s| s.strip_prefix('#')) {
            Some(tag) => {
                let of = |name: &String| self.known(self.named(PREDICATE, name)?.1);
                self.members(PREDICATE, tag).iter().map(of).collect()
            }
            None if v.is_array() => all(v).map(|term| self.known(term)).collect(),
            None => vec![self.known(v)],
        }
    }
}
