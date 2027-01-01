//! Item component values, described once: the fields of a value, their bounds and their defaults
//! (`docs/specs/item-components.md`). The same description reads a value the way the game does
//! (typed SNBT, disk), giving its canonical form and the decoder's error message
//! (`component_value`), and writes and reads its network form (`component_net`).
//!
//! The canonical form is the one the game saves: exact number types, fields equal to their
//! default left out, unknown fields lost, a plain text reduced to a string. Two values written
//! differently but meaning the same thing have the same canonical form.

use rc_proto::nbt::Nbt;

/// How a refused number is reported.
#[derive(Clone, Copy)]
pub(crate) enum Say {
    Within,
    NonNegative,
    Positive,
    Outside,
}

/// Format of a value.
pub enum Shape {
    /// An object whose contents are ignored.
    Unit,
    Bool,
    Int(i32, i32, Say),
    AnyInt,
    /// Integer sent on four bytes.
    WideInt,
    Long,
    Float(f32, f32, Say),
    AnyFloat,
    Double,
    /// Saved as a signed byte, meant without its sign: never refused, cut to a byte.
    UnsignedByte,
    /// Colour: an integer, or three reals.
    Color,
    /// Text of at most this many UTF-16 units.
    Str(usize),
    PlayerName,
    Ident,
    /// Name in a list, with its network number.
    Enum(&'static [(&'static str, i32)]),
    /// Entry of a built-in registry.
    Named(&'static str),
    /// Entry of a registry that data packs may fill.
    Held(&'static str),
    /// Same, sent with room for a definition written in place, which `Some` also allows on disk.
    HeldOr(&'static str, Option<&'static Shape>),
    /// Entries of a registry: one, a list, or a `#tag`.
    Set(&'static str),
    /// Text component.
    Text,
    /// Text component of a written page: bounded once written in JSON.
    PageText,
    Record(&'static [Field]),
    /// Another description.
    Sub(&'static Shape),
    List(&'static Shape, usize, usize),
    /// A list whose repeated elements count once.
    Distinct(&'static Shape),
    /// Exactly four elements, sent without their count.
    Four(&'static Shape),
    /// A list with at least one element, or the element alone.
    OneOrMore(&'static Shape),
    /// Free names to values.
    Map(&'static Shape),
    /// Entries of a built-in registry to values.
    NamedMap(&'static str, &'static Shape),
    /// Enchantments to levels.
    Levels,
    /// A value and its version passed through the chat filter, or the value alone.
    Filterable(&'static Shape),
    /// A constant or the identifier of a provider.
    Provided(&'static Shape),
    /// Stack template: an item alone, or with its quantity and components.
    Template,
    /// Slots of a container.
    Slots,
    /// Potion alone, or its record.
    Potion,
    Profile,
    /// Texts of a sign's side.
    Sign,
    /// Free object, or the text of one.
    FreeData,
    /// Free object naming an entry of a registry under `id`.
    TypedData(&'static str),
    /// Record chosen by the name under its `type`.
    Kinds(&'static Kinds),
    /// A real, or one of the records that draw it.
    FloatProvider(&'static Kinds),
    /// Exactly this many reals, saved in double precision.
    Reals(usize),
    /// Effect hidden under another one.
    HiddenEffect,
    BlockPos,
    /// Property names of blocks (debug stick).
    BlockProperties,
    /// Quantity: a number, or its bounds. `true`: reals.
    Bounds(bool),
    /// Free object to compare with, written as its text.
    ObjectText,
    /// Value of a block property, or its bounds.
    PropertyMatch,
    /// Components to find as they are.
    ExactComponents,
    /// Partial component predicates.
    Predicates,
    /// Test of a collection: elements it holds, how many of them, its size.
    Collection(&'static Shape),
    /// Block predicate.
    Block,
    /// Sent as the NBT of its save form.
    Saved(&'static Shape),
}

/// Presence of a field.
#[derive(Clone, Copy)]
pub(crate) enum Need {
    Required,
    Optional,
    /// Optional, a wrong value counting as absent.
    Lenient,
    /// Left out when equal to this value.
    Or(Def),
    /// Same, a wrong value counting as absent.
    LenientOr(Def),
    /// Always written, with this value when absent.
    Always(Def),
    /// Always written, with the value of an earlier field when absent.
    Like(&'static str),
}

/// Default value of a field.
#[derive(Clone, Copy)]
pub(crate) enum Def {
    B(bool),
    I(i32),
    Byte(i8),
    L(i64),
    F(f32),
    S(&'static str),
    NoElement,
    NoEntry,
    Built(fn() -> Nbt),
}

impl Def {
    pub(crate) fn nbt(self) -> Nbt {
        match self {
            Def::B(b) => Nbt::Byte(i8::from(b)),
            Def::I(i) => Nbt::Int(i),
            Def::Byte(b) => Nbt::Byte(b),
            Def::L(l) => Nbt::Long(l),
            Def::F(f) => Nbt::Float(f),
            Def::S(s) => Nbt::String(s.to_owned()),
            Def::NoElement => Nbt::List(Vec::new()),
            Def::NoEntry => Nbt::Compound(Vec::new()),
            Def::Built(f) => f(),
        }
    }

    pub(crate) fn is(self, v: &Nbt) -> bool {
        match (self, v) {
            (Def::B(b), Nbt::Byte(v)) => i8::from(b) == *v,
            (Def::I(i), Nbt::Int(v)) => i == *v,
            (Def::Byte(b), Nbt::Byte(v)) => b == *v,
            (Def::L(l), Nbt::Long(v)) => l == *v,
            (Def::F(f), Nbt::Float(v)) => f.to_bits() == v.to_bits(),
            (Def::S(s), Nbt::String(v)) => s == v,
            (Def::NoElement, Nbt::List(l)) => l.is_empty(),
            (Def::NoEntry, Nbt::Compound(f)) => f.is_empty(),
            (Def::Built(f), v) => f() == *v,
            _ => false,
        }
    }
}

pub struct Field {
    pub(crate) name: &'static str,
    pub(crate) shape: Shape,
    pub(crate) need: Need,
}

const fn req(name: &'static str, shape: Shape) -> Field {
    Field { name, shape, need: Need::Required }
}

const fn opt(name: &'static str, shape: Shape) -> Field {
    Field { name, shape, need: Need::Optional }
}

const fn or(name: &'static str, shape: Shape, default: Def) -> Field {
    Field { name, shape, need: Need::Or(default) }
}

/// Records chosen by the name under their `type`.
pub struct Kinds {
    /// Registry the names come from; `None`: names of the format itself.
    pub(crate) registry: Option<&'static str>,
    /// Name, network number, fields.
    pub(crate) cases: &'static [(&'static str, i32, &'static [Field])],
}

fn record_of(fields: &[(&str, Nbt)]) -> Nbt {
    Nbt::Compound(fields.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect())
}

// ---------------------------------------------------------------------------------------------
// Shared formats

pub(crate) const NO_MAX: usize = usize::MAX;
const NON_NEGATIVE: Shape = Shape::Int(0, i32::MAX, Say::NonNegative);
const POSITIVE: Shape = Shape::Int(1, i32::MAX, Say::Positive);
const NON_NEGATIVE_F: Shape = Shape::Float(0.0, f32::MAX, Say::NonNegative);
/// Strictly above zero: the smallest real is the bound.
const POSITIVE_F: Shape = Shape::Float(f32::from_bits(1), f32::MAX, Say::Positive);
const ANY_STR: Shape = Shape::Str(NO_MAX);

pub(crate) const ITEM: &str = "minecraft:item";
pub(crate) const BLOCK: &str = "minecraft:block";
pub(crate) const ENCHANTMENT: &str = "minecraft:enchantment";
pub(crate) const COMPONENT: &str = "minecraft:data_component_type";
pub(crate) const PREDICATE: &str = "minecraft:data_component_predicate_type";
pub(crate) const POTION: &str = "minecraft:potion";
pub(crate) const ENTITY: &str = "minecraft:entity_type";
const SOUND: &str = "minecraft:sound_event";
const EFFECT: &str = "minecraft:mob_effect";
const DAMAGE: &str = "minecraft:damage_type";

pub(crate) const DYES: Shape = Shape::Enum(&[
    ("white", 0),
    ("orange", 1),
    ("magenta", 2),
    ("light_blue", 3),
    ("yellow", 4),
    ("lime", 5),
    ("pink", 6),
    ("gray", 7),
    ("light_gray", 8),
    ("cyan", 9),
    ("purple", 10),
    ("blue", 11),
    ("brown", 12),
    ("green", 13),
    ("red", 14),
    ("black", 15),
]);

static SOUND_DIRECT: Shape = Shape::Record(&[
    req("sound_id", Shape::Ident),
    Field { name: "range", shape: Shape::AnyFloat, need: Need::Lenient },
]);
const A_SOUND: Shape = Shape::HeldOr(SOUND, Some(&SOUND_DIRECT));

static MATERIAL_DIRECT: Shape = Shape::Record(&[req("palette_id", Shape::Ident), req("description", Shape::Text)]);
const TRIM_MATERIAL: Shape = Shape::HeldOr("minecraft:trim_material", Some(&MATERIAL_DIRECT));

static PATTERN_DIRECT: Shape = Shape::Record(&[
    req("asset_id", Shape::Ident),
    req("description", Shape::Text),
    Field { name: "decal", shape: Shape::Bool, need: Need::Always(Def::B(false)) },
]);

static BANNER_DIRECT: Shape = Shape::Record(&[req("asset_id", Shape::Ident), req("translation_key", ANY_STR)]);

static INSTRUMENT_DIRECT: Shape = Shape::Record(&[
    req("sound_event", A_SOUND),
    req("use_duration", NON_NEGATIVE_F),
    req("range", POSITIVE_F),
    or("durability_damage", NON_NEGATIVE, Def::I(0)),
    req("description", Shape::Text),
]);

/// An effect without its identity, as one hides under another.
pub(crate) static EFFECT_DETAILS: &[Field] = &[
    or("amplifier", Shape::UnsignedByte, Def::Byte(0)),
    or("duration", Shape::AnyInt, Def::I(0)),
    or("ambient", Shape::Bool, Def::B(false)),
    or("show_particles", Shape::Bool, Def::B(true)),
    Field { name: "show_icon", shape: Shape::Bool, need: Need::Like("show_particles") },
    opt("hidden_effect", Shape::HiddenEffect),
];
static STATUS_EFFECT: Shape = Shape::Record(&[
    req("id", Shape::Named(EFFECT)),
    or("amplifier", Shape::UnsignedByte, Def::Byte(0)),
    or("duration", Shape::AnyInt, Def::I(0)),
    or("ambient", Shape::Bool, Def::B(false)),
    or("show_particles", Shape::Bool, Def::B(true)),
    Field { name: "show_icon", shape: Shape::Bool, need: Need::Like("show_particles") },
    opt("hidden_effect", Shape::HiddenEffect),
]);

static CONSUME_EFFECTS: Kinds = Kinds {
    registry: Some("minecraft:consume_effect_type"),
    cases: &[
        (
            "minecraft:apply_effects",
            0,
            &[
                req("effects", Shape::List(&STATUS_EFFECT, 0, NO_MAX)),
                or("probability", Shape::Float(0.0, 1.0, Say::Outside), Def::F(1.0)),
            ],
        ),
        ("minecraft:remove_effects", 1, &[req("effects", Shape::Set(EFFECT))]),
        ("minecraft:clear_all_effects", 2, &[]),
        (
            "minecraft:teleport_randomly",
            3,
            &[or("diameter", POSITIVE_F, Def::F(16.0)), or("directional_particles", Shape::Bool, Def::B(true))],
        ),
        ("minecraft:play_sound", 4, &[req("sound", A_SOUND)]),
    ],
};
static CONSUME_EFFECT: Shape = Shape::Kinds(&CONSUME_EFFECTS);

static FLOAT_PROVIDERS: Kinds = Kinds {
    registry: Some("minecraft:float_provider_type"),
    cases: &[
        ("minecraft:constant", 0, &[req("value", Shape::AnyFloat)]),
        ("minecraft:uniform", 1, &[req("min_inclusive", Shape::AnyFloat), req("max_exclusive", Shape::AnyFloat)]),
        (
            "minecraft:clamped_normal",
            2,
            &[
                req("mean", Shape::AnyFloat),
                req("deviation", Shape::AnyFloat),
                req("min", Shape::AnyFloat),
                req("max", Shape::AnyFloat),
            ],
        ),
        (
            "minecraft:trapezoid",
            3,
            &[req("min", Shape::AnyFloat), req("max", Shape::AnyFloat), req("plateau", Shape::AnyFloat)],
        ),
    ],
};

static SHOT_SOUND: Shape = Shape::Record(&[
    req("sound", A_SOUND),
    req("volume", Shape::FloatProvider(&FLOAT_PROVIDERS)),
    req("pitch", Shape::FloatProvider(&FLOAT_PROVIDERS)),
]);

/// What a dispenser may do with an item, tried one after the other.
static DISPENSE_BEHAVIORS: Kinds = Kinds {
    registry: Some("minecraft:dispense_behavior_type"),
    cases: &[
        ("minecraft:brush_armadillo", 0, &[]),
        ("minecraft:charge_respawn_anchor", 1, &[]),
        ("minecraft:convert_to_mud", 2, &[]),
        ("minecraft:drop_item", 3, &[]),
        ("minecraft:empty_bucket", 4, &[]),
        ("minecraft:equip", 5, &[]),
        ("minecraft:equip_chest", 6, &[]),
        ("minecraft:equip_sulfur_cube", 7, &[]),
        ("minecraft:fill_bottle", 8, &[]),
        ("minecraft:fill_bucket", 9, &[]),
        ("minecraft:grow_plant", 10, &[]),
        ("minecraft:ignite", 11, &[]),
        ("minecraft:insert_into_container", 12, &[]),
        ("minecraft:place_armor_stand", 13, &[]),
        ("minecraft:place_boat", 14, &[]),
        ("minecraft:place_minecart", 15, &[]),
        ("minecraft:place_block", 16, &[]),
        ("minecraft:shear", 17, &[]),
        (
            "minecraft:shoot_projectile",
            18,
            &[
                req("offset", Shape::Reals(3)),
                req("scale", Shape::Double),
                req("uncertainty", Shape::Float(0.0, 128.0, Say::Within)),
                req("power", Shape::Float(0.0, 128.0, Say::Within)),
                opt("sound", Shape::Sub(&SHOT_SOUND)),
            ],
        ),
        ("minecraft:spawn_golem_from_carved_pumpkin", 19, &[]),
        ("minecraft:spawn_mob", 20, &[]),
        ("minecraft:spawn_tnt", 21, &[]),
        ("minecraft:spawn_wither_from_wither_skeleton_skull", 22, &[]),
        ("minecraft:transform_block", 23, &[req("transformer", Shape::Held("minecraft:block_transformer"))]),
    ],
};
static DISPENSE_LIST: Shape = Shape::List(&Shape::Kinds(&DISPENSE_BEHAVIORS), 0, NO_MAX);

static ATTRIBUTE_DISPLAY: Kinds = Kinds {
    registry: None,
    cases: &[("default", 0, &[]), ("hidden", 1, &[]), ("override", 2, &[req("value", Shape::Text)])],
};

fn default_display() -> Nbt {
    record_of(&[("type", Nbt::String("default".into()))])
}

const OPERATION: Shape = Shape::Enum(&[("add_value", 0), ("add_multiplied_base", 1), ("add_multiplied_total", 2)]);
const SLOT_GROUP: Shape = Shape::Enum(&[
    ("any", 0),
    ("mainhand", 1),
    ("offhand", 2),
    ("hand", 3),
    ("feet", 4),
    ("legs", 5),
    ("chest", 6),
    ("head", 7),
    ("armor", 8),
    ("body", 9),
    ("saddle", 10),
]);

static ATTRIBUTE_ENTRY: Shape = Shape::Record(&[
    req("type", Shape::Named("minecraft:attribute")),
    req("id", Shape::Ident),
    req("amount", Shape::Double),
    req("operation", OPERATION),
    or("slot", SLOT_GROUP, Def::S("any")),
    or("display", Shape::Kinds(&ATTRIBUTE_DISPLAY), Def::Built(default_display)),
]);

static TOOL_RULE: Shape =
    Shape::Record(&[req("blocks", Shape::Set(BLOCK)), opt("speed", POSITIVE_F), opt("correct_for_drops", Shape::Bool)]);

static DAMAGE_REDUCTION: Shape = Shape::Record(&[
    or("horizontal_blocking_angle", POSITIVE_F, Def::F(90.0)),
    opt("type", Shape::Set(DAMAGE)),
    req("base", Shape::AnyFloat),
    req("factor", Shape::AnyFloat),
]);

fn default_reductions() -> Nbt {
    Nbt::List(vec![record_of(&[("base", Nbt::Float(0.0)), ("factor", Nbt::Float(1.0))])])
}

static ITEM_DAMAGE: Shape =
    Shape::Record(&[req("threshold", NON_NEGATIVE_F), req("base", Shape::AnyFloat), req("factor", Shape::AnyFloat)]);

fn default_item_damage() -> Nbt {
    record_of(&[("threshold", Nbt::Float(1.0)), ("base", Nbt::Float(0.0)), ("factor", Nbt::Float(1.0))])
}

static KINETIC_CONDITION: Shape = Shape::Record(&[
    req("max_duration_ticks", NON_NEGATIVE),
    or("min_speed", Shape::AnyFloat, Def::F(0.0)),
    or("min_relative_speed", Shape::AnyFloat, Def::F(0.0)),
]);

static MAP_DECORATION: Shape = Shape::Record(&[
    req("type", Shape::Named("minecraft:map_decoration_type")),
    req("x", Shape::Double),
    req("z", Shape::Double),
    req("rotation", Shape::AnyFloat),
]);

static STEW_EFFECT: Shape = Shape::Record(&[
    req("id", Shape::Named(EFFECT)),
    Field { name: "duration", shape: Shape::AnyInt, need: Need::LenientOr(Def::I(160)) },
]);

static BANNER_LAYER: Shape = Shape::Record(&[
    req("pattern", Shape::HeldOr("minecraft:banner_pattern", Some(&BANNER_DIRECT))),
    req("color", DYES),
]);

const EXPLOSION_SHAPE: Shape =
    Shape::Enum(&[("small_ball", 0), ("large_ball", 1), ("star", 2), ("creeper", 3), ("burst", 4)]);
static EXPLOSION: Shape = Shape::Record(&[
    req("shape", EXPLOSION_SHAPE),
    or("colors", Shape::List(&Shape::WideInt, 0, NO_MAX), Def::NoElement),
    or("fade_colors", Shape::List(&Shape::WideInt, 0, NO_MAX), Def::NoElement),
    or("has_trail", Shape::Bool, Def::B(false)),
    or("has_twinkle", Shape::Bool, Def::B(false)),
]);

static GLOBAL_POSITION: Shape = Shape::Record(&[req("dimension", Shape::Ident), req("pos", Shape::BlockPos)]);

static BEE: Shape = Shape::Record(&[
    req("entity_data", Shape::TypedData(ENTITY)),
    req("ticks_in_hive", Shape::AnyInt),
    req("min_ticks_in_hive", Shape::AnyInt),
]);

pub(crate) static SIGN_FIELDS: &[Field] = &[
    req("messages", Shape::Four(&Shape::Text)),
    Field { name: "filtered_messages", shape: Shape::Four(&Shape::Text), need: Need::Lenient },
    Field { name: "color", shape: DYES, need: Need::Always(Def::S("black")) },
    Field { name: "has_glowing_text", shape: Shape::Bool, need: Need::Always(Def::B(false)) },
];

pub(crate) static POTION_FIELDS: &[Field] = &[
    opt("potion", Shape::Named(POTION)),
    opt("custom_color", Shape::WideInt),
    or("custom_effects", Shape::List(&STATUS_EFFECT, 0, NO_MAX), Def::NoElement),
    opt("custom_name", ANY_STR),
];

/// Quantity of a stack template.
pub(crate) const TEMPLATE_COUNT: Shape = Shape::Int(1, 99, Say::Within);

pub(crate) static CONTAINER_SLOT: Shape =
    Shape::Record(&[req("slot", Shape::Int(0, 255, Say::Outside)), req("item", Shape::Template)]);

pub(crate) static ITEM_PREDICATE: Shape = Shape::Record(&[
    opt("items", Shape::Set(ITEM)),
    or("count", Shape::Bounds(false), Def::NoEntry),
    or("components", Shape::ExactComponents, Def::NoEntry),
    or("predicates", Shape::Predicates, Def::NoEntry),
]);

pub(crate) static BLOCK_PREDICATE: &[Field] = &[
    opt("blocks", Shape::Set(BLOCK)),
    opt("state", Shape::Map(&Shape::PropertyMatch)),
    opt("nbt", Shape::ObjectText),
    or("components", Shape::ExactComponents, Def::NoEntry),
    or("predicates", Shape::Predicates, Def::NoEntry),
];

pub(crate) static PROPERTY_RANGE: &[Field] = &[opt("min", ANY_STR), opt("max", ANY_STR)];

/// Appearance a profile imposes over the player's own.
pub(crate) static PROFILE_LOOK: &[Field] = &[
    opt("texture", Shape::Ident),
    opt("cape", Shape::Ident),
    opt("elytra", Shape::Ident),
    opt("model", Shape::Enum(&[("wide", 0), ("slim", 1)])),
];
pub(crate) const MAX_PROPERTIES: usize = 16;
pub(crate) static PROFILE_PROPERTIES: Shape = Shape::List(&PROFILE_PROPERTY, 0, MAX_PROPERTIES);
static PROFILE_PROPERTY: Shape =
    Shape::Record(&[req("name", Shape::Str(64)), req("value", Shape::Str(32767)), opt("signature", Shape::Str(1024))]);

// ---------------------------------------------------------------------------------------------
// The components

/// Defines a function's statics by name, then gives the one asked for.
macro_rules! held {
    ($registry:literal) => {{
        static SHAPE: Shape = Shape::Held(concat!("minecraft:", $registry));
        &SHAPE
    }};
}
macro_rules! names {
    ($($name:literal = $id:literal),*) => {{
        static SHAPE: Shape = Shape::Enum(&[$(($name, $id)),*]);
        &SHAPE
    }};
}

/// Format of a component's value (`id` without `minecraft:`); `None`: unknown component, or one
/// that is never saved.
pub(crate) fn shape_of(id: &str) -> Option<&'static Shape> {
    static MAX_STACK: Shape = TEMPLATE_COUNT;
    static ABOVE_ZERO: Shape = POSITIVE;
    static FROM_ZERO: Shape = NON_NEGATIVE;
    static USE_EFFECTS: Shape = Shape::Record(&[
        or("can_sprint", Shape::Bool, Def::B(false)),
        or("interact_vibrations", Shape::Bool, Def::B(true)),
        or("speed_multiplier", Shape::Float(0.0, 1.0, Say::Outside), Def::F(0.2)),
    ]);
    static CHARGE: Shape = Shape::Float(0.0, 1.0, Say::Within);
    static DAMAGE_TYPE: Shape = Shape::Held(DAMAGE);
    static LORE: Shape = Shape::List(&Shape::Text, 0, 256);
    static RARITY: Shape = Shape::Enum(&[("common", 0), ("uncommon", 1), ("rare", 2), ("epic", 3)]);
    static BLOCK_TESTS: Shape = Shape::OneOrMore(&Shape::Block);
    static ATTRIBUTES: Shape = Shape::List(&ATTRIBUTE_ENTRY, 0, NO_MAX);
    static MODEL_DATA: Shape = Shape::Record(&[
        or("floats", Shape::List(&Shape::AnyFloat, 0, NO_MAX), Def::NoElement),
        or("flags", Shape::List(&Shape::Bool, 0, NO_MAX), Def::NoElement),
        or("strings", Shape::List(&ANY_STR, 0, NO_MAX), Def::NoElement),
        or("colors", Shape::List(&Shape::Color, 0, NO_MAX), Def::NoElement),
    ]);
    static TOOLTIP: Shape = Shape::Record(&[
        or("split_lines", Shape::Bool, Def::B(true)),
        or("hide_tooltip", Shape::Bool, Def::B(false)),
        or("hidden_components", Shape::Distinct(&Shape::Named(COMPONENT)), Def::NoElement),
    ]);
    static SAVED_UNIT: Shape = Shape::Saved(&Shape::Unit);
    static FOOD: Shape = Shape::Record(&[
        req("nutrition", NON_NEGATIVE),
        req("saturation", Shape::AnyFloat),
        or("can_always_eat", Shape::Bool, Def::B(false)),
    ]);
    static CONSUMABLE: Shape = Shape::Record(&[
        or("consume_seconds", NON_NEGATIVE_F, Def::F(1.6)),
        or(
            "animation",
            Shape::Enum(&[
                ("none", 0),
                ("eat", 1),
                ("drink", 2),
                ("block", 3),
                ("bow", 4),
                ("trident", 5),
                ("crossbow", 6),
                ("spyglass", 7),
                ("toot_horn", 8),
                ("brush", 9),
                ("bundle", 10),
                ("spear", 11),
            ]),
            Def::S("eat"),
        ),
        opt("sound", A_SOUND),
        or("has_consume_particles", Shape::Bool, Def::B(true)),
        or("on_consume_effects", Shape::List(&CONSUME_EFFECT, 0, NO_MAX), Def::NoElement),
    ]);
    static COOLDOWN: Shape = Shape::Record(&[req("seconds", POSITIVE_F), opt("cooldown_group", Shape::Ident)]);
    static RESISTANT: Shape = Shape::Record(&[req("types", Shape::Set(DAMAGE))]);
    static TOOL: Shape = Shape::Record(&[
        req("rules", Shape::List(&TOOL_RULE, 0, NO_MAX)),
        or("default_mining_speed", Shape::AnyFloat, Def::F(1.0)),
        or("damage_per_block", NON_NEGATIVE, Def::I(1)),
        or("can_destroy_blocks_in_creative", Shape::Bool, Def::B(true)),
    ]);
    static WEAPON: Shape = Shape::Record(&[
        or("item_damage_per_attack", NON_NEGATIVE, Def::I(1)),
        or("disable_blocking_for_seconds", NON_NEGATIVE_F, Def::F(0.0)),
    ]);
    const REACH: Shape = Shape::Float(0.0, 64.0, Say::Within);
    static ATTACK_RANGE: Shape = Shape::Record(&[
        or("min_reach", REACH, Def::F(0.0)),
        or("max_reach", REACH, Def::F(3.0)),
        or("min_creative_reach", REACH, Def::F(0.0)),
        or("max_creative_reach", REACH, Def::F(5.0)),
        or("hitbox_margin", Shape::Float(0.0, 1.0, Say::Within), Def::F(0.3)),
        or("mob_factor", Shape::Float(0.0, 2.0, Say::Outside), Def::F(1.0)),
    ]);
    static ENCHANTABLE: Shape = Shape::Record(&[req("value", POSITIVE)]);
    static EQUIPPABLE: Shape = Shape::Record(&[
        req(
            "slot",
            Shape::Enum(&[
                ("mainhand", 0),
                ("feet", 1),
                ("legs", 2),
                ("chest", 3),
                ("head", 4),
                ("offhand", 5),
                ("body", 6),
                ("saddle", 7),
            ]),
        ),
        opt("equip_sound", A_SOUND),
        opt("asset_id", Shape::Ident),
        opt("camera_overlay", Shape::Ident),
        opt("allowed_entities", Shape::Set(ENTITY)),
        or("dispensable", Shape::Bool, Def::B(true)),
        or("swappable", Shape::Bool, Def::B(true)),
        or("damage_on_hurt", Shape::Bool, Def::B(true)),
        or("equip_on_interact", Shape::Bool, Def::B(false)),
        or("can_be_sheared", Shape::Bool, Def::B(false)),
        opt("shearing_sound", A_SOUND),
    ]);
    static REPAIRABLE: Shape = Shape::Record(&[req("items", Shape::Set(ITEM))]);
    static DEATH_PROTECTION: Shape =
        Shape::Record(&[or("death_effects", Shape::List(&CONSUME_EFFECT, 0, NO_MAX), Def::NoElement)]);
    static BLOCKS_ATTACKS: Shape = Shape::Record(&[
        or("block_delay_seconds", NON_NEGATIVE_F, Def::F(0.0)),
        or("disable_cooldown_scale", NON_NEGATIVE_F, Def::F(1.0)),
        or("damage_reductions", Shape::List(&DAMAGE_REDUCTION, 0, NO_MAX), Def::Built(default_reductions)),
        or("item_damage", Shape::Sub(&ITEM_DAMAGE), Def::Built(default_item_damage)),
        opt("bypassed_by", Shape::Set(DAMAGE)),
        opt("block_sound", A_SOUND),
        opt("disabled_sound", A_SOUND),
    ]);
    static PIERCING: Shape = Shape::Record(&[
        or("deals_knockback", Shape::Bool, Def::B(true)),
        or("dismounts", Shape::Bool, Def::B(false)),
        opt("sound", A_SOUND),
        opt("hit_sound", A_SOUND),
    ]);
    static KINETIC: Shape = Shape::Record(&[
        or("contact_cooldown_ticks", NON_NEGATIVE, Def::I(10)),
        or("delay_ticks", NON_NEGATIVE, Def::I(0)),
        opt("dismount_conditions", Shape::Sub(&KINETIC_CONDITION)),
        opt("knockback_conditions", Shape::Sub(&KINETIC_CONDITION)),
        opt("damage_conditions", Shape::Sub(&KINETIC_CONDITION)),
        or("forward_movement", Shape::AnyFloat, Def::F(0.0)),
        or("damage_multiplier", Shape::AnyFloat, Def::F(1.0)),
        opt("sound", A_SOUND),
        opt("hit_sound", A_SOUND),
    ]);
    static SWING: Shape = Shape::Record(&[
        or("type", Shape::Enum(&[("none", 0), ("whack", 1), ("stab", 2)]), Def::S("whack")),
        or("duration", NON_NEGATIVE, Def::I(6)),
    ]);
    static VILLAGER_FOOD: Shape = Shape::Record(&[req("nutrition", POSITIVE)]);
    static DYE: Shape = DYES;
    static DECORATIONS: Shape = Shape::Saved(&Shape::Map(&MAP_DECORATION));
    static PROJECTILES: Shape = Shape::List(&Shape::Template, 0, 1024);
    static BUNDLE: Shape = Shape::List(&Shape::Template, 0, NO_MAX);
    static SCALE: Shape = NON_NEGATIVE_F;
    static STEW: Shape = Shape::List(&STEW_EFFECT, 0, NO_MAX);
    static WRITABLE: Shape =
        Shape::Record(&[or("pages", Shape::List(&Shape::Filterable(&Shape::Str(1024)), 0, 100), Def::NoElement)]);
    static WRITTEN: Shape = Shape::Record(&[
        req("title", Shape::Filterable(&Shape::Str(32))),
        req("author", ANY_STR),
        or("generation", Shape::Int(0, 3, Say::Within), Def::I(0)),
        or("pages", Shape::List(&Shape::Filterable(&Shape::PageText), 0, NO_MAX), Def::NoElement),
        or("resolved", Shape::Bool, Def::B(false)),
    ]);
    static TRIM: Shape = Shape::Record(&[
        req("material", TRIM_MATERIAL),
        req("pattern", Shape::HeldOr("minecraft:trim_pattern", Some(&PATTERN_DIRECT))),
    ]);
    static STICK_STATE: Shape = Shape::Saved(&Shape::BlockProperties);
    static ENTITY_DATA: Shape = Shape::TypedData(ENTITY);
    static BLOCK_ENTITY_DATA: Shape = Shape::TypedData("minecraft:block_entity_type");
    static INSTRUMENT: Shape = Shape::HeldOr("minecraft:instrument", Some(&INSTRUMENT_DIRECT));
    static MATERIAL: Shape = TRIM_MATERIAL;
    static BOTTLE: Shape = Shape::Int(0, 4, Say::Within);
    static SONG: Shape = Shape::HeldOr("minecraft:jukebox_song", None);
    static BANNERS: Shape = Shape::Set("minecraft:banner_pattern");
    static RECIPES: Shape = Shape::Saved(&Shape::List(&Shape::Ident, 0, NO_MAX));
    static LODESTONE: Shape =
        Shape::Record(&[opt("target", Shape::Sub(&GLOBAL_POSITION)), or("tracked", Shape::Bool, Def::B(true))]);
    static FIREWORKS: Shape = Shape::Record(&[
        or("flight_duration", Shape::UnsignedByte, Def::Byte(0)),
        or("explosions", Shape::List(&EXPLOSION, 0, 256), Def::NoElement),
    ]);
    static LAYERS: Shape = Shape::List(&BANNER_LAYER, 0, NO_MAX);
    static POT: Shape = Shape::Record(&[
        opt("back", Shape::Template),
        opt("left", Shape::Template),
        opt("right", Shape::Template),
        opt("front", Shape::Template),
    ]);
    static BLOCK_STATE: Shape = Shape::Map(&ANY_STR);
    static BEES: Shape = Shape::List(&BEE, 0, NO_MAX);
    static LOCK: Shape = Shape::Saved(&ITEM_PREDICATE);
    static DISPENSE: Shape = Shape::Saved(&Shape::HeldOr("minecraft:dispense_behavior", Some(&DISPENSE_LIST)));
    static LOOT: Shape =
        Shape::Saved(&Shape::Record(&[req("loot_table", Shape::Ident), or("seed", Shape::Long, Def::L(0))]));
    static BREAK_SOUND: Shape = A_SOUND;
    static COMPOSTABLE: Shape = Shape::Record(&[req("layers", Shape::Provided(&Shape::WideInt))]);
    static COOKING: Shape = Shape::Record(&[
        req("burn_time", Shape::Provided(&Shape::WideInt)),
        req("speed_multiplier", Shape::Provided(&Shape::AnyFloat)),
    ]);
    static BREWING: Shape = Shape::Record(&[
        req("uses", Shape::Provided(&Shape::WideInt)),
        req("speed_multiplier", Shape::Provided(&Shape::AnyFloat)),
    ]);
    static VISIBILITY: Shape = Shape::Record(&[
        req("targeting_entity_types", Shape::Set(ENTITY)),
        req("visibility", Shape::Float(0.0, 10.0, Say::Within)),
    ]);
    static PAINTING: Shape = Shape::HeldOr("minecraft:painting_variant", None);
    Some(match id {
        "custom_data" | "bucket_entity_data" => &Shape::FreeData,
        "max_stack_size" => &MAX_STACK,
        "max_damage" => &ABOVE_ZERO,
        "damage" | "repair_cost" => &FROM_ZERO,
        "unbreakable" | "glider" | "waxed" => &Shape::Unit,
        "use_effects" => &USE_EFFECTS,
        "custom_name" | "item_name" => &Shape::Text,
        "minimum_attack_charge" => &CHARGE,
        "damage_type" => &DAMAGE_TYPE,
        "item_model" | "tooltip_style" | "note_block_sound" => &Shape::Ident,
        "lore" => &LORE,
        "rarity" => &RARITY,
        "enchantments" | "stored_enchantments" => &Shape::Levels,
        "can_place_on" | "can_break" => &BLOCK_TESTS,
        "attribute_modifiers" => &ATTRIBUTES,
        "custom_model_data" => &MODEL_DATA,
        "tooltip_display" => &TOOLTIP,
        "enchantment_glint_override" => &Shape::Bool,
        "intangible_projectile" => &SAVED_UNIT,
        "food" => &FOOD,
        "consumable" => &CONSUMABLE,
        "use_remainder" | "sulfur_cube_content" => &Shape::Template,
        "use_cooldown" => &COOLDOWN,
        "damage_resistant" => &RESISTANT,
        "tool" => &TOOL,
        "weapon" => &WEAPON,
        "attack_range" => &ATTACK_RANGE,
        "enchantable" => &ENCHANTABLE,
        "equippable" => &EQUIPPABLE,
        "repairable" => &REPAIRABLE,
        "death_protection" => &DEATH_PROTECTION,
        "blocks_attacks" => &BLOCKS_ATTACKS,
        "piercing_weapon" => &PIERCING,
        "kinetic_weapon" => &KINETIC,
        "attack_animation" | "interact_animation" => &SWING,
        "block_transformer" => held!("block_transformer"),
        "dispense_behavior" => &DISPENSE,
        "villager_food" => &VILLAGER_FOOD,
        "dye"
        | "base_color"
        | "wolf/collar"
        | "cat/collar"
        | "tropical_fish/base_color"
        | "tropical_fish/pattern_color"
        | "sheep/color"
        | "shulker/color"
        | "cushion/color" => &DYE,
        "dyed_color" => &Shape::Color,
        "map_id" => &Shape::AnyInt,
        "map_decorations" => &DECORATIONS,
        "charged_projectiles" => &PROJECTILES,
        "bundle_contents" => &BUNDLE,
        "potion_contents" => &Shape::Potion,
        "potion_duration_scale" => &SCALE,
        "suspicious_stew_effects" => &STEW,
        "writable_book_content" => &WRITABLE,
        "written_book_content" => &WRITTEN,
        "trim" => &TRIM,
        "debug_stick_state" => &STICK_STATE,
        "entity_data" => &ENTITY_DATA,
        "block_entity_data" => &BLOCK_ENTITY_DATA,
        "instrument" => &INSTRUMENT,
        "provides_trim_material" => &MATERIAL,
        "ominous_bottle_amplifier" => &BOTTLE,
        "jukebox_playable" => &SONG,
        "provides_banner_patterns" => &BANNERS,
        "recipes" => &RECIPES,
        "lodestone_tracker" => &LODESTONE,
        "firework_explosion" => &EXPLOSION,
        "fireworks" => &FIREWORKS,
        "profile" => &Shape::Profile,
        "banner_patterns" => &LAYERS,
        "pot_decorations" => &POT,
        "container" => &Shape::Slots,
        "block_state" => &BLOCK_STATE,
        "bees" => &BEES,
        "lock" => &LOCK,
        "container_loot" => &LOOT,
        "break_sound" => &BREAK_SOUND,
        "compostable" => &COMPOSTABLE,
        "cooking_fuel" => &COOKING,
        "brewing_fuel" => &BREWING,
        "mob_visibility" => &VISIBILITY,
        "sign_text_front" | "sign_text_back" => &Shape::Sign,
        "painting/variant" => &PAINTING,
        "provides_pottery_pattern" => held!("decorated_pot_pattern"),
        "villager/variant" => held!("villager_type"),
        "wolf/variant" => held!("wolf_variant"),
        "wolf/sound_variant" => held!("wolf_sound_variant"),
        "pig/variant" => held!("pig_variant"),
        "pig/sound_variant" => held!("pig_sound_variant"),
        "cow/variant" => held!("cow_variant"),
        "cow/sound_variant" => held!("cow_sound_variant"),
        "chicken/variant" => held!("chicken_variant"),
        "chicken/sound_variant" => held!("chicken_sound_variant"),
        "zombie_nautilus/variant" => held!("zombie_nautilus_variant"),
        "frog/variant" => held!("frog_variant"),
        "cat/variant" => held!("cat_variant"),
        "cat/sound_variant" => held!("cat_sound_variant"),
        "fox/variant" => names!("red" = 0, "snow" = 1),
        "salmon/size" => names!("small" = 0, "medium" = 1, "large" = 2),
        "parrot/variant" => names!("red_blue" = 0, "blue" = 1, "green" = 2, "yellow_blue" = 3, "gray" = 4),
        "tropical_fish/pattern" => names!(
            "kob" = 0,
            "sunstreak" = 256,
            "snooper" = 512,
            "dasher" = 768,
            "brinely" = 1024,
            "spotty" = 1280,
            "flopper" = 1,
            "stripey" = 257,
            "glitter" = 513,
            "blockfish" = 769,
            "betty" = 1025,
            "clayfish" = 1281
        ),
        "mooshroom/variant" => names!("red" = 0, "brown" = 1),
        "rabbit/variant" => {
            names!("brown" = 0, "white" = 1, "black" = 2, "white_splotched" = 3, "gold" = 4, "salt" = 5, "evil" = 99)
        }
        "horse/variant" => {
            names!("white" = 0, "creamy" = 1, "chestnut" = 2, "brown" = 3, "black" = 4, "gray" = 5, "dark_brown" = 6)
        }
        "llama/variant" => names!("creamy" = 0, "white" = 1, "brown" = 2, "gray" = 3),
        "axolotl/variant" => names!("lucy" = 0, "wild" = 1, "gold" = 2, "cyan" = 3, "blue" = 4),
        _ => return None,
    })
}

/// Format of a component that is sent but never saved (`id` without `minecraft:`).
pub(crate) fn unsaved_shape_of(id: &str) -> Option<&'static Shape> {
    Some(match id {
        "creative_slot_lock" => &Shape::Unit,
        "map_post_processing" | "additional_trade_cost" => &Shape::AnyInt,
        _ => return None,
    })
}

/// Format of a partial predicate's value (`id` without `minecraft:`); `None`: a component without
/// a predicate of its own, whose value must be an object (contents ignored) and which only asks
/// for the component.
pub(crate) fn predicate_shape_of(id: &str) -> Option<&'static Shape> {
    const COUNT: Shape = Shape::Bounds(false);
    static ENCHANTMENT_TEST: Shape =
        Shape::Record(&[opt("enchantments", Shape::Set(ENCHANTMENT)), or("levels", COUNT, Def::NoEntry)]);
    static ENCHANTMENTS: Shape = Shape::List(&ENCHANTMENT_TEST, 0, NO_MAX);
    static DAMAGE_TEST: Shape =
        Shape::Record(&[or("durability", COUNT, Def::NoEntry), or("damage", COUNT, Def::NoEntry)]);
    static EFFECT_TEST: Shape = Shape::Record(&[
        or("amplifier", COUNT, Def::NoEntry),
        or("duration", COUNT, Def::NoEntry),
        opt("ambient", Shape::Bool),
        opt("visible", Shape::Bool),
    ]);
    static EFFECT_TESTS: Shape = Shape::NamedMap(EFFECT, &EFFECT_TEST);
    static POTIONS: Shape =
        Shape::Record(&[opt("potions", Shape::Set(POTION)), opt("effects", Shape::Collection(&EFFECT_TESTS))]);
    static HELD_ITEMS: Shape = Shape::Record(&[opt("items", Shape::Collection(&ITEM_PREDICATE))]);
    static EXPLOSION_TEST: Shape =
        Shape::Record(&[opt("shape", EXPLOSION_SHAPE), opt("has_twinkle", Shape::Bool), opt("has_trail", Shape::Bool)]);
    static FIREWORKS: Shape = Shape::Record(&[
        opt("explosions", Shape::Collection(&EXPLOSION_TEST)),
        or("flight_duration", COUNT, Def::NoEntry),
    ]);
    static WRITABLE: Shape = Shape::Record(&[opt("pages", Shape::Collection(&ANY_STR))]);
    static WRITTEN: Shape = Shape::Record(&[
        opt("pages", Shape::Collection(&Shape::Text)),
        opt("author", ANY_STR),
        opt("title", ANY_STR),
        or("generation", COUNT, Def::NoEntry),
        opt("resolved", Shape::Bool),
    ]);
    static MODIFIER_TEST: Shape = Shape::Record(&[
        opt("attribute", Shape::Set("minecraft:attribute")),
        opt("id", Shape::Ident),
        or("amount", Shape::Bounds(true), Def::NoEntry),
        opt("operation", OPERATION),
        opt("slot", SLOT_GROUP),
    ]);
    static MODIFIERS: Shape = Shape::Record(&[opt("modifiers", Shape::Collection(&MODIFIER_TEST))]);
    static TRIM: Shape = Shape::Record(&[
        opt("material", Shape::Set("minecraft:trim_material")),
        opt("pattern", Shape::Set("minecraft:trim_pattern")),
    ]);
    static SONG: Shape = Shape::Record(&[opt("song", Shape::Set("minecraft:jukebox_song"))]);
    static VILLAGER: Shape = Shape::Set("minecraft:villager_type");
    Some(match id {
        "damage" => &DAMAGE_TEST,
        "enchantments" | "stored_enchantments" => &ENCHANTMENTS,
        "potion_contents" => &POTIONS,
        "custom_data" => &Shape::ObjectText,
        "container" | "bundle_contents" => &HELD_ITEMS,
        "firework_explosion" => &EXPLOSION_TEST,
        "fireworks" => &FIREWORKS,
        "writable_book_content" => &WRITABLE,
        "written_book_content" => &WRITTEN,
        "attribute_modifiers" => &MODIFIERS,
        "trim" => &TRIM,
        "jukebox_playable" => &SONG,
        "villager/variant" => &VILLAGER,
        _ => return None,
    })
}
