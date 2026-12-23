//! What a data reload refuses. The game reads eight folders of the pack stack again (loot tables,
//! predicates, number providers, item modifiers, slot sources, advancements, recipes) and keeps
//! nothing of the reload when a single file of them is wrong: unreadable JSON, a missing field, an
//! unknown type, item or tag, a definition that names one the stack does not hold, or that
//! reaches itself. The files are only checked here, against the fields the game reads; their
//! content is loaded where it is used.
//!
//! Never refused although the game may: what is inside item components, texts, entity and
//! location predicates, NBT paths and level-based amounts (their presence is checked, not their
//! content).

use hashbrown::{HashMap, HashSet};
use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::registries::{Jar, Tags};

/// What a field holds.
enum Kind {
    /// Anything: not checked further.
    Any,
    Object,
    Number,
    /// Size of an item stack: 1 to 99.
    Count,
    Bool,
    Text,
    /// A text shown to the player.
    Message,
    /// One of these words.
    Word(&'static [&'static str]),
    /// An item other than air, by its id.
    Item,
    /// An item id alone, or `{id, count, components}`.
    Stack,
    /// Like `Stack`, the id being optional.
    Transmuted,
    /// An item, a list of items or an item tag, not an empty list.
    Ingredient,
    /// The entry of a registry, by its id.
    Entry(&'static str),
    /// Entries of a registry: one, a list, or a tag.
    Entries(&'static str),
    /// A definition of the folder: its id, or written in place.
    One(&'static str),
    /// Definitions of the folder: one, a list, or a tag.
    Several(&'static str),
    /// An entry of a loot table.
    LootEntry,
    List(&'static Kind),
    /// `[{data, weight}]`, not empty.
    Weighted(&'static Kind),
    /// Every value of an object; its keys are entries of the registry, if one is named.
    Values(&'static str, &'static Kind),
    Fields(&'static [Field]),
    /// A number provider, or `{min, max}`.
    Range(&'static Kind, &'static [Field]),
}

/// Field name, required, what it holds.
type Field = (&'static str, bool, Kind);
/// Fields by type; the types of a line, separated by spaces, share the same ones.
type Types = &'static [(&'static str, &'static [Field])];

const TABLE: &str = "loot_table";
const PREDICATE: &str = "predicate";
const FLOATS: &str = "context_float_provider";
const INTS: &str = "context_int_provider";
const MODIFIER: &str = "item_modifier";
const SLOTS: &str = "slot_source";
const ADVANCEMENT: &str = "advancement";
const RECIPE: &str = "recipe";
/// The folders read again on a reload.
const FOLDERS: [&str; 8] = [TABLE, PREDICATE, FLOATS, INTS, MODIFIER, SLOTS, ADVANCEMENT, RECIPE];

const COMPONENT: &str = "minecraft:data_component_type";
const ITEM: &str = "minecraft:item";
const BLOCK: &str = "minecraft:block";
const ENCHANTMENT: &str = "minecraft:enchantment";
const POTION: &str = "minecraft:potion";

const fn req(name: &'static str, kind: Kind) -> Field {
    (name, true, kind)
}

const fn opt(name: &'static str, kind: Kind) -> Field {
    (name, false, kind)
}

const FLOAT: Kind = Kind::One(FLOATS);
const INT: Kind = Kind::One(INTS);
const CONDITION: Kind = Kind::One(PREDICATE);
const MODIFIED: Kind = Kind::One(MODIFIER);
const INT_LIMITS: &[Field] = &[opt("min", INT), opt("max", INT)];
const FLOAT_LIMITS: &[Field] = &[opt("min", FLOAT), opt("max", FLOAT)];
const INT_RANGE: Kind = Kind::Range(&INT, INT_LIMITS);
const ITEM_FILTER: Kind = Kind::Fields(&[opt("items", Kind::Entries(ITEM)), opt("components", Kind::Object)]);

const LOOT_TABLE: &[Field] = &[
    opt("random_sequence", Kind::Text),
    opt(
        "pools",
        Kind::List(&Kind::Fields(&[
            req("entries", Kind::List(&Kind::LootEntry)),
            req("rolls", INT),
            opt("bonus_rolls", FLOAT),
            opt("condition", CONDITION),
            opt("modifier", MODIFIED),
        ])),
    ),
    opt("modifier", MODIFIED),
];

/// Fields of every loot entry.
const LOOT_ENTRY: &[Field] = &[opt("condition", CONDITION), opt("modifier", MODIFIED)];
const LOOT_ENTRIES: Types = &[
    ("item", &[req("name", Kind::Item)]),
    ("loot_table", &[req("value", Kind::Several(TABLE))]),
    ("tag", &[req("items", Kind::Entries(ITEM))]),
    ("dynamic", &[req("name", Kind::Text)]),
    ("slots", &[req("slot_source", Kind::One(SLOTS))]),
    ("item loot_table tag dynamic slots empty", &[opt("weight", Kind::Number), opt("quality", Kind::Number)]),
    ("alternatives sequence group", &[opt("children", Kind::List(&Kind::LootEntry))]),
];

const CONDITIONS: Types = &[
    ("all_of any_of", &[req("terms", Kind::Several(PREDICATE))]),
    ("inverted", &[req("term", CONDITION)]),
    ("damage_source_properties location_check", &[opt("predicate", Kind::Object)]),
    ("enchantment_active_check", &[req("active", Kind::Bool)]),
    ("entity_properties", &[req("entity", Kind::Text), opt("predicate", Kind::Object)]),
    ("entity_scores", &[req("scores", Kind::Values("", &INT_RANGE)), req("entity", Kind::Text)]),
    ("environment_attribute_check", &[req("attribute", Kind::Text), req("value", Kind::Any)]),
    ("float_value_check", &[req("value", FLOAT), req("test", Kind::Range(&FLOAT, FLOAT_LIMITS))]),
    ("int_value_check", &[req("value", INT), req("test", INT_RANGE)]),
    ("match_block", &[opt("blocks", Kind::Entries(BLOCK))]),
    ("match_tool", &[opt("predicate", ITEM_FILTER)]),
    ("random_chance", &[req("chance", FLOAT)]),
    (
        "random_chance_with_enchanted_bonus",
        &[
            req("unenchanted_chance", Kind::Number),
            req("enchanted_chance", Kind::Any),
            req("enchantment", Kind::Entry(ENCHANTMENT)),
        ],
    ),
    ("table_bonus", &[req("enchantment", Kind::Entry(ENCHANTMENT)), req("chances", Kind::List(&Kind::Number))]),
    ("time_check", &[req("clock", Kind::Text), opt("period", Kind::Number), req("value", INT_RANGE)]),
    ("weather_check", &[opt("raining", Kind::Bool), opt("thundering", Kind::Bool)]),
];

const FLOAT_PROVIDERS: Types = &[
    ("constant", &[req("value", Kind::Number)]),
    ("abs ceil cos floor negate round sin sqrt truncate", &[req("input", FLOAT)]),
    ("from_int", &[req("input", INT)]),
    ("add avg length max min mul", &[req("inputs", Kind::Several(FLOATS))]),
    ("div mod sub", &[req("left", FLOAT), req("right", FLOAT)]),
    ("pow", &[req("base", FLOAT), req("exponent", FLOAT)]),
    ("uniform", &[req("min", FLOAT), req("max", FLOAT)]),
    ("conditional", &[req("condition", CONDITION), req("on_true", FLOAT), opt("on_false", FLOAT)]),
    (
        "number_dispatcher",
        &[
            req("cases", Kind::List(&Kind::Fields(&[req("condition", CONDITION), req("value", FLOAT)]))),
            opt("default", FLOAT),
        ],
    ),
    ("weighted_list", &[req("distribution", Kind::Weighted(&FLOAT))]),
    ("storage", &[req("storage", Kind::Text), req("path", Kind::Text), opt("fallback", FLOAT)]),
    ("environment_attribute", &[req("attribute", Kind::Text)]),
    ("enchantment_level", &[req("amount", Kind::Any)]),
];

const INT_PROVIDERS: Types = &[
    ("constant", &[req("value", Kind::Number)]),
    ("abs negate", &[req("input", INT)]),
    ("from_float", &[req("input", FLOAT)]),
    ("add avg max min mul", &[req("inputs", Kind::Several(INTS))]),
    ("div floor_div floor_mod mod sub", &[req("left", INT), req("right", INT)]),
    ("pow", &[req("base", INT), req("exponent", INT)]),
    ("uniform", &[req("min", INT), req("max", INT)]),
    ("binomial", &[req("n", INT), req("p", FLOAT)]),
    ("conditional", &[req("condition", CONDITION), req("on_true", INT), opt("on_false", INT)]),
    (
        "number_dispatcher",
        &[
            req("cases", Kind::List(&Kind::Fields(&[req("condition", CONDITION), req("value", INT)]))),
            opt("default", INT),
        ],
    ),
    ("weighted_list", &[req("distribution", Kind::Weighted(&INT))]),
    ("storage", &[req("storage", Kind::Text), req("path", Kind::Text), opt("fallback", INT)]),
    ("score", &[req("target", Kind::Any), req("score", Kind::Text), opt("fallback", INT)]),
    ("environment_attribute", &[req("attribute", Kind::Text)]),
];

const SLOT_SOURCES: Types = &[
    ("group", &[req("terms", Kind::Several(SLOTS))]),
    ("filtered limit_slots contents", &[req("slot_source", Kind::One(SLOTS))]),
    ("filtered", &[req("item_filter", ITEM_FILTER)]),
    ("limit_slots", &[req("limit", Kind::Number)]),
    ("contents", &[req("component", Kind::Entry(COMPONENT))]),
    ("slot_range", &[opt("source", Kind::Text), req("slots", Kind::Text)]),
];

const LIST_MODE: Kind = Kind::Word(&["append", "insert", "replace_all", "replace_section"]);
const MODIFIERS: Types = &[
    (
        "apply_bonus",
        &[
            req("enchantment", Kind::Entry(ENCHANTMENT)),
            req("formula", Kind::Word(&["binomial_with_bonus_count", "ore_drops", "uniform_bonus_count"])),
        ],
    ),
    (
        "copy_components",
        &[
            req("source", Kind::Text),
            opt("include", Kind::List(&Kind::Entry(COMPONENT))),
            opt("exclude", Kind::List(&Kind::Entry(COMPONENT))),
        ],
    ),
    (
        "copy_custom_data",
        &[
            req("source", Kind::Any),
            req(
                "ops",
                Kind::List(&Kind::Fields(&[
                    req("source", Kind::Text),
                    req("target", Kind::Text),
                    req("op", Kind::Text),
                ])),
            ),
        ],
    ),
    ("copy_name", &[req("source", Kind::Text)]),
    ("copy_state", &[req("block", Kind::Entry(BLOCK)), req("properties", Kind::List(&Kind::Text))]),
    ("enchant_randomly", &[opt("options", Kind::Entries(ENCHANTMENT)), opt("only_compatible", Kind::Bool)]),
    ("enchant_with_levels", &[req("levels", INT), opt("options", Kind::Entries(ENCHANTMENT))]),
    (
        "enchanted_count_increase",
        &[req("enchantment", Kind::Entry(ENCHANTMENT)), req("count", FLOAT), opt("limit", Kind::Number)],
    ),
    (
        "exploration_map",
        &[
            req("destination", Kind::Any),
            opt("decoration", Kind::Entry("minecraft:map_decoration_type")),
            opt("zoom", Kind::Number),
            opt("search_radius", Kind::Number),
            opt("skip_existing_chunks", Kind::Bool),
        ],
    ),
    ("fill_player_head", &[req("entity", Kind::Text)]),
    ("filtered", &[req("item_filter", ITEM_FILTER), opt("on_pass", MODIFIED), opt("on_fail", MODIFIED)]),
    ("furnace_smelt", &[opt("use_input_count", Kind::Bool)]),
    ("limit_count", &[req("limit", Kind::Fields(INT_LIMITS))]),
    ("modify_contents", &[req("component", Kind::Entry(COMPONENT)), req("modifier", MODIFIED)]),
    ("sequence", &[req("functions", Kind::Several(MODIFIER))]),
    (
        "set_attributes",
        &[
            req(
                "modifiers",
                Kind::List(&Kind::Fields(&[
                    req("id", Kind::Text),
                    req("attribute", Kind::Entry("minecraft:attribute")),
                    req("operation", Kind::Word(&["add_value", "add_multiplied_base", "add_multiplied_total"])),
                    req("amount", FLOAT),
                    req("slot", Kind::Any),
                ])),
            ),
            opt("replace", Kind::Bool),
        ],
    ),
    ("set_banner_pattern", &[req("patterns", Kind::Any), req("append", Kind::Bool)]),
    ("set_book_cover", &[opt("author", Kind::Text), opt("generation", Kind::Number)]),
    ("set_components", &[req("components", Kind::Object)]),
    ("set_contents", &[req("component", Kind::Entry(COMPONENT)), req("entries", Kind::List(&Kind::LootEntry))]),
    ("set_count", &[req("count", INT), opt("add", Kind::Bool)]),
    ("set_custom_data", &[req("tag", Kind::Any)]),
    ("set_damage", &[req("damage", FLOAT), opt("add", Kind::Bool)]),
    ("set_enchantments", &[opt("enchantments", Kind::Values(ENCHANTMENT, &INT)), opt("add", Kind::Bool)]),
    ("set_instrument", &[req("options", Kind::Entries("minecraft:instrument"))]),
    ("set_item", &[req("item", Kind::Item)]),
    ("set_loot_table", &[req("loot_table_id", Kind::Text), opt("seed", Kind::Number)]),
    ("set_lore", &[req("lore", Kind::List(&Kind::Message)), req("mode", LIST_MODE)]),
    ("set_name", &[opt("name", Kind::Message), opt("target", Kind::Word(&["custom_name", "item_name"]))]),
    ("set_ominous_bottle_amplifier", &[req("amplifier", INT)]),
    ("set_potion", &[req("id", Kind::Entry(POTION))]),
    ("set_random_dyes", &[req("number_of_dyes", INT)]),
    ("set_random_potion", &[opt("options", Kind::Entries(POTION))]),
    (
        "set_stew_effect",
        &[opt(
            "effects",
            Kind::List(&Kind::Fields(&[req("type", Kind::Entry("minecraft:mob_effect")), req("duration", INT)])),
        )],
    ),
    ("set_writable_book_pages set_written_book_pages", &[req("pages", Kind::Any), req("mode", LIST_MODE)]),
    ("toggle_tooltips", &[req("toggles", Kind::Values(COMPONENT, &Kind::Bool))]),
];

const COOKING: Kind = Kind::Word(&["food", "blocks", "misc"]);
const CRAFTING: Kind = Kind::Word(&["building", "redstone", "equipment", "misc"]);
const BREWED: Kind = Kind::Fields(&[req("item", Kind::Ingredient)]);
const RECIPES: Types = &[
    ("crafting_shaped", &[req("key", Kind::Values("", &Kind::Ingredient)), req("pattern", Kind::List(&Kind::Text))]),
    ("crafting_shapeless", &[req("ingredients", Kind::List(&Kind::Ingredient))]),
    ("crafting_shaped crafting_shapeless", &[opt("category", CRAFTING), opt("group", Kind::Text)]),
    (
        "blasting campfire_cooking smelting smoking",
        &[
            req("ingredient", Kind::Ingredient),
            req("cookingtime", Kind::Number),
            opt("experience", Kind::Number),
            opt("category", COOKING),
            opt("group", Kind::Text),
        ],
    ),
    ("stonecutting", &[req("ingredient", Kind::Ingredient)]),
    (
        "smithing_transform",
        &[opt("template", Kind::Ingredient), req("base", Kind::Ingredient), opt("addition", Kind::Ingredient)],
    ),
    (
        "smithing_trim",
        &[
            req("template", Kind::Ingredient),
            req("base", Kind::Ingredient),
            req("addition", Kind::Ingredient),
            req("pattern", Kind::Entry("minecraft:trim_pattern")),
        ],
    ),
    ("crafting_transmute", &[req("input", Kind::Ingredient), req("material", Kind::Ingredient)]),
    ("brewing", &[req("input", BREWED), req("reagent", BREWED), req("output", Kind::Stack)]),
    (
        "crafting_decorated_pot",
        &[
            req("back", Kind::Ingredient),
            req("left", Kind::Ingredient),
            req("right", Kind::Ingredient),
            req("front", Kind::Ingredient),
        ],
    ),
    (
        "crafting_dye crafting_special_firework_star_fade",
        &[req("target", Kind::Ingredient), req("dye", Kind::Ingredient)],
    ),
    (
        "crafting_imbue crafting_special_bookcloning",
        &[req("source", Kind::Ingredient), req("material", Kind::Ingredient)],
    ),
    ("crafting_special_bannerduplicate", &[req("banner", Kind::Ingredient)]),
    (
        "crafting_special_firework_rocket",
        &[req("shell", Kind::Ingredient), req("fuel", Kind::Ingredient), req("star", Kind::Ingredient)],
    ),
    (
        "crafting_special_firework_star",
        &[
            req("shapes", Kind::Values("", &Kind::Ingredient)),
            req("trail", Kind::Ingredient),
            req("twinkle", Kind::Ingredient),
            req("fuel", Kind::Ingredient),
            req("dye", Kind::Ingredient),
        ],
    ),
    ("crafting_special_mapextending", &[req("map", Kind::Ingredient), req("material", Kind::Ingredient)]),
    ("crafting_special_shielddecoration", &[req("banner", Kind::Ingredient), req("target", Kind::Ingredient)]),
    ("crafting_transmute crafting_special_mapextending", &[req("result", Kind::Transmuted)]),
    (
        "crafting_shaped crafting_shapeless blasting campfire_cooking smelting smoking stonecutting \
         smithing_transform crafting_decorated_pot crafting_dye crafting_imbue crafting_special_bookcloning \
         crafting_special_bannerduplicate crafting_special_firework_rocket crafting_special_firework_star \
         crafting_special_firework_star_fade crafting_special_shielddecoration",
        &[req("result", Kind::Stack)],
    ),
];

const ADVANCEMENTS: &[Field] = &[
    opt("parent", Kind::Text),
    opt(
        "display",
        Kind::Fields(&[
            req("icon", Kind::Stack),
            req("title", Kind::Message),
            req("description", Kind::Message),
            opt("background", Kind::Text),
            opt("frame", Kind::Word(&["task", "challenge", "goal"])),
            opt("show_toast", Kind::Bool),
            opt("announce_to_chat", Kind::Bool),
            opt("hidden", Kind::Bool),
        ]),
    ),
    opt(
        "rewards",
        Kind::Fields(&[
            opt("experience", Kind::Number),
            opt("loot", Kind::Several(TABLE)),
            opt("recipes", Kind::List(&Kind::Text)),
            opt("function", Kind::Text),
        ]),
    ),
    req("criteria", Kind::Values("", &Kind::Object)),
    opt("requirements", Kind::List(&Kind::List(&Kind::Text))),
    opt("sends_telemetry_event", Kind::Bool),
];

/// Conditions of the criteria, by trigger; every trigger but `impossible` also reads `player`.
const TRIGGERS: Types = &[
    (
        "any_block_use default_block_use allay_drop_item_on_block item_used_on_block placed_block",
        &[opt("location", CONDITION)],
    ),
    ("bee_nest_destroyed enter_block slide_down_block", &[opt("blocks", Kind::Entries(BLOCK))]),
    ("bred_animals", &[opt("parent", CONDITION), opt("partner", CONDITION), opt("child", CONDITION)]),
    ("changed_dimension", &[opt("from", Kind::Text), opt("to", Kind::Text)]),
    ("channeled_lightning killed_by_arrow", &[opt("victims", Kind::List(&CONDITION))]),
    (
        "bee_nest_destroyed consume_item enchanted_item filled_bucket fishing_rod_hooked item_durability_changed \
         player_interacted_with_entity player_sheared_equipment shot_crossbow thrown_item_picked_up_by_entity \
         thrown_item_picked_up_by_player used_totem using_item villager_trade",
        &[opt("item", ITEM_FILTER)],
    ),
    (
        "entity_killed_player fishing_rod_hooked kill_mob_near_sculk_catalyst player_hurt_entity \
         player_interacted_with_entity player_killed_entity player_sheared_equipment summoned_entity tame_animal \
         thrown_item_picked_up_by_entity thrown_item_picked_up_by_player",
        &[opt("entity", CONDITION)],
    ),
    ("cured_zombie_villager", &[opt("zombie", CONDITION), opt("villager", CONDITION)]),
    ("effects_changed", &[opt("source", CONDITION)]),
    ("fall_after_explosion", &[opt("cause", CONDITION)]),
    ("fishing_rod_hooked", &[opt("rod", ITEM_FILTER)]),
    ("inventory_changed", &[opt("items", Kind::List(&ITEM_FILTER))]),
    ("killed_by_arrow", &[opt("fired_from_weapon", ITEM_FILTER)]),
    ("lightning_strike", &[opt("lightning", CONDITION), opt("bystander", CONDITION)]),
    ("player_generates_container_loot", &[req("loot_tables", Kind::Several(TABLE))]),
    ("crafter_recipe_crafted recipe_crafted recipe_unlocked", &[req("recipes", Kind::Several(RECIPE))]),
    ("crafter_recipe_crafted recipe_crafted", &[opt("ingredients", Kind::List(&ITEM_FILTER))]),
    ("target_hit", &[opt("projectile", CONDITION)]),
    ("villager_trade", &[opt("villager", CONDITION)]),
];

/// The reason of a refusal.
type Checked = Result<(), String>;
/// A definition: its folder and its id.
type Definition = (&'static str, String);

struct Check<'a> {
    data: &'a rc_data::VersionData,
    /// Registries frozen when the world opened.
    synced: &'a [(String, Vec<String>)],
    /// Names of the tags of the new stack, by registry.
    tags: HashMap<&'a str, HashSet<&'a str>>,
    /// Ids of the definitions of the new stack, by folder.
    ids: HashMap<&'static str, HashSet<String>>,
    /// Tags of the folders read again: tag → ids.
    folder_tags: HashMap<&'static str, BTreeMap<String, Vec<String>>>,
    /// Definitions named by the one being checked.
    named: Vec<Definition>,
}

/// The first reason to refuse the pack stack `jar` on a reload, if any. `synced` and `tags`: the
/// registries frozen when the world opened and the tags of the new stack.
pub(crate) fn refusal(
    jar: &Jar,
    data: &rc_data::VersionData,
    synced: &[(String, Vec<String>)],
    tags: &Tags,
) -> Option<String> {
    let tags = tags.iter().map(|(r, t)| (r.as_str(), t.iter().map(|(n, _)| n.as_str()).collect())).collect();
    let mut check = Check { data, synced, tags, ids: HashMap::new(), folder_tags: HashMap::new(), named: Vec::new() };
    let mut files = Vec::new();
    for folder in FOLDERS {
        let mut here = jar.resources_in(folder);
        here.retain(|(_, file, _)| file.ends_with(".json"));
        check.ids.insert(folder, here.iter().map(|(id, ..)| id.clone()).collect());
        if let Err(why) = check.read_tags(jar, folder) {
            return Some(why);
        }
        files.extend(here.into_iter().map(|(id, _, bytes)| ((folder, id), bytes)));
    }
    let mut names: HashMap<Definition, Vec<Definition>> = HashMap::with_capacity(files.len());
    for ((folder, id), bytes) in files {
        if let Err(why) = parse(bytes).and_then(|v| v.map_or(Ok(()), |v| check.file(folder, &v))) {
            return Some(format!("{folder} {id}: {why}"));
        }
        names.insert((folder, id), std::mem::take(&mut check.named));
    }
    reaches_itself(&names).map(|(folder, id)| format!("{folder} {id}: reaches itself"))
}

/// The JSON of a file; `None` for one the game reads and our reader cannot (a number too large, a
/// half surrogate, a very deep nesting): not checked.
fn parse(bytes: &[u8]) -> Result<Option<Value>, String> {
    let text = String::from_utf8_lossy(bytes);
    match serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)) {
        Ok(v) => Ok(Some(v)),
        Err(e) => {
            let why = e.to_string();
            let ours = ["number out of range", "recursion limit", "surrogate", "hex escape"];
            if ours.iter().any(|o| why.contains(o)) { Ok(None) } else { Err(why) }
        }
    }
}

/// A definition that names itself, directly or through others.
fn reaches_itself(names: &HashMap<Definition, Vec<Definition>>) -> Option<&Definition> {
    // Definitions already followed to their end.
    let mut done: HashSet<&Definition> = HashSet::new();
    for start in names.keys() {
        let mut path: Vec<(&Definition, usize)> = vec![(start, 0)];
        while let Some((at, next)) = path.last_mut() {
            let at = *at;
            let Some(named) = names.get(at).and_then(|named| named.get(*next)) else {
                done.insert(at);
                path.pop();
                continue;
            };
            *next += 1;
            if path.iter().any(|(on_path, _)| *on_path == named) {
                return Some(named);
            }
            if !done.contains(named) {
                path.push((named, 0));
            }
        }
    }
    None
}

/// The id `s` with its namespace, if it is one.
fn id(s: &str) -> Option<String> {
    let (ns, path) = s.split_once(':').unwrap_or(("", s));
    let common = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
    let ns = if ns.is_empty() { "minecraft" } else { ns };
    (ns.bytes().all(common) && path.bytes().all(|c| common(c) || c == b'/')).then(|| format!("{ns}:{path}"))
}

fn text(v: &Value) -> Result<&str, String> {
    v.as_str().ok_or_else(|| "not a string".into())
}

fn object(v: &Value) -> Result<&Map<String, Value>, String> {
    v.as_object().ok_or_else(|| "not an object".into())
}

fn list(v: &Value) -> Result<&[Value], String> {
    v.as_array().map(Vec::as_slice).ok_or_else(|| "not a list".into())
}

/// The value of a field; one written `null` is missing, like in the game.
fn field<'v>(v: &'v Map<String, Value>, name: &str) -> Option<&'v Value> {
    v.get(name).filter(|v| !v.is_null())
}

impl Check<'_> {
    /// Tags of a folder read again. A tag requiring a definition the stack does not hold refuses
    /// the reload; the other mistakes only leave the tag out.
    fn read_tags(&mut self, jar: &Jar, folder: &'static str) -> Checked {
        let raw = crate::packs::raw_tags(jar, folder);
        let ids = &self.ids[folder];
        for (tag, values) in &raw {
            for value in values.as_array().into_iter().flatten() {
                let optional = value.get("required").and_then(Value::as_bool) == Some(false);
                let Some(entry) = value.as_str().or_else(|| value.get("id")?.as_str()) else { continue };
                // The entry of a nested tag (`#…`) is not an id.
                if !optional && id(entry).is_some_and(|entry| !ids.contains(&entry)) {
                    return Err(format!("tag {folder} {tag}: {entry} does not exist"));
                }
            }
        }
        let raw = raw.iter().map(|(n, v)| (n.clone(), v.as_array().map_or(&[][..], Vec::as_slice))).collect();
        let tags = crate::packs::resolve_tags(&raw, &|id| ids.get(id).cloned());
        self.folder_tags.insert(folder, tags);
        Ok(())
    }

    fn file(&mut self, folder: &'static str, v: &Value) -> Checked {
        match folder {
            // A file holds one modifier, or one source: a list is only written in place.
            MODIFIER | SLOTS => self.typed(folder, v),
            ADVANCEMENT => self.advancement(object(v)?),
            _ => self.in_place(folder, v),
        }
    }

    /// A definition written in place.
    fn in_place(&mut self, folder: &'static str, v: &Value) -> Checked {
        match folder {
            TABLE => self.fields(object(v)?, LOOT_TABLE),
            FLOATS | INTS if v.is_number() || v.is_boolean() => Ok(()),
            MODIFIER | SLOTS if v.is_array() || v.as_str().is_some_and(|s| s.starts_with('#')) => {
                self.several(folder, v)
            }
            _ => self.typed(folder, v),
        }
    }

    /// `{type, …}`.
    fn typed(&mut self, folder: &'static str, v: &Value) -> Checked {
        let v = object(v)?;
        let (registry, types) = match folder {
            PREDICATE => ("minecraft:loot_condition_type", CONDITIONS),
            FLOATS => ("minecraft:context_float_provider_type", FLOAT_PROVIDERS),
            INTS => ("minecraft:context_int_provider_type", INT_PROVIDERS),
            MODIFIER => ("minecraft:loot_function_type", MODIFIERS),
            SLOTS => ("minecraft:slot_source_type", SLOT_SOURCES),
            _ => ("minecraft:recipe_serializer", RECIPES),
        };
        let kind = self.fields_of_type(v, "type", v, registry, types)?;
        match (folder, kind.as_str()) {
            (MODIFIER, _) => self.fields(v, &[opt("condition", CONDITION)]),
            (RECIPE, "crafting_shaped") => pattern(v),
            (RECIPE, "crafting_shapeless") => match list(&v["ingredients"])?.len() {
                1..=9 => Ok(()),
                n => Err(format!("{n} ingredients")),
            },
            _ => Ok(()),
        }
    }

    /// Checks `fields` against the type named by the field `key` of `v`; returns the type.
    fn fields_of_type(
        &mut self,
        v: &Map<String, Value>,
        key: &str,
        fields: &Map<String, Value>,
        registry: &str,
        types: Types,
    ) -> Result<String, String> {
        let written = text(field(v, key).ok_or_else(|| format!("no {key}"))?)?;
        self.entry(registry, written)?;
        let name = id(written).unwrap_or_default();
        let name = name.strip_prefix("minecraft:").unwrap_or(&name).to_owned();
        for (_, of_type) in types.iter().filter(|(names, _)| names.split_whitespace().any(|n| n == name)) {
            self.fields(fields, of_type)?;
        }
        Ok(name)
    }

    fn fields(&mut self, v: &Map<String, Value>, fields: &[Field]) -> Checked {
        for (name, required, kind) in fields {
            match field(v, name) {
                Some(value) => self.kind(kind, value).map_err(|why| format!("{name}: {why}"))?,
                None if *required => return Err(format!("no {name}")),
                None => {}
            }
        }
        Ok(())
    }

    fn kind(&mut self, kind: &Kind, v: &Value) -> Checked {
        let refused_if = |wrong: bool, why: &str| if wrong { Err(why.to_owned()) } else { Ok(()) };
        match kind {
            Kind::Any => Ok(()),
            Kind::Object => object(v).map(drop),
            // Lenient: a number for a boolean, and the reverse, are not refused.
            Kind::Number | Kind::Bool => refused_if(!v.is_number() && !v.is_boolean(), "not a number or a boolean"),
            Kind::Count => {
                let count = v.as_f64().ok_or("not a number")?;
                refused_if(!(1.0..100.0).contains(&count), "not between 1 and 99")
            }
            Kind::Text => text(v).map(drop),
            Kind::Message => {
                let part = v.is_string() || v.is_object() || v.as_array().is_some_and(|parts| !parts.is_empty());
                refused_if(!part, "not a text")
            }
            Kind::Word(words) => {
                let word = text(v)?;
                refused_if(!words.contains(&word.strip_prefix("minecraft:").unwrap_or(word)), "unknown value")
            }
            Kind::Item => self.item(v),
            Kind::Stack | Kind::Transmuted if v.is_string() => self.item(v),
            Kind::Stack | Kind::Transmuted => {
                let v = object(v)?;
                self.fields(v, &[("id", matches!(kind, Kind::Stack), Kind::Item)])?;
                self.fields(v, &[opt("count", Kind::Count), opt("components", Kind::Object)])
            }
            Kind::Ingredient => match v {
                Value::Array(items) if items.is_empty() => Err("no item".into()),
                Value::Array(items) => items.iter().try_for_each(|item| self.item(item)),
                Value::String(s) if s.starts_with('#') => self.entries(ITEM, v),
                _ => self.item(v),
            },
            Kind::Entry(registry) => self.entry(registry, text(v)?),
            Kind::Entries(registry) => self.entries(registry, v),
            Kind::One(folder) => self.one(folder, v),
            Kind::Several(folder) => self.several(folder, v),
            Kind::LootEntry => {
                let v = object(v)?;
                self.fields_of_type(v, "type", v, "minecraft:loot_pool_entry_type", LOOT_ENTRIES)?;
                self.fields(v, LOOT_ENTRY)
            }
            Kind::List(of) => list(v)?.iter().try_for_each(|v| self.kind(of, v)),
            Kind::Weighted(of) => {
                let choices = list(v)?;
                for choice in choices {
                    let choice = object(choice)?;
                    self.kind(of, field(choice, "data").ok_or("no data")?)?;
                    self.kind(&Kind::Number, field(choice, "weight").ok_or("no weight")?)?;
                }
                refused_if(choices.is_empty(), "empty")
            }
            Kind::Values(registry, of) => {
                for (key, v) in object(v)? {
                    if !registry.is_empty() {
                        self.entry(registry, key)?;
                    }
                    self.kind(of, v).map_err(|why| format!("{key}: {why}"))?;
                }
                Ok(())
            }
            Kind::Fields(fields) => self.fields(object(v)?, fields),
            Kind::Range(of, bounds) => match (self.kind(of, v), v.as_object()) {
                (Err(_), Some(v)) => self.fields(v, bounds),
                (checked, _) => checked,
            },
        }
    }

    /// `written` is the id of an entry of `registry`; a registry the server does not keep is not
    /// checked.
    fn entry(&self, registry: &str, written: &str) -> Checked {
        let entry = id(written).ok_or_else(|| format!("{written} is not an id"))?;
        let known = match self.synced.iter().find(|(name, _)| name == registry) {
            Some((_, entries)) => entries.contains(&entry),
            None => self.data.registry(registry).is_none_or(|r| r.id(&entry).is_some()),
        };
        if known { Ok(()) } else { Err(format!("unknown {registry} {entry}")) }
    }

    fn entries(&self, registry: &str, v: &Value) -> Checked {
        if let Some(entries) = v.as_array() {
            return entries.iter().try_for_each(|e| self.entry(registry, text(e)?));
        }
        let written = text(v)?;
        let Some(tag) = written.strip_prefix('#') else { return self.entry(registry, written) };
        let tag = id(tag).ok_or_else(|| format!("{written} is not a tag"))?;
        let known = self.tags.get(registry).is_none_or(|tags| tags.contains(tag.as_str()));
        if known { Ok(()) } else { Err(format!("missing tag #{tag}")) }
    }

    fn item(&self, v: &Value) -> Checked {
        let item = text(v)?;
        if id(item).as_deref() == Some("minecraft:air") { Err("air".into()) } else { self.entry(ITEM, item) }
    }

    fn one(&mut self, folder: &'static str, v: &Value) -> Checked {
        let Some(named) = v.as_str().and_then(id) else { return self.in_place(folder, v) };
        if !self.ids[folder].contains(&named) {
            return Err(format!("{folder} {named} does not exist"));
        }
        self.named.push((folder, named));
        Ok(())
    }

    fn several(&mut self, folder: &'static str, v: &Value) -> Checked {
        match v {
            // The elements of a list are not lists themselves.
            Value::Array(all) if all.iter().any(Value::is_array) => Err("a list in a list".into()),
            Value::Array(all) => all.iter().try_for_each(|v| self.one(folder, v)),
            Value::String(s) if s.starts_with('#') => {
                let tag = id(&s[1..]).ok_or_else(|| format!("{s} is not a tag"))?;
                let members = self.folder_tags[folder].get(&tag).ok_or_else(|| format!("missing tag #{tag}"))?;
                self.named.extend(members.iter().map(|m| (folder, m.clone())));
                Ok(())
            }
            _ => self.one(folder, v),
        }
    }

    fn advancement(&mut self, v: &Map<String, Value>) -> Checked {
        self.fields(v, ADVANCEMENTS)?;
        let criteria = object(&v["criteria"])?;
        if criteria.is_empty() {
            return Err("no criterion".into());
        }
        for (name, criterion) in criteria {
            self.criterion(object(criterion)?).map_err(|why| format!("criterion {name}: {why}"))?;
        }
        if let Some(requirements) = field(v, "requirements") {
            let required: HashSet<&str> =
                list(requirements)?.iter().filter_map(Value::as_array).flatten().filter_map(Value::as_str).collect();
            if required != criteria.keys().map(String::as_str).collect() {
                return Err("the requirements do not name exactly the criteria".into());
            }
        }
        let shown = field(v, "display").map(|display| display.get("background").is_some_and(|b| !b.is_null()));
        match (field(v, "parent").is_some(), shown) {
            (false, Some(false)) => Err("a root is shown without a background".into()),
            (true, Some(true)) => Err("a background on an advancement that is not a root".into()),
            _ => Ok(()),
        }
    }

    fn criterion(&mut self, v: &Map<String, Value>) -> Checked {
        let none = Map::new();
        let conditions = field(v, "conditions").map_or(Ok(&none), object)?;
        let trigger = self.fields_of_type(v, "trigger", conditions, "minecraft:trigger_type", TRIGGERS)?;
        if trigger == "impossible" { Ok(()) } else { self.fields(conditions, &[opt("player", CONDITION)]) }
    }
}

/// The pattern of a shaped recipe and its key: 3 by 3 at most, rows of one width, and the same
/// symbols on both sides (a blank has none).
fn pattern(v: &Map<String, Value>) -> Checked {
    let rows: Vec<Vec<u16>> =
        list(&v["pattern"])?.iter().filter_map(Value::as_str).map(|row| row.encode_utf16().collect()).collect();
    let width = rows.first().map_or(0, Vec::len);
    if rows.is_empty() || rows.len() > 3 || width > 3 || rows.iter().any(|row| row.len() != width) {
        return Err("pattern: wrong size".into());
    }
    let mut defined = HashSet::new();
    for symbol in object(&v["key"])?.keys() {
        let units: Vec<u16> = symbol.encode_utf16().collect();
        if units.len() != 1 || symbol == " " {
            return Err(format!("key: wrong symbol '{symbol}'"));
        }
        defined.insert(units[0]);
    }
    let used: HashSet<u16> = rows.iter().flatten().copied().filter(|&symbol| symbol != u16::from(b' ')).collect();
    if used == defined { Ok(()) } else { Err("the pattern and the key do not hold the same symbols".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn vanilla() -> (Jar, Arc<rc_data::VersionData>) {
        let data = Arc::new(rc_testdata::version_data().expect("26.3 data cache missing"));
        let jar = crate::registries::client_jar(&data).expect("26.3 client jar missing");
        (Jar::read(&jar).expect("jar"), data)
    }

    /// Refusal of the base pack with these files placed on top.
    fn with(vanilla: &(Jar, Arc<rc_data::VersionData>), files: &[(&str, &str)]) -> Option<String> {
        let mut jar = Jar { files: vanilla.0.files.clone(), origins: Default::default() };
        for (path, json) in files {
            jar.files.insert(format!("data/t/{path}.json"), Arc::from(json.as_bytes()));
        }
        // The dynamic registries stay those of the base pack.
        let synced: Vec<(String, Vec<String>)> = ["enchantment", "trim_pattern", "instrument"]
            .iter()
            .map(|dir| {
                (format!("minecraft:{dir}"), vanilla.0.resources_in(dir).into_iter().map(|(id, ..)| id).collect())
            })
            .collect();
        let tags = crate::registries::tags_for(&jar, &vanilla.1, &synced);
        refusal(&jar, &vanilla.1, &synced, &tags)
    }

    /// Everything the game ships passes, its feature packs included, and so does what only looks
    /// wrong.
    #[test]
    fn what_the_game_reads_is_never_refused() {
        let v = vanilla();
        assert_eq!(with(&v, &[]), None);
        let prefix = crate::packs::BUILTIN_DIR;
        let packs: HashSet<&str> =
            v.0.files.keys().filter_map(|k| k.strip_prefix(prefix)?.split_once('/').map(|(pack, _)| pack)).collect();
        assert!(!packs.is_empty(), "no feature pack in the jar");
        for pack in packs {
            let root = format!("{prefix}{pack}/");
            let mut jar = Jar { files: v.0.files.clone(), origins: Default::default() };
            for (k, bytes) in &v.0.files {
                if let Some(k) = k.strip_prefix(&root).filter(|k| !k.contains("/tags/")) {
                    jar.files.insert(k.to_owned(), bytes.clone());
                }
            }
            assert_eq!(with(&(jar, v.1.clone()), &[]), None, "{pack}");
        }
        for (path, json) in [
            ("recipe/a", "\u{feff}{\"type\":\"stonecutting\",\"ingredient\":\"stone\",\"result\":\"stone\"}"),
            (
                "recipe/a",
                r#"{"type":"stonecutting","ingredient":["stone","dirt"],"result":{"id":"stone","count":99},"x":1}"#,
            ),
            (
                "recipe/a",
                r##"{"type":"crafting_transmute","input":"#planks","material":"stick","result":{"count":2}}"##,
            ),
            ("loot_table/a", "{}"),
            ("loot_table/a", r#"{"type":"no_such_context","pools":null}"#),
            (
                "loot_table/a",
                r#"{"pools":[{"rolls":{"type":"uniform","min":1,"max":2},"entries":[],"bonus_rolls":0.5}]}"#,
            ),
            (
                "loot_table/a",
                r#"{"pools":[{"rolls":1,"entries":[{"type":"item","name":"stone","modifier":[{"type":"set_count","count":2}]}]}]}"#,
            ),
            // A provider that is refused may still be read as bounds, all optional.
            ("predicate/a", r#"{"type":"int_value_check","value":1,"test":{"type":"no_such_type","min":1}}"#),
            (
                "advancement/a",
                r#"{"parent":"t:absent","criteria":{"c":{"trigger":"impossible","conditions":{"player":1}}}}"#,
            ),
            (
                "advancement/a",
                r#"{"criteria":{"c":{"trigger":"tick"}},"rewards":{"recipes":["t:absent"],"function":"t:absent"}}"#,
            ),
            ("tags/recipe/a", r##"{"values":["#t:absent",{"id":"t:absent","required":false}]}"##),
        ] {
            assert_eq!(with(&v, &[(path, json)]), None, "{path}: {json}");
        }
    }

    /// What the game refuses. Each line is right but for one mistake.
    #[test]
    fn what_the_game_refuses_is_refused() {
        let v = vanilla();
        let root = |rest: &str| {
            format!(
                r#"{{"display":{{"icon":"stone","title":"t","description":"d"{rest}}},"criteria":{{"c":{{"trigger":"tick"}}}}}}"#
            )
        };
        for (path, json, why) in [
            ("recipe/a", "", "EOF"),
            ("recipe/a", "{} x", "trailing"),
            ("recipe/a", "[]", "not an object"),
            ("recipe/a", r#"{"ingredient":"stone","result":"stone"}"#, "no type"),
            (
                "recipe/a",
                r#"{"type":"cutting","ingredient":"stone","result":"stone"}"#,
                "unknown minecraft:recipe_serializer",
            ),
            ("recipe/a", r#"{"type":"stonecutting","ingredient":"stone"}"#, "no result"),
            ("recipe/a", r#"{"type":"stonecutting","ingredient":"stone","result":"stoone"}"#, "unknown minecraft:item"),
            ("recipe/a", r#"{"type":"stonecutting","ingredient":"air","result":"stone"}"#, "air"),
            ("recipe/a", r#"{"type":"stonecutting","ingredient":[],"result":"stone"}"#, "no item"),
            ("recipe/a", r##"{"type":"stonecutting","ingredient":"#t:absent","result":"stone"}"##, "missing tag"),
            (
                "recipe/a",
                r#"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","count":100}}"#,
                "between 1 and 99",
            ),
            ("recipe/a", r#"{"type":"smelting","ingredient":"stone","result":"stone"}"#, "no cookingtime"),
            ("recipe/a", r#"{"type":"crafting_shapeless","ingredients":[],"result":"stone"}"#, "0 ingredients"),
            (
                "recipe/a",
                r#"{"type":"crafting_shaped","pattern":["ab"],"key":{"a":"stone"},"result":"stone"}"#,
                "same symbols",
            ),
            (
                "recipe/a",
                r#"{"type":"crafting_shaped","pattern":["a"],"key":{"a":"stone","b":"dirt"},"result":"stone"}"#,
                "same symbols",
            ),
            (
                "recipe/a",
                r#"{"type":"crafting_shaped","pattern":["aa","a"],"key":{"a":"stone"},"result":"stone"}"#,
                "wrong size",
            ),
            ("loot_table/a", r#"{"pools":[{"entries":[]}]}"#, "no rolls"),
            (
                "loot_table/a",
                r#"{"pools":[{"rolls":1,"entries":[{"type":"itm","name":"stone"}]}]}"#,
                "unknown minecraft:loot_pool_entry_type",
            ),
            (
                "loot_table/a",
                r#"{"pools":[{"rolls":1,"entries":[{"type":"loot_table","value":"t:absent"}]}]}"#,
                "does not exist",
            ),
            (
                "loot_table/a",
                r#"{"pools":[{"rolls":1,"entries":[{"type":"loot_table","value":"t:a"}]}]}"#,
                "reaches itself",
            ),
            ("loot_table/a", r#"{"pools":[{"rolls":1,"entries":[],"modifier":{"type":"set_count"}}]}"#, "no count"),
            ("predicate/a", r#"{"type":"inverted","term":"t:a"}"#, "reaches itself"),
            ("predicate/a", r#"{"type":"random_chance","chance":"high"}"#, "does not exist"),
            ("item_modifier/a", r#"[{"type":"set_count","count":2}]"#, "not an object"),
            ("item_modifier/a", r#"{"type":"set_potion","id":"t:absent"}"#, "unknown minecraft:potion"),
            ("slot_source/a", r#"{"type":"group"}"#, "no terms"),
            ("context_int_provider/a", r#"{"type":"weighted_list","distribution":[]}"#, "empty"),
            ("tags/recipe/a", r#"{"values":["t:absent"]}"#, "does not exist"),
            ("advancement/a", r#"{"criteria":{}}"#, "no criterion"),
            ("advancement/a", r#"{"criteria":{"c":{"trigger":"ticks"}}}"#, "unknown minecraft:trigger_type"),
            ("advancement/a", r#"{"criteria":{"c":{"trigger":"tick"}},"requirements":[["d"]]}"#, "requirements"),
            (
                "advancement/a",
                r#"{"criteria":{"c":{"trigger":"recipe_unlocked","conditions":{"recipes":"t:absent"}}}}"#,
                "does not exist",
            ),
            ("advancement/a", root("").as_str(), "without a background"),
            ("advancement/a", root(r#","background":"block/stone"},"parent":"t:b","x":{"y":1"#).as_str(), "not a root"),
        ] {
            let refused = with(&v, &[(path, json)]);
            assert!(refused.as_ref().is_some_and(|r| r.contains(why)), "{path}: {json}\n{refused:?}");
        }
        // Through one another.
        let table = |value: &str| {
            format!(r#"{{"pools":[{{"rolls":1,"entries":[{{"type":"loot_table","value":"{value}"}}]}}]}}"#)
        };
        let loop_ = [
            ("loot_table/a", table("#t:both")),
            ("loot_table/b", table("t:a")),
            ("tags/loot_table/both", r#"{"values":["t:b"]}"#.into()),
        ];
        let refused = with(&v, &loop_.each_ref().map(|(path, json)| (*path, json.as_str())));
        assert!(refused.is_some_and(|r| r.contains("reaches itself")));
    }
}
