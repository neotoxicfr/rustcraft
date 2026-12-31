//! What a data reload refuses. The game reads eight folders of the pack stack again (loot tables,
//! predicates, number providers, item modifiers, slot sources, advancements, recipes) and keeps
//! nothing of the reload when a single file of them is wrong: unreadable JSON, a missing field, an
//! unknown type, item or tag, a definition that names one the stack does not hold, that reaches
//! itself, or that reads what its situation does not give (`context.rs`). The files are only
//! checked here, against the fields the game reads; their content is loaded where it is used. Item
//! components, texts and particles are read by the same code as in the commands. The definitions a
//! command holds are checked here too (`in_command`, `context::Definitions`).

use hashbrown::{HashMap, HashSet};
use std::borrow::Cow;
use std::collections::BTreeMap;

use rc_commands::component_value::{tag_of, tag_text};
use rc_commands::snbt::{self, Num};
use rc_proto::nbt::Nbt;
use serde_json::{Map, Value};

use crate::registries::{Jar, Tags};

mod context;
pub(crate) use context::Definitions;

/// What a field holds.
enum Kind {
    /// Anything: not checked further.
    Any,
    Object,
    Number,
    /// A whole number between these two, included.
    Int(i32, i32),
    /// A real between these two, included.
    Between(f32, f32),
    /// `#` and this many hexadecimal digits.
    Hex(usize),
    /// Whole numbers: one, or `{min, max}`; within these two, if given.
    Ints(Option<(i32, i32)>),
    /// Like `Ints`, for reals.
    Reals,
    Bool,
    Text,
    /// A text of this length at most.
    Short(usize),
    /// A text shown to the player.
    Message,
    /// The pages of a signed book.
    Pages,
    /// A particle, `{type, …}`.
    Particle,
    /// One of these words.
    Word(&'static [&'static str]),
    /// One of these ids of the game.
    KnownId(&'static [&'static str]),
    /// Any well-formed id.
    Id,
    /// The name of an inventory slot, or of several.
    Slot,
    /// A path in data.
    DataPath,
    /// A compound: written as such, or as text.
    Nbt,
    /// Values of item components, by component.
    Components,
    /// Like `Components`; `!id` removes a component.
    Patch,
    /// What components must be, by partial predicate or by component (it is then only there).
    Tests,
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
    /// A definition of the folder, by its id only. It is not followed.
    Named(&'static str),
    /// Definitions of the folder: one, a list, or a tag.
    Several(&'static str),
    /// An entry of a loot table.
    LootEntry,
    /// An amount that depends on the level of an enchantment.
    Level,
    /// What an entity must be.
    Entity,
    List(&'static Kind),
    /// A list of this many elements, the bounds included.
    Sized(&'static Kind, usize, usize),
    /// One, or a list that is not empty.
    OneOrMore(&'static Kind),
    /// `{values, mode, …}`: a list of this many values at most, and what becomes of the former ones.
    Edit(&'static Kind, i32),
    /// `[{data, weight}]`, not empty.
    Weighted(&'static Kind),
    /// Every key and every value of an object.
    Values(&'static Kind, &'static Kind),
    Fields(&'static [Field]),
    /// `{type, …}`, the type being an entry of the registry.
    Typed(&'static str, Types),
    /// The first, or else the second.
    Or(&'static Kind, &'static Kind),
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
const EFFECT: &str = "minecraft:mob_effect";
const STRUCTURE: &str = "minecraft:worldgen/structure";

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
const INT_LIMITS: Kind = Kind::Fields(&[opt("min", INT), opt("max", INT)]);
const FLOAT_LIMITS: Kind = Kind::Fields(&[opt("min", FLOAT), opt("max", FLOAT)]);
const INT_RANGE: Kind = Kind::Or(&INT, &INT_LIMITS);
const POSITIVE: Kind = Kind::Int(1, i32::MAX);
const NATURAL: Kind = Kind::Int(0, i32::MAX);
const WHOLE: Kind = Kind::Ints(None);
const CHANCE: Kind = Kind::Between(0.0, 1.0);
const TEXTS: Kind = Kind::List(&Kind::Text);
const ITEM_FILTER: Kind = Kind::Fields(&[
    opt("items", Kind::Entries(ITEM)),
    opt("count", WHOLE),
    opt("components", Kind::Components),
    opt("predicates", Kind::Tests),
]);

/// `{contains, count, size}`: what a collection of elements must be.
macro_rules! collection {
    ($of:expr) => {
        Kind::Fields(&[
            opt("contains", Kind::List(&$of)),
            opt("count", Kind::List(&Kind::Fields(&[req("test", $of), req("count", WHOLE)]))),
            opt("size", WHOLE),
        ])
    };
}

/// The entities a definition may ask about.
const TARGET: Kind =
    Kind::Word(&["this", "attacker", "direct_attacker", "attacking_player", "target_entity", "interacting_entity"]);
const ENTITY_OR_BLOCK: Kind = Kind::Or(&TARGET, &Kind::Word(&["block_entity"]));
/// The components that hold items.
const HOLDS_ITEMS: Kind = Kind::KnownId(&["container", "bundle_contents", "charged_projectiles"]);
/// The environment attributes that are numbers; none is a whole one.
const FLOAT_ATTRIBUTE: Kind = Kind::KnownId(&[
    "audio/music_volume",
    "gameplay/cat_waking_up_gift_chance",
    "gameplay/creature_world_gen_spawn_probability",
    "gameplay/sky_light_level",
    "gameplay/surface_slime_spawn_chance",
    "gameplay/turtle_egg_hatch_chance",
    "visual/cloud_fog_end_distance",
    "visual/cloud_height",
    "visual/fog_end_distance",
    "visual/fog_start_distance",
    "visual/moon_angle",
    "visual/sky_fog_end_distance",
    "visual/sky_light_factor",
    "visual/star_angle",
    "visual/star_brightness",
    "visual/sun_angle",
    "visual/water_fog_end_distance",
    "visual/water_fog_start_distance",
]);

const LEVEL_AMOUNTS: Types = &[
    ("clamped", &[req("value", Kind::Level), req("min", Kind::Number), req("max", Kind::Number)]),
    ("exponent", &[req("base", Kind::Level), req("power", Kind::Level)]),
    ("fraction", &[req("numerator", Kind::Level), req("denominator", Kind::Level)]),
    ("levels_squared", &[req("added", Kind::Number)]),
    ("linear", &[req("base", Kind::Number), req("per_level_above_first", Kind::Number)]),
    ("lookup", &[req("values", Kind::List(&Kind::Number)), req("fallback", Kind::Level)]),
];

/// Values of block or fluid properties.
const STATE: Kind =
    Kind::Values(&Kind::Text, &Kind::Or(&Kind::Text, &Kind::Fields(&[opt("min", Kind::Text), opt("max", Kind::Text)])));
const BLOCK_FILTER: &[Field] = &[
    opt("blocks", Kind::Entries(BLOCK)),
    opt("state", STATE),
    opt("nbt", Kind::Nbt),
    opt("components", Kind::Components),
    opt("predicates", Kind::Tests),
];
const PLACE: Kind = Kind::Fields(&[
    opt("position", Kind::Fields(&[opt("x", Kind::Reals), opt("y", Kind::Reals), opt("z", Kind::Reals)])),
    opt("biomes", Kind::Entries("minecraft:worldgen/biome")),
    opt("structures", Kind::Entries(STRUCTURE)),
    opt("dimension", Kind::Id),
    opt("smokey", Kind::Bool),
    opt("light", Kind::Fields(&[opt("light", WHOLE)])),
    opt("block", Kind::Fields(BLOCK_FILTER)),
    opt("fluid", Kind::Fields(&[opt("fluids", Kind::Entries("minecraft:fluid")), opt("state", STATE)])),
    opt("can_see_sky", Kind::Bool),
]);
const DISTANCE: Kind = Kind::Fields(&[
    opt("x", Kind::Reals),
    opt("y", Kind::Reals),
    opt("z", Kind::Reals),
    opt("horizontal", Kind::Reals),
    opt("absolute", Kind::Reals),
]);
const EFFECTS: Kind = Kind::Values(
    &Kind::Entry(EFFECT),
    &Kind::Fields(&[
        opt("amplifier", WHOLE),
        opt("duration", WHOLE),
        opt("ambient", Kind::Bool),
        opt("visible", Kind::Bool),
    ]),
);
const POTIONS: Kind = Kind::Fields(&[opt("potions", Kind::Entries(POTION)), opt("effects", collection!(EFFECTS))]);
const DAMAGE_SOURCE: Kind = Kind::Fields(&[
    opt(
        "tags",
        Kind::List(&Kind::Fields(&[req("id", Kind::Entries("minecraft:damage_type")), req("expected", Kind::Bool)])),
    ),
    opt("direct_entity", Kind::Entity),
    opt("source_entity", Kind::Entity),
    opt("is_direct", Kind::Bool),
]);
const DAMAGE: Kind = Kind::Fields(&[
    opt("dealt", Kind::Reals),
    opt("taken", Kind::Reals),
    opt("source_entity", Kind::Entity),
    opt("blocked", Kind::Bool),
    opt("type", DAMAGE_SOURCE),
]);

/// What each part of an entity's description holds.
const ENTITY: &[(&str, Kind)] = &[
    ("entity_type", Kind::Entries("minecraft:entity_type")),
    ("location stepping_on movement_affected_by", PLACE),
    ("distance", DISTANCE),
    (
        "movement",
        Kind::Fields(&[
            opt("x", Kind::Reals),
            opt("y", Kind::Reals),
            opt("z", Kind::Reals),
            opt("speed", Kind::Reals),
            opt("horizontal_speed", Kind::Reals),
            opt("vertical_speed", Kind::Reals),
            opt("fall_distance", Kind::Reals),
        ]),
    ),
    ("effects", EFFECTS),
    ("nbt", Kind::Nbt),
    (
        "flags",
        Kind::Fields(&[
            opt("is_on_ground", Kind::Bool),
            opt("is_on_fire", Kind::Bool),
            opt("is_sneaking", Kind::Bool),
            opt("is_sprinting", Kind::Bool),
            opt("is_swimming", Kind::Bool),
            opt("is_flying", Kind::Bool),
            opt("is_baby", Kind::Bool),
            opt("is_in_water", Kind::Bool),
            opt("is_fall_flying", Kind::Bool),
        ]),
    ),
    (
        "equipment",
        Kind::Fields(&[
            opt("head", ITEM_FILTER),
            opt("chest", ITEM_FILTER),
            opt("legs", ITEM_FILTER),
            opt("feet", ITEM_FILTER),
            opt("body", ITEM_FILTER),
            opt("mainhand", ITEM_FILTER),
            opt("offhand", ITEM_FILTER),
            opt("saddle", ITEM_FILTER),
        ]),
    ),
    ("periodic_tick", POSITIVE),
    ("vehicle passenger targeted_entity", Kind::Entity),
    ("team", Kind::Text),
    ("slots", Kind::Values(&Kind::Slot, &ITEM_FILTER)),
    ("components", Kind::Components),
    ("predicates", Kind::Tests),
    ("entity_tags", Kind::Fields(&[opt("any_of", TEXTS), opt("all_of", TEXTS), opt("none_of", TEXTS)])),
    ("type_specific/lightning", Kind::Fields(&[opt("blocks_set_on_fire", WHOLE), opt("entity_struck", Kind::Entity)])),
    ("type_specific/fishing_hook", Kind::Fields(&[opt("in_open_water", Kind::Bool)])),
    ("type_specific/player", PLAYER),
    ("type_specific/cube_mob", Kind::Fields(&[opt("size", WHOLE)])),
    ("type_specific/raider", Kind::Fields(&[opt("has_raid", Kind::Bool), opt("is_captain", Kind::Bool)])),
    ("type_specific/sheep", Kind::Fields(&[opt("sheared", Kind::Bool)])),
];
const PLAYER: Kind = Kind::Fields(&[
    opt("level", WHOLE),
    opt("food", Kind::Fields(&[opt("level", WHOLE), opt("saturation", Kind::Reals)])),
    opt("gamemode", Kind::List(&Kind::Word(&["survival", "creative", "adventure", "spectator"]))),
    opt("stats", Kind::List(&Kind::Typed("minecraft:stat_type", STATS))),
    opt("recipes", Kind::Values(&Kind::Id, &Kind::Bool)),
    opt("advancements", Kind::Values(&Kind::Id, &Kind::Or(&Kind::Bool, &Kind::Values(&Kind::Text, &Kind::Bool)))),
    opt("looking_at", Kind::Entity),
    opt(
        "input",
        Kind::Fields(&[
            opt("forward", Kind::Bool),
            opt("backward", Kind::Bool),
            opt("left", Kind::Bool),
            opt("right", Kind::Bool),
            opt("jump", Kind::Bool),
            opt("sneak", Kind::Bool),
            opt("sprint", Kind::Bool),
        ]),
    ),
]);
const STATS: Types = &[
    ("mined", &[req("stat", Kind::Entry(BLOCK))]),
    ("broken crafted dropped picked_up used", &[req("stat", Kind::Entry(ITEM))]),
    ("killed killed_by", &[req("stat", Kind::Entry("minecraft:entity_type"))]),
    ("custom", &[req("stat", Kind::Entry("minecraft:custom_stat"))]),
    ("mined broken crafted dropped picked_up used killed killed_by custom", &[opt("value", WHOLE)]),
];

const LOOT_TABLE: &[Field] = &[
    opt("random_sequence", Kind::Id),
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
    ("loot_table tag", &[opt("expand", Kind::Bool)]),
    ("tag", &[req("items", Kind::Entries(ITEM))]),
    ("dynamic", &[req("name", Kind::Id)]),
    ("slots", &[req("slot_source", Kind::One(SLOTS))]),
    ("item loot_table tag dynamic slots empty", &[opt("weight", Kind::Number), opt("quality", Kind::Number)]),
    ("alternatives sequence group", &[opt("children", Kind::List(&Kind::LootEntry))]),
];

const CONDITIONS: Types = &[
    ("all_of any_of", &[req("terms", Kind::Several(PREDICATE))]),
    ("inverted", &[req("term", CONDITION)]),
    ("damage_source_properties", &[opt("predicate", DAMAGE_SOURCE)]),
    ("enchantment_active_check", &[req("active", Kind::Bool)]),
    ("entity_properties", &[req("entity", TARGET), opt("predicate", Kind::Entity)]),
    ("entity_scores", &[req("scores", Kind::Values(&Kind::Text, &INT_RANGE)), req("entity", TARGET)]),
    ("float_value_check", &[req("value", FLOAT), req("test", Kind::Or(&FLOAT, &FLOAT_LIMITS))]),
    ("int_value_check", &[req("value", INT), req("test", INT_RANGE)]),
    (
        "location_check",
        &[
            opt("predicate", PLACE),
            opt("offsetX", Kind::Number),
            opt("offsetY", Kind::Number),
            opt("offsetZ", Kind::Number),
        ],
    ),
    ("match_block", BLOCK_FILTER),
    ("match_tool", &[opt("predicate", ITEM_FILTER)]),
    ("random_chance", &[req("chance", FLOAT)]),
    (
        "random_chance_with_enchanted_bonus",
        &[
            req("unenchanted_chance", CHANCE),
            req("enchanted_chance", Kind::Level),
            req("enchantment", Kind::Entry(ENCHANTMENT)),
        ],
    ),
    (
        "table_bonus",
        &[req("enchantment", Kind::Entry(ENCHANTMENT)), req("chances", Kind::Sized(&Kind::Number, 1, usize::MAX))],
    ),
    (
        "time_check",
        &[req("clock", Kind::Entry("minecraft:world_clock")), opt("period", Kind::Number), req("value", INT_RANGE)],
    ),
    ("weather_check", &[opt("raining", Kind::Bool), opt("thundering", Kind::Bool)]),
];

const COLOR: Kind = Kind::Or(&Kind::Hex(6), &Kind::Or(&Kind::Number, &Kind::Sized(&Kind::Number, 3, 3)));
const CLEAR_COLOR: Kind = Kind::Or(&Kind::Hex(8), &Kind::Or(&Kind::Number, &Kind::Sized(&Kind::Number, 4, 4)));
const TRI_STATE: Kind = Kind::Or(&Kind::Word(&["true", "false", "default"]), &Kind::Bool);
const SLEEP: Kind = Kind::Word(&["always", "when_dark", "never"]);
/// The range of a sound written in place is not required to be right.
const SOUND: Kind = Kind::Or(&Kind::Entry("minecraft:sound_event"), &Kind::Fields(&[req("sound_id", Kind::Id)]));
const ADDITION: Kind = Kind::Fields(&[req("sound", SOUND), req("tick_chance", Kind::Number)]);
const MUSIC: Kind = Kind::Fields(&[
    req("sound", SOUND),
    req("min_delay", NATURAL),
    req("max_delay", NATURAL),
    opt("replace_current_music", Kind::Bool),
]);
const CATEGORY: Kind = Kind::Word(&[
    "monster",
    "creature",
    "ambient",
    "axolotls",
    "underground_water_creature",
    "water_creature",
    "water_ambient",
    "misc",
]);
/// What each environment attribute is compared to.
const ATTRIBUTE_VALUES: Types = &[
    (
        "visual/ambient_light_color visual/block_light_tint visual/fog_color visual/night_vision_color \
         visual/sky_color visual/sky_light_color visual/water_fog_color",
        &[req("value", COLOR)],
    ),
    ("visual/cloud_color visual/sunrise_sunset_color", &[req("value", CLEAR_COLOR)]),
    (
        "visual/cloud_height visual/fog_start_distance visual/moon_angle visual/star_angle visual/sun_angle \
         visual/water_fog_start_distance",
        &[req("value", Kind::Number)],
    ),
    (
        "visual/cloud_fog_end_distance visual/fog_end_distance visual/sky_fog_end_distance \
         visual/water_fog_end_distance",
        &[req("value", Kind::Between(0.0, f32::INFINITY))],
    ),
    (
        "audio/music_volume gameplay/cat_waking_up_gift_chance gameplay/surface_slime_spawn_chance \
         gameplay/turtle_egg_hatch_chance visual/sky_light_factor visual/star_brightness",
        &[req("value", CHANCE)],
    ),
    ("gameplay/creature_world_gen_spawn_probability", &[req("value", Kind::Between(0.0, 0.999_999_9))]),
    ("gameplay/sky_light_level", &[req("value", Kind::Between(0.0, 15.0))]),
    (
        "audio/firefly_bush_sounds gameplay/bees_stay_in_hive gameplay/can_pillager_patrol_spawn \
         gameplay/can_start_raid gameplay/creaking_active gameplay/fast_lava gameplay/increased_fire_burnout \
         gameplay/monsters_burn gameplay/nether_portal_spawns_piglin gameplay/piglins_zombify \
         gameplay/respawn_anchor_works gameplay/snow_golem_melts gameplay/water_evaporates \
         visual/has_sky_occluder",
        &[req("value", Kind::Bool)],
    ),
    (
        "visual/moon_phase",
        &[req(
            "value",
            Kind::Word(&[
                "full_moon",
                "waning_gibbous",
                "third_quarter",
                "waning_crescent",
                "new_moon",
                "waxing_crescent",
                "first_quarter",
                "waxing_gibbous",
            ]),
        )],
    ),
    ("gameplay/eyeblossom_open", &[req("value", TRI_STATE)]),
    ("gameplay/baby_villager_activity gameplay/villager_activity", &[req("value", Kind::Entry("minecraft:activity"))]),
    (
        "gameplay/bed_rule gameplay/straw_bed_rule",
        &[req(
            "value",
            Kind::Fields(&[
                req("can_sleep", SLEEP),
                req("can_set_spawn", SLEEP),
                opt("destroy_on_use", Kind::Bool),
                opt("destroy_on_leave", Kind::Bool),
                opt("error_message", Kind::Message),
            ]),
        )],
    ),
    (
        "audio/ambient_sounds",
        &[req(
            "value",
            Kind::Fields(&[
                opt("loop", SOUND),
                opt(
                    "mood",
                    Kind::Fields(&[
                        req("sound", SOUND),
                        req("tick_delay", Kind::Number),
                        req("block_search_extent", Kind::Number),
                        req("offset", Kind::Number),
                    ]),
                ),
                opt("additions", Kind::Or(&Kind::List(&ADDITION), &ADDITION)),
            ]),
        )],
    ),
    (
        "audio/background_music",
        &[req("value", Kind::Fields(&[opt("default", MUSIC), opt("creative", MUSIC), opt("underwater", MUSIC)]))],
    ),
    (
        "gameplay/natural_mob_spawns",
        &[req(
            "value",
            Kind::Fields(&[
                // A wrong line of a category is only left out.
                req("spawns_by_category", Kind::Values(&CATEGORY, &Kind::List(&Kind::Any))),
                req(
                    "spawn_costs",
                    Kind::Values(
                        &Kind::Entry("minecraft:entity_type"),
                        &Kind::Fields(&[req("energy_budget", Kind::Number), req("charge", Kind::Number)]),
                    ),
                ),
            ]),
        )],
    ),
    (
        "visual/ambient_particles",
        &[req("value", Kind::List(&Kind::Fields(&[req("particle", Kind::Particle), req("probability", CHANCE)])))],
    ),
    ("visual/default_dripstone_particle", &[req("value", Kind::Particle)]),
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
    ("storage", &[req("storage", Kind::Id), req("path", Kind::DataPath), opt("fallback", FLOAT)]),
    ("environment_attribute", &[req("attribute", FLOAT_ATTRIBUTE)]),
    ("enchantment_level", &[req("amount", Kind::Level)]),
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
    ("storage", &[req("storage", Kind::Id), req("path", Kind::DataPath), opt("fallback", INT)]),
    (
        "score",
        &[
            req("target", Kind::Or(&TARGET, &Kind::Typed("minecraft:loot_score_provider_type", SCORE_HOLDERS))),
            req("score", Kind::Text),
            opt("fallback", INT),
        ],
    ),
    // The game has no attribute that is a whole number.
    ("environment_attribute", &[req("attribute", Kind::KnownId(&[]))]),
];

const SCORE_HOLDERS: Types = &[("fixed", &[req("name", Kind::Text)]), ("context", &[req("target", TARGET)])];

const SLOT_SOURCES: Types = &[
    ("group", &[req("terms", Kind::Several(SLOTS))]),
    ("filtered limit_slots contents", &[req("slot_source", Kind::One(SLOTS))]),
    ("filtered", &[req("item_filter", ITEM_FILTER)]),
    ("limit_slots", &[req("limit", POSITIVE)]),
    ("contents", &[req("component", HOLDS_ITEMS)]),
    ("slot_range", &[opt("source", Kind::Or(&ENTITY_OR_BLOCK, &Kind::Word(&["container"]))), req("slots", Kind::Slot)]),
];

const NBT_SOURCES: Types = &[("context", &[req("target", ENTITY_OR_BLOCK)]), ("storage", &[req("source", Kind::Id)])];
const SHAPE: Kind = Kind::Word(&["small_ball", "large_ball", "star", "creeper", "burst"]);
const COLORS: Kind = Kind::List(&Kind::Number);
const EXPLOSION: Kind = Kind::Fields(&[
    req("shape", SHAPE),
    opt("colors", COLORS),
    opt("fade_colors", COLORS),
    opt("has_trail", Kind::Bool),
    opt("has_twinkle", Kind::Bool),
]);
const DYE: Kind = Kind::Word(&[
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
]);
const EQUIPMENT_SLOT: Kind =
    Kind::Word(&["any", "mainhand", "offhand", "hand", "feet", "legs", "chest", "head", "armor", "body", "saddle"]);
const OPERATION: Kind = Kind::Word(&["add_value", "add_multiplied_base", "add_multiplied_total"]);
const EXPLOSION_TEST: Kind =
    Kind::Fields(&[opt("shape", SHAPE), opt("has_twinkle", Kind::Bool), opt("has_trail", Kind::Bool)]);
/// What each partial predicate of a component holds.
const COMPONENT_TESTS: &[(&str, Kind)] = &[
    ("damage", Kind::Fields(&[opt("durability", WHOLE), opt("damage", WHOLE)])),
    (
        "enchantments stored_enchantments",
        Kind::List(&Kind::Fields(&[opt("enchantments", Kind::Entries(ENCHANTMENT)), opt("levels", WHOLE)])),
    ),
    ("potion_contents", POTIONS),
    ("custom_data", Kind::Nbt),
    ("container bundle_contents", Kind::Fields(&[opt("items", collection!(ITEM_FILTER))])),
    ("firework_explosion", EXPLOSION_TEST),
    ("fireworks", Kind::Fields(&[opt("explosions", collection!(EXPLOSION_TEST)), opt("flight_duration", WHOLE)])),
    ("writable_book_content", Kind::Fields(&[opt("pages", collection!(Kind::Text))])),
    (
        "written_book_content",
        Kind::Fields(&[
            opt("pages", collection!(Kind::Message)),
            opt("author", Kind::Text),
            opt("title", Kind::Text),
            opt("generation", WHOLE),
            opt("resolved", Kind::Bool),
        ]),
    ),
    (
        "attribute_modifiers",
        Kind::Fields(&[opt(
            "modifiers",
            collection!(Kind::Fields(&[
                opt("attribute", Kind::Entries("minecraft:attribute")),
                opt("id", Kind::Id),
                opt("amount", Kind::Reals),
                opt("operation", OPERATION),
                opt("slot", EQUIPMENT_SLOT),
            ])),
        )]),
    ),
    (
        "trim",
        Kind::Fields(&[
            opt("material", Kind::Entries("minecraft:trim_material")),
            opt("pattern", Kind::Entries("minecraft:trim_pattern")),
        ]),
    ),
    ("jukebox_playable", Kind::Fields(&[opt("song", Kind::Entries("minecraft:jukebox_song"))])),
    ("villager/variant", Kind::Entries("minecraft:villager_type")),
];
const TITLE: Kind = Kind::Short(32);
const PAGE: Kind = Kind::Short(1024);
const MODIFIERS: Types = &[
    (
        "apply_bonus",
        &[
            req("enchantment", Kind::Entry(ENCHANTMENT)),
            req("formula", Kind::KnownId(&["binomial_with_bonus_count", "ore_drops", "uniform_bonus_count"])),
            opt("parameters", Kind::Object),
        ],
    ),
    (
        "copy_components",
        &[
            req("source", Kind::Or(&ENTITY_OR_BLOCK, &Kind::Word(&["tool"]))),
            opt("include", Kind::List(&Kind::Entry(COMPONENT))),
            opt("exclude", Kind::List(&Kind::Entry(COMPONENT))),
        ],
    ),
    (
        "copy_custom_data",
        &[
            req("source", Kind::Or(&ENTITY_OR_BLOCK, &Kind::Typed("minecraft:loot_nbt_provider_type", NBT_SOURCES))),
            req(
                "ops",
                Kind::List(&Kind::Fields(&[
                    req("source", Kind::DataPath),
                    req("target", Kind::DataPath),
                    req("op", Kind::Word(&["replace", "append", "merge"])),
                ])),
            ),
        ],
    ),
    ("copy_name", &[req("source", ENTITY_OR_BLOCK)]),
    ("copy_state", &[req("block", Kind::Entry(BLOCK)), req("properties", Kind::List(&Kind::Text))]),
    ("enchant_randomly", &[opt("only_compatible", Kind::Bool)]),
    ("enchant_with_levels", &[req("levels", INT)]),
    (
        "enchant_randomly enchant_with_levels",
        &[opt("options", Kind::Entries(ENCHANTMENT)), opt("include_additional_cost_component", Kind::Bool)],
    ),
    (
        "enchanted_count_increase",
        &[req("enchantment", Kind::Entry(ENCHANTMENT)), req("count", FLOAT), opt("limit", Kind::Number)],
    ),
    (
        "exploration_map",
        &[
            req("destination", Kind::Entries(STRUCTURE)),
            opt("decoration", Kind::Entry("minecraft:map_decoration_type")),
            opt("zoom", Kind::Number),
            opt("search_radius", Kind::Number),
            opt("skip_existing_chunks", Kind::Bool),
        ],
    ),
    ("fill_player_head", &[req("entity", TARGET)]),
    ("filtered", &[req("item_filter", ITEM_FILTER), opt("on_pass", MODIFIED), opt("on_fail", MODIFIED)]),
    ("furnace_smelt", &[opt("use_input_count", Kind::Bool)]),
    ("limit_count", &[req("limit", INT_LIMITS)]),
    ("modify_contents", &[req("component", HOLDS_ITEMS), req("modifier", MODIFIED)]),
    ("sequence", &[req("functions", Kind::Several(MODIFIER))]),
    (
        "set_attributes",
        &[
            req(
                "modifiers",
                Kind::List(&Kind::Fields(&[
                    req("id", Kind::Id),
                    req("attribute", Kind::Entry("minecraft:attribute")),
                    req("operation", OPERATION),
                    req("amount", FLOAT),
                    req("slot", Kind::OneOrMore(&EQUIPMENT_SLOT)),
                ])),
            ),
            opt("replace", Kind::Bool),
        ],
    ),
    (
        "set_banner_pattern",
        &[
            req(
                "patterns",
                Kind::List(&Kind::Fields(&[
                    req(
                        "pattern",
                        Kind::Or(
                            &Kind::Entry("minecraft:banner_pattern"),
                            &Kind::Fields(&[req("asset_id", Kind::Id), req("translation_key", Kind::Text)]),
                        ),
                    ),
                    req("color", DYE),
                ])),
            ),
            req("append", Kind::Bool),
        ],
    ),
    (
        "set_book_cover",
        &[
            opt("title", Kind::Or(&TITLE, &Kind::Fields(&[req("raw", TITLE), opt("filtered", TITLE)]))),
            opt("author", Kind::Text),
            opt("generation", Kind::Int(0, 3)),
        ],
    ),
    ("set_components", &[req("components", Kind::Patch)]),
    ("set_contents", &[req("component", HOLDS_ITEMS), req("entries", Kind::List(&Kind::LootEntry))]),
    ("set_count", &[req("count", INT), opt("add", Kind::Bool)]),
    ("set_custom_data", &[req("tag", Kind::Nbt)]),
    (
        "set_custom_model_data",
        &[
            opt("floats", Kind::Edit(&FLOAT, i32::MAX)),
            opt("flags", Kind::Edit(&Kind::Bool, i32::MAX)),
            opt("strings", Kind::Edit(&Kind::Text, i32::MAX)),
            opt("colors", Kind::Edit(&Kind::Or(&INT, &Kind::Sized(&Kind::Number, 3, 3)), i32::MAX)),
        ],
    ),
    ("set_damage", &[req("damage", FLOAT), opt("add", Kind::Bool)]),
    ("set_enchantments", &[opt("enchantments", Kind::Values(&Kind::Entry(ENCHANTMENT), &INT)), opt("add", Kind::Bool)]),
    (
        "set_firework_explosion",
        &[
            opt("shape", SHAPE),
            opt("colors", COLORS),
            opt("fade_colors", COLORS),
            opt("trail", Kind::Bool),
            opt("twinkle", Kind::Bool),
        ],
    ),
    ("set_fireworks", &[opt("explosions", Kind::Edit(&EXPLOSION, 256)), opt("flight_duration", Kind::Number)]),
    ("set_instrument", &[req("options", Kind::Entries("minecraft:instrument"))]),
    ("set_item", &[req("item", Kind::Item)]),
    ("set_loot_table", &[req("loot_table_id", Kind::Named(TABLE)), opt("seed", Kind::Number)]),
    ("set_lore", &[req("lore", Kind::Sized(&Kind::Message, 0, 256))]),
    ("set_lore set_name", &[opt("entity", TARGET)]),
    ("set_name", &[opt("name", Kind::Message), opt("target", Kind::Word(&["custom_name", "item_name"]))]),
    ("set_ominous_bottle_amplifier", &[req("amplifier", INT)]),
    ("set_potion", &[req("id", Kind::Entry(POTION))]),
    ("set_random_dyes", &[req("number_of_dyes", INT)]),
    ("set_random_potion", &[opt("options", Kind::Entries(POTION))]),
    (
        "set_stew_effect",
        &[opt("effects", Kind::List(&Kind::Fields(&[req("type", Kind::Entry(EFFECT)), req("duration", INT)])))],
    ),
    (
        "set_writable_book_pages",
        &[req(
            "pages",
            Kind::Sized(&Kind::Or(&PAGE, &Kind::Fields(&[req("raw", PAGE), opt("filtered", PAGE)])), 0, 100),
        )],
    ),
    ("set_written_book_pages", &[req("pages", Kind::Pages)]),
    ("toggle_tooltips", &[req("toggles", Kind::Values(&Kind::Entry(COMPONENT), &Kind::Bool))]),
];

const COOKING: Kind = Kind::Word(&["food", "blocks", "misc"]);
const CRAFTING: Kind = Kind::Word(&["building", "redstone", "equipment", "misc"]);
const BREWED: Kind = Kind::Fields(&[req("item", Kind::Ingredient), opt("potion_contents", POTIONS)]);
const RECIPES: Types = &[
    (
        "crafting_shaped",
        &[req("key", Kind::Values(&Kind::Text, &Kind::Ingredient)), req("pattern", Kind::List(&Kind::Text))],
    ),
    ("crafting_shapeless", &[req("ingredients", Kind::List(&Kind::Ingredient))]),
    (
        "crafting_shaped crafting_shapeless crafting_transmute crafting_dye crafting_imbue",
        &[opt("category", CRAFTING), opt("group", Kind::Text)],
    ),
    (
        "crafting_shaped crafting_shapeless crafting_transmute crafting_dye crafting_imbue blasting \
         campfire_cooking smelting smoking stonecutting smithing_transform smithing_trim",
        &[opt("show_notification", Kind::Bool)],
    ),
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
    (
        "crafting_transmute",
        &[
            req("input", Kind::Ingredient),
            req("material", Kind::Ingredient),
            opt("material_count", Kind::Ints(Some((1, 8)))),
            opt("add_material_count_to_result", Kind::Bool),
        ],
    ),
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
    ("crafting_special_bookcloning", &[opt("allowed_generations", Kind::Ints(Some((0, 2))))]),
    ("crafting_special_bannerduplicate", &[req("banner", Kind::Ingredient)]),
    (
        "crafting_special_firework_rocket",
        &[req("shell", Kind::Ingredient), req("fuel", Kind::Ingredient), req("star", Kind::Ingredient)],
    ),
    (
        "crafting_special_firework_star",
        &[
            req("shapes", Kind::Values(&SHAPE, &Kind::Ingredient)),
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
    opt("parent", Kind::Id),
    opt(
        "display",
        Kind::Fields(&[
            req("icon", Kind::Stack),
            req("title", Kind::Message),
            req("description", Kind::Message),
            opt("background", Kind::Id),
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
            opt("recipes", Kind::List(&Kind::Id)),
            opt("function", Kind::Id),
        ]),
    ),
    req("criteria", Kind::Values(&Kind::Text, &Kind::Object)),
    opt("requirements", Kind::List(&TEXTS)),
    opt("sends_telemetry_event", Kind::Bool),
];

/// Conditions of the criteria, by trigger; every trigger but `impossible` also reads `player`.
const TRIGGERS: Types = &[
    (
        "any_block_use default_block_use allay_drop_item_on_block item_used_on_block placed_block",
        &[opt("location", CONDITION)],
    ),
    ("bee_nest_destroyed enter_block slide_down_block", &[opt("blocks", Kind::Entries(BLOCK)), opt("state", STATE)]),
    ("bee_nest_destroyed", &[opt("num_bees_inside", WHOLE)]),
    ("bred_animals", &[opt("parent", CONDITION), opt("partner", CONDITION), opt("child", CONDITION)]),
    ("brewed_potion", &[opt("potion", POTIONS)]),
    ("changed_dimension", &[opt("from", Kind::Id), opt("to", Kind::Id)]),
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
    ("construct_beacon", &[opt("level", WHOLE)]),
    ("cured_zombie_villager", &[opt("zombie", CONDITION), opt("villager", CONDITION)]),
    ("effects_changed", &[opt("effects", EFFECTS), opt("source", CONDITION)]),
    ("enchanted_item", &[opt("levels", WHOLE)]),
    ("entity_hurt_player player_hurt_entity", &[opt("damage", DAMAGE)]),
    ("entity_killed_player kill_mob_near_sculk_catalyst player_killed_entity", &[opt("killing_blow", DAMAGE_SOURCE)]),
    (
        "fall_after_explosion fall_from_height nether_travel ride_entity_in_lava",
        &[opt("start_position", PLACE), opt("distance", DISTANCE)],
    ),
    ("fall_after_explosion", &[opt("cause", CONDITION)]),
    ("fishing_rod_hooked", &[opt("rod", ITEM_FILTER)]),
    (
        "inventory_changed",
        &[
            opt("items", Kind::List(&ITEM_FILTER)),
            opt("slots", Kind::Fields(&[opt("occupied", WHOLE), opt("full", WHOLE), opt("empty", WHOLE)])),
        ],
    ),
    ("item_durability_changed", &[opt("durability", WHOLE), opt("delta", WHOLE)]),
    ("killed_by_arrow", &[opt("unique_entity_types", WHOLE), opt("fired_from_weapon", ITEM_FILTER)]),
    ("levitation", &[opt("distance", DISTANCE), opt("duration", WHOLE)]),
    ("lightning_strike", &[opt("lightning", CONDITION), opt("bystander", CONDITION)]),
    ("player_generates_container_loot", &[req("loot_tables", Kind::Several(TABLE))]),
    ("crafter_recipe_crafted recipe_crafted recipe_unlocked", &[req("recipes", Kind::Several(RECIPE))]),
    ("crafter_recipe_crafted recipe_crafted", &[opt("ingredients", Kind::List(&ITEM_FILTER))]),
    ("spear_mobs", &[opt("count", POSITIVE)]),
    ("target_hit", &[opt("signal_strength", WHOLE), opt("projectile", CONDITION)]),
    ("used_ender_eye", &[opt("distance", Kind::Reals)]),
    ("villager_trade", &[opt("villager", CONDITION)]),
];

/// The reason of a refusal.
type Checked = Result<(), String>;
/// A definition: its folder and its id.
type Definition = (&'static str, String);
/// Tags of the folders read again: folder → tag → ids.
type FolderTags = HashMap<&'static str, BTreeMap<String, Vec<String>>>;

/// What a reload does not read again.
pub(crate) struct Frozen<'a> {
    pub data: &'a rc_data::VersionData,
    /// Registries frozen when the world opened.
    pub synced: &'a [(String, Vec<String>)],
    /// Structures, frozen too.
    pub structures: &'a [String],
    /// Data of the commands, whose tags are not read here.
    pub commands: &'a rc_commands::Data,
}

struct Check<'a> {
    /// `None` for a definition written in a command: its ids and its tags are asked of `names` alone.
    frozen: Option<Frozen<'a>>,
    /// Data of the commands with the tags of the new stack, for the values the commands read too.
    names: Cow<'a, rc_commands::Data>,
    /// Names of the tags of the new stack, by registry.
    tags: HashMap<&'a str, HashSet<&'a str>>,
    /// Ids of the definitions of the new stack, by folder.
    ids: HashMap<&'static str, HashSet<String>>,
    /// Tags of the folders read again: tag → ids.
    folder_tags: FolderTags,
}

/// The first reason to refuse the pack stack `jar` on a reload, if any; `tags`: those of the new
/// stack.
pub(crate) fn refusal(jar: &Jar, frozen: Frozen<'_>, tags: &Tags) -> Option<String> {
    let structure_ids = frozen.structures.iter().zip(0..).map(|(id, i)| (id.as_str(), i)).collect();
    let structure_tags = crate::registries::resolve_tags(jar, STRUCTURE, &structure_ids);
    let mut tags: HashMap<&str, HashSet<&str>> =
        tags.iter().map(|(r, t)| (r.as_str(), t.iter().map(|(n, _)| n.as_str()).collect())).collect();
    tags.insert(STRUCTURE, structure_tags.iter().map(|(n, _)| n.as_str()).collect());
    // `tags` leaves out a synchronised registry that has none.
    for (registry, _) in frozen.synced {
        tags.entry(registry).or_default();
    }
    let mut names = frozen.commands.clone();
    names.json = true;
    for (registry, tags) in &tags {
        // Only their names are asked for.
        names.set_tags(registry, tags.iter().map(|tag| ((*tag).to_owned(), Vec::new().into())).collect());
    }
    let (frozen, names) = (Some(frozen), Cow::Owned(names));
    let mut check = Check { frozen, names, tags, ids: HashMap::new(), folder_tags: HashMap::new() };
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
    let mut read: HashMap<Definition, Value> = HashMap::with_capacity(files.len());
    for ((folder, id), bytes) in files {
        let v = match parse(bytes).and_then(|v| v.as_ref().map_or(Ok(()), |v| check.file(folder, v)).map(|()| v)) {
            Ok(v) => v,
            Err(why) => return Some(format!("{folder} {id}: {why}")),
        };
        if let Some(v) = v.filter(|_| context::FOLLOWED.contains(&folder)) {
            read.insert((folder, id), v);
        }
    }
    context::refusal(&read, &check.folder_tags)
}

/// Why the game refuses to read the loot definition `v` written in a command, `registry` being the
/// one of its argument. What a client does not know (a registry it never receives) passes.
pub fn in_command(names: &rc_commands::Data, registry: &str, v: &snbt::Value) -> Result<(), String> {
    let Some(folder) = context::followed(registry) else { return Ok(()) };
    let names = Cow::Borrowed(names);
    let (tags, ids, folder_tags) = (HashMap::new(), HashMap::new(), HashMap::new());
    let mut check = Check { frozen: None, names, tags, ids, folder_tags };
    match json(v) {
        // A quoted id is a list of one, where a list is read.
        v @ Value::String(_) if matches!(folder, MODIFIER | SLOTS) => check.several(folder, &v),
        v => check.in_place(folder, &v),
    }
}

/// A value of a command in the form of a file; there a boolean is a number.
fn json(v: &snbt::Value) -> Value {
    match v {
        snbt::Value::Compound(fields) => Value::Object(fields.iter().map(|(k, v)| (k.clone(), json(v))).collect()),
        snbt::Value::List(all) => all.iter().map(json).collect(),
        snbt::Value::Array(_, all) => all.iter().copied().collect(),
        snbt::Value::Str(s) => s.as_str().into(),
        snbt::Value::Bool(b) => i32::from(*b).into(),
        snbt::Value::Number(n) => match *n {
            Num::Byte(n) => n.into(),
            Num::Short(n) => n.into(),
            Num::Int(n) => n.into(),
            Num::Long(n) => n.into(),
            Num::Float(n) => n.into(),
            Num::Double(n) => n.into(),
        },
    }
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

/// The id `s` with its namespace, if it is one.
pub(crate) fn id(s: &str) -> Option<String> {
    let (ns, path) = s.split_once(':').unwrap_or(("", s));
    let common = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
    let ns = if ns.is_empty() { "minecraft" } else { ns };
    (ns.bytes().all(common) && path.bytes().all(|c| common(c) || c == b'/')).then(|| format!("{ns}:{path}"))
}

/// A whole number read like the game: the fraction dropped, a larger one wrapped around.
fn int(v: &Value) -> Result<i32, String> {
    let whole = v.as_i64().or_else(|| v.as_f64().map(|n| n as i64));
    whole.map(|n| n as i32).ok_or_else(|| "not a number".into())
}

fn real(v: &Value) -> Result<f64, String> {
    v.as_f64().ok_or_else(|| "not a number".into())
}

/// One number or `{min, max}`, in this order, and within `allowed` on both sides.
fn bounds(v: &Value, read: fn(&Value) -> Result<f64, String>, allowed: Option<(i32, i32)>) -> Checked {
    let (min, max) = match v.as_object() {
        Some(v) => (field(v, "min").map(read).transpose()?, field(v, "max").map(read).transpose()?),
        None => (Some(read(v)?), Some(read(v)?)),
    };
    if min.zip(max).is_some_and(|(min, max)| min > max) {
        return Err("min is higher than max".into());
    }
    let within = |(low, high)| min.is_some_and(|n| n >= f64::from(low)) && max.is_some_and(|n| n <= f64::from(high));
    if allowed.is_none_or(within) { Ok(()) } else { Err("out of bounds".into()) }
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
            FLOATS | INTS if v.is_number() => Ok(()),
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
            (PREDICATE, "environment_attribute_check") => {
                self.fields_of_type(v, "attribute", v, "minecraft:environment_attribute", ATTRIBUTE_VALUES).map(drop)
            }
            (MODIFIER, name) => {
                self.fields(v, &[opt("condition", CONDITION)])?;
                match name {
                    "apply_bonus" => self.formula(v),
                    "set_lore" => self.edit(v, 256),
                    "set_stew_effect" => distinct_effects(v),
                    "set_writable_book_pages" => self.edit(v, 100),
                    "set_written_book_pages" => self.edit(v, i32::MAX),
                    _ => Ok(()),
                }
            }
            (RECIPE, "crafting_shaped") => pattern(v),
            (RECIPE, "crafting_shapeless") => match list(&v["ingredients"])?.len() {
                1..=9 => Ok(()),
                n => Err(format!("{n} ingredients")),
            },
            _ => Ok(()),
        }
    }

    /// The parameters of a bonus formula: two of them require some.
    fn formula(&mut self, v: &Map<String, Value>) -> Checked {
        let none = Map::new();
        let parameters = field(v, "parameters").map_or(Ok(&none), object)?;
        let needed: &[Field] = match id(text(&v["formula"])?).as_deref() {
            Some("minecraft:binomial_with_bonus_count") => {
                const { &[req("extra", Kind::Number), req("probability", Kind::Number)] }
            }
            Some("minecraft:uniform_bonus_count") => const { &[req("bonusMultiplier", Kind::Number)] },
            _ => &[],
        };
        self.fields(parameters, needed)
    }

    /// `mode` and what goes with it: what becomes of the former values of a list of `max` at most.
    fn edit(&mut self, v: &Map<String, Value>, max: i32) -> Checked {
        match text(field(v, "mode").ok_or("no mode")?)? {
            "append" | "replace_all" => Ok(()),
            "insert" => self.fields(v, &[opt("offset", NATURAL)]),
            "replace_section" => self.fields(v, &[opt("offset", NATURAL), opt("size", Kind::Int(0, max))]),
            _ => Err("mode: unknown value".into()),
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
            Kind::Number => refused_if(!v.is_number(), "not a number"),
            Kind::Bool => {
                let boolean = if self.frozen.is_some() { v.is_boolean() } else { v.is_number() };
                refused_if(!boolean, "not a boolean")
            }
            Kind::Int(low, high) => {
                let n = int(v)?;
                if (*low..=*high).contains(&n) { Ok(()) } else { Err(format!("{n} is not between {low} and {high}")) }
            }
            Kind::Between(low, high) => {
                let n = real(v)? as f32;
                if (*low..=*high).contains(&n) { Ok(()) } else { Err(format!("{n} is not between {low} and {high}")) }
            }
            Kind::Hex(length) => {
                let digits = text(v)?.strip_prefix('#').ok_or("no #")?;
                let color = digits.len() == *length && digits.bytes().all(|c| c.is_ascii_hexdigit());
                refused_if(!color, "not a color")
            }
            Kind::Ints(allowed) => bounds(v, |v| int(v).map(f64::from), *allowed),
            Kind::Reals => bounds(v, real, None),
            Kind::Text => text(v).map(drop),
            Kind::Short(longest) => refused_if(text(v)?.encode_utf16().count() > *longest, "too long"),
            Kind::Message => {
                let text = rc_commands::text_schema::read(&tag_of(&data(v)?), Some(&*self.names));
                text.error.map_or(Ok(()), Err)
            }
            Kind::Pages => {
                let book = serde_json::json!({ "title": "", "author": "", "pages": v });
                self.component("minecraft:written_book_content", &book)
            }
            Kind::Particle => {
                let written = text(field(object(v)?, "type").ok_or("no type")?)?;
                self.entry("minecraft:particle_type", written)?;
                let options = format!("{written}{}", tag_text(&tag_of(&data(&no_boolean(v))?)));
                crate::commands::cmds_basic::check_particle(&self.names, &options)?;
                match id(written).as_deref() {
                    Some("minecraft:item") => self.fields(object(v)?, &[req("item", Kind::Stack)]),
                    _ => Ok(()),
                }
            }
            Kind::Word(words) => refused_if(!words.contains(&text(v)?), "unknown value"),
            Kind::KnownId(ids) => {
                let written = id(text(v)?).unwrap_or_default();
                let known = written.strip_prefix("minecraft:").is_some_and(|name| ids.contains(&name));
                refused_if(!known, "unknown value")
            }
            Kind::Id => refused_if(id(text(v)?).is_none(), "not an id"),
            Kind::Slot => refused_if(rc_commands::args::slot_count(text(v)?).is_none(), "unknown slot"),
            Kind::DataPath => refused_if(!rc_commands::args::is_nbt_path(text(v)?), "not a path"),
            Kind::Nbt => {
                let compound = if v.is_object() {
                    !holds_null(v)
                } else {
                    matches!(crate::commands::snbt::parse(text(v)?), Ok(Nbt::Compound(_)))
                };
                refused_if(!compound, "not a compound")
            }
            Kind::Components | Kind::Patch => self.components(v, matches!(kind, Kind::Patch)),
            Kind::Tests => self.tests(v),
            Kind::Item => self.item(v),
            Kind::Stack | Kind::Transmuted if v.is_string() => self.item(v),
            Kind::Stack | Kind::Transmuted => {
                let v = object(v)?;
                self.fields(v, &[("id", matches!(kind, Kind::Stack), Kind::Item)])?;
                self.fields(v, &[opt("count", Kind::Int(1, 99)), opt("components", Kind::Patch)])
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
            Kind::Named(folder) => {
                let named = id(text(v)?).ok_or("not an id")?;
                self.exists(folder, &named)
            }
            Kind::Several(folder) => self.several(folder, v),
            Kind::LootEntry => {
                let v = object(v)?;
                self.fields_of_type(v, "type", v, "minecraft:loot_pool_entry_type", LOOT_ENTRIES)?;
                self.fields(v, LOOT_ENTRY)
            }
            Kind::Level if v.is_number() => Ok(()),
            Kind::Level => {
                let v = object(v)?;
                let registry = "minecraft:enchantment_level_based_value_type";
                let amount = self.fields_of_type(v, "type", v, registry, LEVEL_AMOUNTS)?;
                let empty = amount == "clamped" && real(&v["max"])? as f32 <= real(&v["min"])? as f32;
                refused_if(empty, "max is not higher than min")
            }
            Kind::Entity => {
                distinct(object(v)?)?;
                for (part, v) in object(v)? {
                    self.entry("minecraft:entity_sub_predicate_type", part)?;
                    let name = id(part).unwrap_or_default();
                    let name = name.strip_prefix("minecraft:").unwrap_or(&name);
                    if let Some((_, holds)) = ENTITY.iter().find(|(names, _)| names.split(' ').any(|n| n == name)) {
                        self.kind(holds, v).map_err(|why| format!("{part}: {why}"))?;
                    }
                }
                Ok(())
            }
            Kind::List(of) => list(v)?.iter().try_for_each(|v| self.kind(of, v)),
            Kind::Sized(of, fewest, most) => {
                let all = list(v)?;
                refused_if(!(*fewest..=*most).contains(&all.len()), "wrong number of elements")?;
                all.iter().try_for_each(|v| self.kind(of, v))
            }
            Kind::OneOrMore(of) => match v.as_array() {
                Some(all) if all.is_empty() => Err("empty".into()),
                Some(all) => all.iter().try_for_each(|v| self.kind(of, v)),
                None => self.kind(of, v),
            },
            Kind::Edit(of, most) => {
                let v = object(v)?;
                let values = list(field(v, "values").ok_or("no values")?)?;
                refused_if(values.len() > *most as usize, "too many values")?;
                values.iter().try_for_each(|v| self.kind(of, v))?;
                self.edit(v, *most)
            }
            Kind::Weighted(of) => {
                let choices = list(v)?;
                for choice in choices {
                    let choice = object(choice)?;
                    self.kind(of, field(choice, "data").ok_or("no data")?)?;
                    self.kind(&NATURAL, field(choice, "weight").ok_or("no weight")?)?;
                }
                refused_if(choices.is_empty(), "empty")
            }
            Kind::Values(keys, of) => {
                if matches!(keys, Kind::Entry(_) | Kind::Id) {
                    distinct(object(v)?)?;
                }
                for (key, v) in object(v)? {
                    self.kind(keys, &Value::String(key.clone()))?;
                    self.kind(of, v).map_err(|why| format!("{key}: {why}"))?;
                }
                Ok(())
            }
            Kind::Fields(fields) => self.fields(object(v)?, fields),
            Kind::Typed(registry, types) => {
                let v = object(v)?;
                self.fields_of_type(v, "type", v, registry, types).map(drop)
            }
            Kind::Or(first, second) => {
                self.kind(first, v).or_else(|why| {
                    self.kind(second, v).map_err(|other| if v.is_object() { other } else { why })
                })
            }
        }
    }

    /// Values of item components. In a `patch`, `!id` removes one: its value is an object, not read.
    fn components(&self, v: &Value, patch: bool) -> Checked {
        let mut seen = HashSet::new();
        for (key, v) in object(v)? {
            let removed = key.strip_prefix('!').filter(|_| patch);
            let name = removed.unwrap_or(key);
            self.entry(COMPONENT, name)?;
            let component = id(name).unwrap_or_default();
            if rc_commands::components::is_transient(&component) {
                return Err(format!("{component} is never saved"));
            }
            let valid = match removed {
                Some(_) => object(v).map(drop),
                None => self.component(&component, v),
            };
            valid.map_err(|why| format!("{key}: {why}"))?;
            if !seen.insert((removed.is_some(), component)) {
                return Err(format!("{key}: twice"));
            }
        }
        Ok(())
    }

    /// The value of the component `id`.
    fn component(&self, id: &str, v: &Value) -> Checked {
        if FREE_DATA.contains(&id) && holds_null(v) {
            return Err("a null".into());
        }
        rc_commands::components::check(id, &data(v)?, Some(&*self.names))
    }

    /// What components must be. A component without a predicate of its own only has to be there:
    /// its value is an object, not read.
    fn tests(&mut self, v: &Value) -> Checked {
        distinct(object(v)?)?;
        for (key, v) in object(v)? {
            let name = id(key).unwrap_or_default();
            let name = name.strip_prefix("minecraft:").unwrap_or(&name);
            let holds = COMPONENT_TESTS.iter().find(|(names, _)| names.split(' ').any(|n| n == name));
            let holds = match holds {
                Some((_, holds)) => holds,
                None => self.entry(COMPONENT, key).map(|()| &Kind::Object)?,
            };
            self.kind(holds, v).map_err(|why| format!("{key}: {why}"))?;
        }
        Ok(())
    }

    /// `written` is the id of an entry of `registry`; a registry the server does not keep is not
    /// checked.
    fn entry(&self, registry: &str, written: &str) -> Checked {
        let entry = id(written).ok_or_else(|| format!("{written} is not an id"))?;
        let known = match &self.frozen {
            None => !self.names.has_registry(registry) || self.names.contains(registry, &entry),
            Some(frozen) => match frozen.synced.iter().find(|(name, _)| name == registry) {
                Some((_, entries)) => entries.contains(&entry),
                None if registry == STRUCTURE => frozen.structures.contains(&entry),
                None => frozen.data.registry(registry).is_none_or(|r| r.id(&entry).is_some()),
            },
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
        let known = match self.frozen {
            None => !self.names.has_registry(registry) || self.names.has_tag(registry, &tag),
            Some(_) => self.tags.get(registry).is_none_or(|tags| tags.contains(tag.as_str())),
        };
        if known { Ok(()) } else { Err(format!("missing tag #{tag}")) }
    }

    fn item(&self, v: &Value) -> Checked {
        let item = text(v)?;
        if id(item).as_deref() == Some("minecraft:air") { Err("air".into()) } else { self.entry(ITEM, item) }
    }

    fn one(&mut self, folder: &'static str, v: &Value) -> Checked {
        let Some(named) = v.as_str().and_then(id) else { return self.in_place(folder, v) };
        self.exists(folder, &named)
    }

    /// `named` is a definition of the folder.
    fn exists(&self, folder: &'static str, named: &str) -> Checked {
        let known = match self.frozen {
            None => {
                let registry = format!("minecraft:{folder}");
                !self.names.has_registry(&registry) || self.names.contains(&registry, named)
            }
            Some(_) => self.ids[folder].contains(named),
        };
        if known { Ok(()) } else { Err(format!("{folder} {named} does not exist")) }
    }

    fn several(&mut self, folder: &'static str, v: &Value) -> Checked {
        match v {
            // The elements of a list are neither lists nor tags themselves.
            Value::Array(all) if all.iter().any(Value::is_array) => Err("a list in a list".into()),
            Value::Array(all) if all.iter().any(|v| v.as_str().is_some_and(|s| s.starts_with('#'))) => {
                Err("a tag in a list".into())
            }
            Value::Array(all) => all.iter().try_for_each(|v| self.one(folder, v)),
            Value::String(s) if s.starts_with('#') => {
                let tag = id(&s[1..]).ok_or_else(|| format!("{s} is not a tag"))?;
                let known = match self.frozen {
                    None => {
                        let registry = format!("minecraft:{folder}");
                        !self.names.has_registry(&registry) || self.names.has_tag(&registry, &tag)
                    }
                    Some(_) => self.folder_tags[folder].contains_key(&tag),
                };
                if known { Ok(()) } else { Err(format!("missing tag #{tag}")) }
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

/// Components of free data: nothing in it may be `null`.
const FREE_DATA: [&str; 4] =
    ["minecraft:custom_data", "minecraft:entity_data", "minecraft:bucket_entity_data", "minecraft:block_entity_data"];

fn holds_null(v: &Value) -> bool {
    match v {
        Value::Array(all) => all.iter().any(holds_null),
        Value::Object(fields) => fields.values().any(holds_null),
        _ => v.is_null(),
    }
}

/// `v` with its booleans as text: no option of a particle is a boolean, and the commands would read
/// one as a number.
fn no_boolean(v: &Value) -> Value {
    match v {
        Value::Bool(b) => b.to_string().into(),
        Value::Array(all) => all.iter().map(no_boolean).collect(),
        Value::Object(fields) => fields.iter().map(|(k, v)| (k.clone(), no_boolean(v))).collect(),
        _ => v.clone(),
    }
}

/// A key of `v` is an id: the same one twice, with and without its namespace, is refused.
fn distinct(v: &Map<String, Value>) -> Checked {
    let mut seen = HashSet::new();
    match v.keys().find(|key| !seen.insert(id(key).unwrap_or_else(|| (*key).clone()))) {
        Some(key) => Err(format!("{key}: twice")),
        None => Ok(()),
    }
}

/// A value in the form the commands read. Numbers keep their value, not their type; a field
/// written `null` is missing.
fn data(v: &Value) -> Result<snbt::Value, String> {
    Ok(match v {
        Value::Null => return Err("no value".into()),
        Value::Bool(b) => snbt::Value::Bool(*b),
        Value::Number(n) => {
            let real = || Num::Double(n.as_f64().unwrap_or_default());
            snbt::Value::Number(n.as_i64().map_or_else(real, Num::Long))
        }
        Value::String(s) => snbt::Value::Str(s.clone()),
        Value::Array(all) => snbt::Value::List(all.iter().map(data).collect::<Result<_, _>>()?),
        Value::Object(fields) => {
            let written = fields.iter().filter(|(_, v)| !v.is_null());
            let read = written.map(|(k, v)| Ok((k.clone(), data(v)?)));
            snbt::Value::Compound(read.collect::<Result<_, String>>()?)
        }
    })
}

/// No effect twice in a stew.
fn distinct_effects(v: &Map<String, Value>) -> Checked {
    let mut seen = HashSet::new();
    let twice = |effect: &Value| !seen.insert(effect["type"].as_str().and_then(id));
    let effects = field(v, "effects").and_then(Value::as_array);
    if effects.into_iter().flatten().any(twice) { Err("effects: the same one twice".into()) } else { Ok(()) }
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
    if rows.iter().flatten().all(|&symbol| symbol == u16::from(b' ')) {
        return Err("pattern: blank".into());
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
        let data = Arc::new(rc_testdata::version_data().expect("game data cache missing"));
        let jar = crate::registries::client_jar(&data).expect("client jar missing");
        (Jar::read(&jar).expect("jar"), data)
    }

    /// Refusal of the base pack with these files placed on top.
    fn with(vanilla: &(Jar, Arc<rc_data::VersionData>), files: &[(&str, &str)]) -> Option<String> {
        let mut jar = Jar { files: vanilla.0.files.clone(), origins: Default::default(), generation: Default::default() };
        for (path, json) in files {
            jar.files.insert(format!("data/t/{path}.json"), Arc::from(json.as_bytes()));
        }
        // The dynamic registries stay those of the base pack.
        let ids = |dir: &str| vanilla.0.resources_in(dir).into_iter().map(|(id, ..)| id).collect::<Vec<String>>();
        let synced: Vec<(String, Vec<String>)> = crate::registries::SYNCED
            .iter()
            .map(|registry| ((*registry).to_owned(), ids(registry.trim_start_matches("minecraft:"))))
            .collect();
        let tags = crate::registries::tags_for(&jar, &vanilla.1, &synced);
        let mut commands = rc_commands::Data::from_shared_version(&vanilla.1);
        for (registry, ids) in &synced {
            commands.set_registry(registry, ids.clone());
        }
        let structures = ids("worldgen/structure");
        let frozen = Frozen { data: &vanilla.1, synced: &synced, structures: &structures, commands: &commands };
        refusal(&jar, frozen, &tags)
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
            let mut jar = Jar { files: v.0.files.clone(), origins: Default::default(), generation: Default::default() };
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
            // The table a container receives is not followed: it may be the one being read.
            ("loot_table/a", r#"{"modifier":{"type":"set_loot_table","loot_table_id":"t:a"}}"#),
            ("item_modifier/a", r#"{"type":"set_loot_table","loot_table_id":"chests/simple_dungeon","seed":1}"#),
            (
                "item_modifier/a",
                r#"{"type":"apply_bonus","enchantment":"fortune","formula":"minecraft:uniform_bonus_count","parameters":{"bonusMultiplier":1}}"#,
            ),
            ("item_modifier/a", r#"{"type":"apply_bonus","enchantment":"fortune","formula":"ore_drops"}"#),
            (
                "item_modifier/a",
                r#"{"type":"set_custom_model_data","floats":{"values":[1.5],"mode":"append"},"colors":{"values":[1,[1,0.5,0]],"mode":"replace_section","size":2}}"#,
            ),
            (
                "item_modifier/a",
                r#"{"type":"set_fireworks","explosions":{"values":[{"shape":"star","colors":[1]}],"mode":"insert","offset":1},"flight_duration":2}"#,
            ),
            ("item_modifier/a", r#"{"type":"set_custom_data","tag":"{a:1b}"}"#),
            (
                "item_modifier/a",
                r#"{"type":"copy_custom_data","source":{"type":"storage","source":"t:a"},"ops":[{"source":"a.b[0]","target":"\"c d\"","op":"merge"}]}"#,
            ),
            ("item_modifier/a", r##"{"type":"exploration_map","destination":"#village","zoom":3}"##),
            (
                "predicate/a",
                r##"{"type":"entity_properties","entity":"this","predicate":{"minecraft:flags":{"is_baby":true},"location":{"biomes":"#is_forest","structures":"mansion","light":{"light":{"max":7}},"block":{"state":{"lit":"true","age":{"min":"1"}}}},"slots":{"hotbar.*":{"count":{"min":2}}},"type_specific/player":{"stats":[{"type":"mined","stat":"stone","value":3}],"advancements":{"t:a":{"c":true}}}}}"##,
            ),
            (
                "predicate/a",
                r#"{"type":"random_chance_with_enchanted_bonus","unenchanted_chance":0,"enchantment":"looting","enchanted_chance":{"type":"clamped","value":{"type":"linear","base":1,"per_level_above_first":2},"min":0,"max":1}}"#,
            ),
            (
                "recipe/a",
                r#"{"type":"crafting_transmute","input":"stone","material":"stick","material_count":{"min":1,"max":8.9},"result":"stone"}"#,
            ),
            ("tags/recipe/a", r#"{"values":["t:absent","Not An Id"]}"#),
            (
                "loot_table/a",
                r##"{"pools":[{"rolls":1,"entries":[{"type":"tag","items":"#planks","expand":true},{"type":"loot_table","value":"chests/simple_dungeon","expand":false}]}]}"##,
            ),
            // Components: a patch may remove some, a filter gives values or partial predicates.
            (
                "item_modifier/a",
                r#"{"type":"set_components","components":{"!damage":{},"minecraft:max_stack_size":16,"rarity":"epic","custom_data":{"a":[1]},"unbreakable":{}}}"#,
            ),
            (
                "recipe/a",
                r#"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"!lore":{},"lore":["a"]}}}"#,
            ),
            (
                "predicate/a",
                r##"{"type":"match_tool","predicate":{"components":{"damage":3},"predicates":{"damage":{"durability":{"min":1}},"custom_name":{},"map_post_processing":{},"enchantments":[{"enchantments":"#exclusive_set/damage","levels":{"min":1}}],"custom_data":"{a:1b}","container":{"items":{"contains":[{"items":"stone"}],"size":2}},"attribute_modifiers":{"modifiers":{"count":[{"test":{"attribute":"armor","slot":"head"},"count":1}]}},"villager/variant":["plains"]}}}"##,
            ),
            // Neither a chance nor a number of dyes is followed.
            (
                "predicate/a",
                r#"{"type":"random_chance","chance":{"type":"conditional","condition":"t:a","on_true":1}}"#,
            ),
            (
                "item_modifier/a",
                r#"{"type":"set_random_dyes","number_of_dyes":{"type":"conditional","condition":{"type":"weather_check"},"on_true":1}}"#,
            ),
            // What an environment attribute is compared to.
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"visual/sky_color","value":"#00ffAA"}"##,
            ),
            (
                "predicate/a",
                r#"{"type":"environment_attribute_check","attribute":"visual/cloud_color","value":[1,1,1,0.5]}"#,
            ),
            (
                "predicate/a",
                r#"{"type":"environment_attribute_check","attribute":"gameplay/sky_light_level","value":15}"#,
            ),
            (
                "predicate/a",
                r#"{"type":"environment_attribute_check","attribute":"gameplay/eyeblossom_open","value":true}"#,
            ),
            (
                "predicate/a",
                r#"{"type":"environment_attribute_check","attribute":"gameplay/villager_activity","value":"rest"}"#,
            ),
            // Components, texts and particles as the commands read them.
            (
                "recipe/a",
                r##"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"enchantments":{"sharpness":255},"food":{"nutrition":1,"saturation":0.5}}}}"##,
            ),
            (
                "recipe/a",
                r##"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"custom_data":"{a:1b}","dyed_color":[1,0.5,0],"profile":"Steve","potion_contents":"swiftness"}}}"##,
            ),
            (
                "recipe/a",
                r##"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"custom_data":{"a":[1,"b",{}]},"enchantment_glint_override":true,"block_state":{"lit":"true"}}}}"##,
            ),
            (
                "recipe/a",
                r##"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"custom_name":{"text":"a","bold":null},"item_name":{"translate":"a","with":[1,true,"b",{"text":"c"}]}}}}"##,
            ),
            (
                "recipe/a",
                r##"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"custom_name":{"selector":"@e[type=#t:absent]"},"lore":[["a",{"text":"b","color":"#1"}]]}}}"##,
            ),
            (
                "recipe/a",
                r##"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"custom_name":{"nbt":"a","storage":"a","interpret":1}}}}"##,
            ),
            (
                "item_modifier/a",
                r##"{"type":"set_written_book_pages","pages":[{"raw":"a","filtered":"b"},{"text":"c"},"d"],"mode":"append"}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"entity_properties","entity":"this","predicate":{"slots":{"hotbar.0":{},"container.0":{}}}}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"visual/default_dripstone_particle","value":{"type":"dust","color":[1,0,0],"scale":1}}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"visual/default_dripstone_particle","value":{"type":"block","block_state":"stone"}}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"visual/default_dripstone_particle","value":{"type":"flame"}}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"visual/ambient_particles","value":[{"particle":{"type":"ash"},"probability":0.5}]}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"audio/background_music","value":{"default":{"sound":{"sound_id":"music.absent","range":"far"},"min_delay":1,"max_delay":0}}}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"audio/ambient_sounds","value":{"loop":"ambient.cave","mood":{"sound":"ambient.cave","tick_delay":1,"block_search_extent":1,"offset":2},"additions":{"sound":"ambient.cave","tick_chance":1}}}"##,
            ),
            (
                "predicate/a",
                r##"{"type":"environment_attribute_check","attribute":"gameplay/natural_mob_spawns","value":{"spawns_by_category":{"monster":[{"type":"zombi"}]},"spawn_costs":{"zombie":{"energy_budget":1,"charge":1}}}}"##,
            ),
        ] {
            assert_eq!(with(&v, &[(path, json)]), None, "{path}: {json}");
        }
        // A component may name a tag the pack itself adds.
        let own_tag = [
            ("tags/block/new", r#"{"values":["stone"]}"#),
            (
                "recipe/a",
                r##"{"type":"stonecutting","ingredient":"stone","result":{"id":"stone","components":{"can_break":{"blocks":"#t:new"}}}}"##,
            ),
        ];
        assert_eq!(with(&v, &own_tag), None);
        assert!(with(&v, &own_tag[1..]).is_some_and(|r| r.contains("Missing tag")));
    }

    /// Every environment attribute has the form of its value.
    #[test]
    fn every_environment_attribute_is_known() {
        let (_, data) = vanilla();
        let known = |id: &str| {
            let name = id.strip_prefix("minecraft:").unwrap_or(id);
            ATTRIBUTE_VALUES.iter().filter(|(names, _)| names.split_whitespace().any(|n| n == name)).count()
        };
        let registry = data.registry("minecraft:environment_attribute").expect("registry").shared();
        let entries: Vec<&str> = registry.iter().map(|id| &**id).collect();
        assert!(!entries.is_empty());
        for id in entries {
            assert_eq!(known(id), 1, "{id}");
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
            (
                "advancement/a",
                r#"{"display":{"icon":"stone","title":{"txt":"a"},"description":"d","background":"block/stone"},"criteria":{"c":{"trigger":"tick"}}}"#,
                "title: Failed to parse",
            ),
            ("advancement/a", root("").as_str(), "without a background"),
            ("advancement/a", root(r#","background":"block/stone"},"parent":"t:b","x":{"y":1"#).as_str(), "not a root"),
        ] {
            let refused = with(&v, &[(path, json)]);
            assert!(refused.as_ref().is_some_and(|r| r.contains(why)), "{path}: {json}\n{refused:?}");
        }
        // Inside a modifier, a condition, a slot source, a criterion or a recipe of this type.
        for (path, type_, rest, why) in [
            ("item_modifier/a", "set_loot_table", r#""loot_table_id":"t:absent""#, "does not exist"),
            ("item_modifier/a", "set_loot_table", r#""loot_table_id":{}"#, "not a string"),
            // Who and what is asked about.
            ("item_modifier/a", "fill_player_head", r#""entity":"thiss""#, "unknown value"),
            ("item_modifier/a", "fill_player_head", r#""entity":"minecraft:this""#, "unknown value"),
            ("item_modifier/a", "set_name", r#""entity":"thiss""#, "unknown value"),
            ("item_modifier/a", "set_lore", r#""lore":[],"mode":"append","entity":"thiss""#, "unknown value"),
            ("item_modifier/a", "copy_name", r#""source":"tool""#, "unknown value"),
            ("item_modifier/a", "copy_components", r#""source":"thiss""#, "unknown value"),
            ("item_modifier/a", "copy_custom_data", r#""source":"thiss","ops":[]"#, "unknown value"),
            (
                "item_modifier/a",
                "copy_custom_data",
                r#""source":{"type":"storage","source":"T:a"},"ops":[]"#,
                "not an id",
            ),
            (
                "item_modifier/a",
                "copy_custom_data",
                r#""source":"this","ops":[{"source":"a","target":"b","op":"mix"}]"#,
                "unknown value",
            ),
            (
                "item_modifier/a",
                "copy_custom_data",
                r#""source":"this","ops":[{"source":"a..b","target":"b","op":"merge"}]"#,
                "not a path",
            ),
            ("predicate/a", "entity_properties", r#""entity":"thiss""#, "unknown value"),
            ("predicate/a", "entity_scores", r#""entity":"thiss","scores":{}"#, "unknown value"),
            ("slot_source/a", "slot_range", r#""source":"thiss","slots":"contents""#, "unknown value"),
            ("slot_source/a", "slot_range", r#""slots":"hotbar.9""#, "unknown slot"),
            ("context_int_provider/a", "score", r#""score":"s","target":"thiss""#, "unknown value"),
            ("context_int_provider/a", "score", r#""score":"s","target":{"type":"fixed"}"#, "no name"),
            // Fields that were not read.
            (
                "item_modifier/a",
                "apply_bonus",
                r#""enchantment":"fortune","formula":"binomial_with_bonus_count""#,
                "no extra",
            ),
            (
                "item_modifier/a",
                "apply_bonus",
                r#""enchantment":"fortune","formula":"uniform_bonus_count","parameters":{}"#,
                "no bonusMultiplier",
            ),
            ("item_modifier/a", "set_custom_model_data", r#""floats":{"values":[1]}"#, "no mode"),
            ("item_modifier/a", "set_custom_model_data", r#""colors":{"values":[[1,2]],"mode":"append"}"#, "colors"),
            (
                "item_modifier/a",
                "set_custom_model_data",
                r#""flags":{"values":[],"mode":"insert","offset":-1}"#,
                "-1 is not between",
            ),
            (
                "item_modifier/a",
                "set_fireworks",
                r#""explosions":{"values":[],"mode":"replace_section","size":257}"#,
                "257 is not between",
            ),
            ("item_modifier/a", "set_fireworks", r#""explosions":{"values":[{}],"mode":"append"}"#, "no shape"),
            ("item_modifier/a", "set_firework_explosion", r#""shape":"heart""#, "unknown value"),
            // Rules on the values.
            ("item_modifier/a", "modify_contents", r#""component":"lore","modifier":[]"#, "unknown value"),
            ("item_modifier/a", "set_contents", r#""component":"lore","entries":[]"#, "unknown value"),
            ("slot_source/a", "contents", r#""component":"lore","slot_source":[]"#, "unknown value"),
            ("slot_source/a", "limit_slots", r#""limit":0,"slot_source":[]"#, "0 is not between"),
            ("predicate/a", "table_bonus", r#""enchantment":"fortune","chances":[]"#, "number of elements"),
            ("item_modifier/a", "set_book_cover", r#""generation":4"#, "4 is not between"),
            (
                "item_modifier/a",
                "set_stew_effect",
                r#""effects":[{"type":"speed","duration":1},{"type":"minecraft:speed","duration":2}]"#,
                "twice",
            ),
            (
                "item_modifier/a",
                "set_attributes",
                r#""modifiers":[{"id":"t:a","attribute":"armor","operation":"add_value","amount":1,"slot":[]}]"#,
                "slot: empty",
            ),
            (
                "item_modifier/a",
                "set_attributes",
                r#""modifiers":[{"id":"t:a","attribute":"armor","operation":"add_value","amount":1,"slot":"foot"}]"#,
                "unknown value",
            ),
            ("item_modifier/a", "exploration_map", r#""destination":"t:absent""#, "worldgen/structure"),
            ("item_modifier/a", "exploration_map", r##""destination":"#t:absent""##, "missing tag"),
            (
                "item_modifier/a",
                "set_banner_pattern",
                r#""append":true,"patterns":[{"pattern":"base","color":"pinkk"}]"#,
                "color",
            ),
            ("item_modifier/a", "set_custom_data", r#""tag":"{a:""#, "not a compound"),
            ("item_modifier/a", "sequence", r##""functions":["#t:b"]"##, "a tag in a list"),
            ("predicate/a", "time_check", r#""clock":"t:absent","value":1"#, "unknown minecraft:world_clock"),
            (
                "predicate/a",
                "environment_attribute_check",
                r#""attribute":"t:absent","value":1"#,
                "environment_attribute",
            ),
            ("context_int_provider/a", "environment_attribute", r#""attribute":"visual/sun_angle""#, "unknown value"),
            (
                "predicate/a",
                "random_chance_with_enchanted_bonus",
                r#""unenchanted_chance":1.5,"enchanted_chance":1,"enchantment":"looting""#,
                "between 0 and 1",
            ),
            (
                "context_float_provider/a",
                "enchantment_level",
                r#""amount":{"type":"clamped","value":1,"min":1,"max":1}"#,
                "not higher",
            ),
            // What a place, a block or an entity must be.
            ("predicate/a", "match_block", r#""state":{"lit":true}"#, "lit: not"),
            ("predicate/a", "location_check", r#""predicate":{"biomes":"t:absent"}"#, "worldgen/biome"),
            (
                "predicate/a",
                "location_check",
                r#""predicate":{"light":{"light":{"min":2,"max":1}}}"#,
                "higher than max",
            ),
            (
                "predicate/a",
                "entity_properties",
                r#""entity":"this","predicate":{"flag":{}}"#,
                "entity_sub_predicate_type",
            ),
            (
                "predicate/a",
                "entity_properties",
                r#""entity":"this","predicate":{"vehicle":{"entity_type":"t:absent"}}"#,
                "unknown minecraft:entity_type",
            ),
            ("predicate/a", "damage_source_properties", r##""predicate":{"tags":[{"id":"#is_fire"}]}"##, "no expected"),
            // Recipes.
            (
                "recipe/a",
                "stonecutting",
                r#""ingredient":"stone","result":"stone","show_notification":"no""#,
                "show_notification",
            ),
            (
                "recipe/a",
                "crafting_transmute",
                r#""input":"stone","material":"stick","result":"stone","material_count":{"min":1}"#,
                "out of bounds",
            ),
            (
                "recipe/a",
                "crafting_special_bookcloning",
                r#""source":"stone","material":"stick","result":"stone","allowed_generations":3"#,
                "out of bounds",
            ),
            (
                "recipe/a",
                "crafting_dye",
                r#""target":"stone","dye":"stick","result":"stone","category":"food""#,
                "category: unknown",
            ),
            (
                "recipe/a",
                "crafting_special_firework_star",
                r#""shapes":{"heart":"stone"},"trail":"stone","twinkle":"stone","fuel":"stone","dye":"stone","result":"stone""#,
                "shapes: unknown",
            ),
            (
                "recipe/a",
                "brewing",
                r#""input":{"item":"potion","potion_contents":{"potions":"t:absent"}},"reagent":{"item":"stick"},"output":"potion""#,
                "unknown minecraft:potion",
            ),
            // Components, in a patch then in a filter.
            (
                "item_modifier/a",
                "set_components",
                r##""components":{"max_stack_sizee":1}"##,
                "unknown minecraft:data_component_type",
            ),
            (
                "item_modifier/a",
                "set_components",
                r##""components":{"!max_stack_sizee":{}}"##,
                "unknown minecraft:data_component_type",
            ),
            ("item_modifier/a", "set_components", r##""components":{"max_stack_size":500}"##, "within range [1;99]"),
            ("item_modifier/a", "set_components", r##""components":{"damage":-1}"##, "non-negative"),
            ("item_modifier/a", "set_components", r##""components":{"rarity":"legendary"}"##, "Unknown element name"),
            ("item_modifier/a", "set_components", r##""components":{"food":5}"##, "Not a map"),
            ("item_modifier/a", "set_components", r##""components":{"damage":null}"##, "no value"),
            ("item_modifier/a", "set_components", r##""components":{"!damage":1}"##, "not an object"),
            ("item_modifier/a", "set_components", r##""components":{"map_post_processing":1}"##, "never saved"),
            ("item_modifier/a", "set_components", r##""components":{"damage":1,"minecraft:damage":2}"##, "twice"),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"max_stack_size":500}}"##,
                "within range [1;99]",
            ),
            (
                "recipe/a",
                "crafting_transmute",
                r##""input":"stone","material":"stick","result":{"components":{"lor":[]}}"##,
                "data_component_type",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"components":{"max_stack_sizee":1}}"##,
                "unknown minecraft:data_component_type",
            ),
            ("predicate/a", "match_tool", r##""predicate":{"components":{"!damage":{}}}"##, "not an id"),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"components":{"max_stack_size":500}}"##,
                "within range [1;99]",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"damagee":{}}}"##,
                "unknown minecraft:data_component_type",
            ),
            ("predicate/a", "match_tool", r##""predicate":{"predicates":{"custom_name":1}}"##, "not an object"),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"damage":{"damage":{"min":2,"max":1}}}}"##,
                "higher than max",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"enchantments":[{"enchantments":"t:absent"}]}}"##,
                "unknown minecraft:enchantment",
            ),
            ("predicate/a", "match_tool", r##""predicate":{"predicates":{"stored_enchantments":{}}}"##, "not a list"),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"potion_contents":{"potions":"t:absent"}}}"##,
                "unknown minecraft:potion",
            ),
            ("predicate/a", "match_tool", r##""predicate":{"predicates":{"custom_data":"{a:"}}"##, "not a compound"),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"container":{"items":{"contains":[{"items":"t:absent"}]}}}}"##,
                "unknown minecraft:item",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"bundle_contents":{"items":{"count":[{"test":{}}]}}}}"##,
                "no count",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"firework_explosion":{"shape":"heart"}}}"##,
                "unknown value",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"fireworks":{"flight_duration":"long"}}}"##,
                "flight_duration",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"writable_book_content":{"pages":{"contains":[1]}}}}"##,
                "not a string",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"written_book_content":{"author":1}}}"##,
                "not a string",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"attribute_modifiers":{"modifiers":{"contains":[{"operation":"add"}]}}}}"##,
                "unknown value",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"trim":{"pattern":"t:absent"}}}"##,
                "unknown minecraft:trim_pattern",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"jukebox_playable":{"song":"t:absent"}}}"##,
                "unknown minecraft:jukebox_song",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"villager/variant":"t:absent"}}"##,
                "unknown minecraft:villager_type",
            ),
            ("predicate/a", "match_block", r##""components":{"lockk":{}}"##, "data_component_type"),
            ("predicate/a", "match_block", r##""predicates":{"lockk":{}}"##, "data_component_type"),
            (
                "predicate/a",
                "entity_properties",
                r##""entity":"this","predicate":{"components":{"pig/variantt":"cold"}}"##,
                "data_component_type",
            ),
            (
                "predicate/a",
                "entity_properties",
                r##""entity":"this","predicate":{"predicates":{"pig/variantt":{}}}"##,
                "data_component_type",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/sky_color","value":"#00ffa""##,
                "not a color",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/cloud_color","value":"#00ffaa""##,
                "not a color",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/sun_angle","value":"noon""##,
                "not a number",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/sky_light_level","value":16"##,
                "16 is not between",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/star_brightness","value":1.5"##,
                "1.5 is not between",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/fog_end_distance","value":-1"##,
                "-1 is not between",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/fast_lava","value":"yes""##,
                "boolean",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/moon_phase","value":"full""##,
                "unknown value",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/eyeblossom_open","value":"maybe""##,
                "unknown value",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/villager_activity","value":"nap""##,
                "unknown minecraft:activity",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/bed_rule","value":{"can_sleep":"always"}"##,
                "no can_set_spawn",
            ),
            // What a component holds.
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"food":{}}}"##,
                "No key nutrition",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"enchantments":{"sharpnes":5}}}"##,
                "Failed to get element minecraft:sharpnes",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"enchantments":{"sharpness":256}}}"##,
                "Value 256 outside of range [1:255]",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"custom_name":{"txt":"a"}}}"##,
                "No matching codec found",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"custom_name":{"text":"a","color":"pinkish"}}}"##,
                "Invalid color name",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"custom_name":{"selector":"@e[type=t:absent]"}}}"##,
                "No matching codec found",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"unbreakable":true}}"##,
                "Not a map",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"can_break":{"blocks":"#t:absent"}}}"##,
                "Missing tag",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"jukebox_playable":"t:absent"}}"##,
                "Failed to get element t:absent",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"custom_data":{"a":[null]}}}"##,
                "a null",
            ),
            ("predicate/a", "match_tool", r##""predicate":{"components":{"food":{}}}"##, "No key nutrition"),
            // A number is not a boolean, nor the reverse.
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"enchantment_glint_override":1}}"##,
                "Not a boolean",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"max_stack_size":true}}"##,
                "Not a number",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"dyed_color":[true,1,1]}}"##,
                "Not a number",
            ),
            (
                "recipe/a",
                "stonecutting",
                r##""ingredient":"stone","result":{"id":"stone","components":{"custom_name":{"text":"a","bold":1}}}"##,
                "Not a boolean",
            ),
            ("item_modifier/a", "set_count", r##""count":2,"add":1"##, "add: not a boolean"),
            ("item_modifier/a", "set_count", r##""count":true"##, "not an object"),
            ("context_float_provider/a", "enchantment_level", r##""amount":true"##, "not an object"),
            ("predicate/a", "match_tool", r##""predicate":{"count":true}"##, "count: not a number"),
            // Texts.
            ("item_modifier/a", "set_lore", r##""lore":[{"txt":"a"}],"mode":"append""##, "No matching codec found"),
            (
                "item_modifier/a",
                "set_name",
                r##""name":{"text":"a","hover_event":{"action":"show_text"}}"##,
                "No key value",
            ),
            (
                "item_modifier/a",
                "set_written_book_pages",
                r##""pages":[{"filtered":"a"}],"mode":"append""##,
                "No key raw",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"written_book_content":{"pages":{"contains":[{"raw":"a"}]}}}}"##,
                "No matching codec found",
            ),
            // The same entry written twice.
            (
                "item_modifier/a",
                "set_enchantments",
                r##""enchantments":{"sharpness":1,"minecraft:sharpness":2}"##,
                "twice",
            ),
            ("item_modifier/a", "toggle_tooltips", r##""toggles":{"lore":true,"minecraft:lore":true}"##, "twice"),
            (
                "predicate/a",
                "entity_properties",
                r##""entity":"this","predicate":{"team":"a","minecraft:team":"b"}"##,
                "twice",
            ),
            (
                "predicate/a",
                "entity_properties",
                r##""entity":"this","predicate":{"effects":{"speed":{},"minecraft:speed":{}}}"##,
                "twice",
            ),
            (
                "predicate/a",
                "entity_properties",
                r##""entity":"this","predicate":{"type_specific/player":{"recipes":{"a":true,"minecraft:a":true}}}"##,
                "twice",
            ),
            (
                "predicate/a",
                "match_tool",
                r##""predicate":{"predicates":{"damage":{},"minecraft:damage":{}}}"##,
                "twice",
            ),
            // A pattern of blanks only.
            ("recipe/a", "crafting_shaped", r##""pattern":["  ","  "],"key":{},"result":"stone""##, "blank"),
            ("recipe/a", "crafting_shaped", r##""pattern":[""],"key":{},"result":"stone""##, "blank"),
            // Particles, sounds and spawns an environment attribute is compared to.
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/default_dripstone_particle","value":{"type":"flam"}"##,
                "unknown minecraft:particle_type",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/default_dripstone_particle","value":{"type":"dust"}"##,
                "No key",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/default_dripstone_particle","value":{"type":"shriek"}"##,
                "No key delay",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/default_dripstone_particle","value":{"type":"shriek","delay":true}"##,
                "Not a number",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/default_dripstone_particle","value":{"type":"block","block_state":{"Name":"stone"}}"##,
                "Unknown block",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/default_dripstone_particle","value":{"type":"item","item":{"id":"stone","components":{"max_stack_size":500}}}"##,
                "within range [1;99]",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"visual/ambient_particles","value":[{"particle":{"type":"ash"},"probability":1.5}]"##,
                "between 0 and 1",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"audio/background_music","value":{"default":{"sound":"music.absent","min_delay":1,"max_delay":2}}"##,
                "unknown minecraft:sound_event",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"audio/background_music","value":{"creative":{"sound":"music.end","min_delay":-1,"max_delay":2}}"##,
                "min_delay: -1",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"audio/ambient_sounds","value":{"mood":{"sound":"ambient.cave"}}"##,
                "no tick_delay",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"audio/ambient_sounds","value":{"additions":[{"sound":"ambient.cave"}]}"##,
                "no tick_chance",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/natural_mob_spawns","value":{"spawns_by_category":{}}"##,
                "no spawn_costs",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/natural_mob_spawns","value":{"spawns_by_category":{"monsters":[]},"spawn_costs":{}}"##,
                "unknown value",
            ),
            (
                "predicate/a",
                "environment_attribute_check",
                r##""attribute":"gameplay/natural_mob_spawns","value":{"spawns_by_category":{},"spawn_costs":{"zombie":{"energy_budget":1}}}"##,
                "no charge",
            ),
            // Ids.
            ("context_int_provider/a", "storage", r#""storage":"T:a","path":"a""#, "not an id"),
        ] {
            let json = format!(r#"{{"type":"{type_}",{rest}}}"#);
            let refused = with(&v, &[(path, &json)]);
            assert!(refused.as_ref().is_some_and(|r| r.contains(why)), "{path}: {json}\n{refused:?}");
        }
        for entry in [r##""type":"tag","items":"#planks""##, r#""type":"loot_table","value":"chests/simple_dungeon""#] {
            let json = format!(r#"{{"pools":[{{"rolls":1,"entries":[{{{entry},"expand":"yes"}}]}}]}}"#);
            let refused = with(&v, &[("loot_table/a", &json)]);
            assert!(refused.as_ref().is_some_and(|r| r.contains("expand: not")), "{json}\n{refused:?}");
        }
        let icon = r#"{"display":{"icon":{"id":"stone","components":{"max_stack_size":500}},"title":"t","description":"d","background":"block/stone"},"criteria":{"c":{"trigger":"tick"}}}"#;
        assert!(with(&v, &[("advancement/a", icon)]).is_some_and(|r| r.contains("within range [1;99]")));
        for (trigger, conditions, why) in [
            ("enter_block", r#""state":{"lit":true}"#, "state"),
            ("entity_hurt_player", r#""damage":{"dealt":{"min":2,"max":1}}"#, "higher than max"),
            ("player_killed_entity", r#""killing_blow":{"is_direct":"yes"}"#, "is_direct"),
            ("levitation", r#""distance":{"y":"far"}"#, "distance"),
            ("fall_from_height", r#""start_position":{"dimension":"The End"}"#, "not an id"),
            ("effects_changed", r#""effects":{"t:absent":{}}"#, "unknown minecraft:mob_effect"),
            ("brewed_potion", r#""potion":"swiftness""#, "not an object"),
            ("inventory_changed", r#""slots":{"full":"all"}"#, "slots"),
            ("item_durability_changed", r#""delta":"low""#, "delta"),
            ("target_hit", r#""signal_strength":{"min":9,"max":3}"#, "higher than max"),
            ("spear_mobs", r#""count":0"#, "0 is not between"),
            ("changed_dimension", r#""to":"The End""#, "not an id"),
        ] {
            let json = format!(r#"{{"criteria":{{"c":{{"trigger":"{trigger}","conditions":{{{conditions}}}}}}}}}"#);
            let refused = with(&v, &[("advancement/a", &json)]);
            assert!(refused.as_ref().is_some_and(|r| r.contains(why)), "{json}\n{refused:?}");
        }
        for (path, wrong_id) in [
            ("advancement/a", r#"{"parent":"T:a","criteria":{"c":{"trigger":"tick"}}}"#),
            ("advancement/a", &root(r#","background":"Block/Stone""#)),
            ("advancement/a", r#"{"rewards":{"function":"T:a"},"criteria":{"c":{"trigger":"tick"}}}"#),
            ("advancement/a", r#"{"rewards":{"recipes":["T:a"]},"criteria":{"c":{"trigger":"tick"}}}"#),
            ("loot_table/a", r#"{"random_sequence":"T:a"}"#),
        ] {
            let refused = with(&v, &[(path, wrong_id)]);
            assert!(refused.as_ref().is_some_and(|r| r.contains("not an id")), "{path}: {wrong_id}\n{refused:?}");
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

    /// Since 26.4.1 a loot table that reads what its situation does not give refuses the reload,
    /// unless a condition the situation can never meet guards it.
    #[test]
    fn a_table_only_reads_what_its_situation_gives() {
        let v = vanilla();
        let bonus = r#""modifier":{"type":"apply_bonus","enchantment":"fortune","formula":"ore_drops"}"#;
        let stone = r#""type":"item","name":"stone""#;
        let score = |who: &str| format!(r#"{{"type":"score","target":"{who}","score":"s"}}"#);
        // A pool of one entry, in a table of this type.
        let table = |kind: &str, pool: &str| format!(r#"{{"type":"{kind}","pools":[{{"rolls":1,{pool}}}]}}"#);
        let entry = |entry: &str| format!(r#""entries":[{{{entry}}}]"#);
        let tool = r#""condition":{"type":"match_tool"}"#;
        let no_tool = r#""condition":{"type":"inverted","term":{"type":"match_tool"}}"#;
        let blown = r#""condition":{"type":"inverted","term":{"type":"survives_explosion"}}"#;
        let unless = |never: &str, met: &str, not: &str| {
            format!(r#"{{"type":"conditional","condition":{{"type":"{never}"}},"on_true":{met},"on_false":{not}}}"#)
        };
        let rolls = |rolls: &str| format!(r#"{{"type":"minecraft:chest","pools":[{{"rolls":{rolls},"entries":[]}}]}}"#);
        for (json, refused) in [
            (table("block", &entry(&format!("{stone},{bonus}"))), false),
            (table("minecraft:fishing", &entry(&format!("{stone},{bonus}"))), false),
            (table("chest", &entry(&format!("{stone},{bonus}"))), true),
            (table("empty", &entry(&format!("{stone},{bonus}"))), true),
            // No type, or an unknown one: everything is given.
            (table("t:own", &entry(&format!("{stone},{bonus}"))), false),
            (format!(r#"{{{bonus}}}"#), false),
            (format!(r#"{{"type":"chest",{bonus}}}"#), true),
            // Never met in a chest: the pool, or the modifier, is not looked at.
            (table("chest", &format!("{tool},{}", entry(&format!("{stone},{bonus}")))), false),
            (table("chest", &format!("{no_tool},{}", entry(&format!("{stone},{bonus}")))), true),
            (table("chest", &format!("{blown},{}", entry(&format!("{stone},{bonus}")))), false),
            (table("block", &format!("{blown},{}", entry(&format!("{stone},{bonus}")))), false),
            (table("chest", &entry(&format!(r#""type":"group","children":[],{tool},{bonus}"#))), false),
            // The modifier of an item is read whatever its condition.
            (table("chest", &entry(&format!("{stone},{tool},{bonus}"))), true),
            (table("chest", &entry(r#""type":"slots","slot_source":{"type":"slot_range","slots":"weapon"}"#)), true),
            (
                table("chest", &entry(r#""type":"slots","slot_source":{"type":"slot_range","source":"this","slots":"weapon"}"#)),
                false,
            ),
            // Numbers.
            (rolls(&score("this")), false),
            (rolls(&score("attacker")), true),
            (rolls(r#"{"type":"score","target":{"type":"context","target":"attacker"},"score":"s"}"#), true),
            // A fixed name or a storage asks for nothing, whatever is written next to it.
            (rolls(r#"{"type":"score","target":{"type":"fixed","name":"n","target":"attacker"},"score":"s"}"#), false),
            (
                table(
                    "chest",
                    &entry(&format!(
                        r#"{stone},"modifier":{{"type":"copy_custom_data","source":{{"type":"storage","source":"t:a","target":"attacker"}},"ops":[]}}"#
                    )),
                ),
                false,
            ),
            (rolls(&unless("killed_by_player", &score("attacker"), "1")), false),
            (rolls(&unless("killed_by_player", "1", &score("attacker"))), true),
            (rolls(&unless("survives_explosion", "1", &score("attacker"))), false),
            // Another table is read in the situation of the one that names it.
            (table("block", &entry(r#""type":"loot_table","value":"t:mined""#)), false),
            (table("chest", &entry(r#""type":"loot_table","value":"t:mined""#)), true),
            (table("chest", &entry(&format!(r#""type":"loot_table","value":"t:mined",{tool}"#))), true),
        ] {
            let mined = table("block", &entry(&format!("{stone},{bonus}")));
            let why = with(&v, &[("loot_table/a", &json), ("loot_table/mined", &mined)]);
            assert_eq!(why.is_some(), refused, "{json}\n{why:?}");
            assert!(why.is_none_or(|why| why.contains("loot_table t:a") && why.contains("context")), "{json}");
        }
        // Definitions of their own may read everything.
        let alone = format!(r#"{{"type":"sequence","functions":[{{{}]}}"#, &bonus[r#""modifier":{"#.len()..]);
        assert_eq!(with(&v, &[("item_modifier/a", &alone)]), None);
        // The chance of a draw is not followed.
        let chance = r#"{"type":"random_chance","chance":{"type":"conditional","condition":"t:a","on_true":1}}"#;
        assert_eq!(with(&v, &[("predicate/a", chance)]), None);
    }
}
