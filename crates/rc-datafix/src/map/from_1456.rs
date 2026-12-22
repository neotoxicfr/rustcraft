//! The map from step 1456 on, up to the current version. A step changes a layout through
//! `schema.at_least` in [`shape`], and the identifiers known by a choice through the versions of
//! their [`Case`]s.

use super::*;
use crate::SavedData;

/// Where `kind` holds other data, in `schema`.
pub(super) fn shape(kind: Kind, schema: Schema) -> Node {
    match kind {
        Kind::Level => Node::Of(Kind::LevelSummary),
        Kind::Player => PLAYER,
        Kind::Chunk => CHUNK,
        Kind::EntityChunk => Node::Fields(&[("Entities", ENTITY_TREES)]),
        Kind::Hotbar => Node::Values(&ITEMS),
        Kind::Structure => STRUCTURE,
        Kind::Stats => STATS,
        Kind::Advancements => ADVANCEMENTS,
        Kind::SavedData(data) => saved_data(data),
        Kind::EntityTree => Node::All(&[Node::Fields(&[("Passengers", ENTITY_TREES)]), Node::Of(Kind::Entity)]),
        Kind::Entity => ENTITY,
        Kind::EntityEquipment => EQUIPMENT,
        Kind::BlockEntity => BLOCK_ENTITY_FIELDS,
        Kind::ItemStack => Node::Fields(&[("id", ITEM_NAME), ("components", Node::Of(Kind::DataComponents))]),
        Kind::DataComponents => data_components(schema),
        Kind::VillagerTrade => Node::Fields(&[("buy", ITEM), ("buyB", ITEM), ("sell", ITEM)]),
        Kind::Particle => Node::Fields(&[("item", ITEM), ("block_state", STATE)]),
        Kind::TextComponent => TEXT_COMPONENT,
        Kind::UntaggedSpawner => SPAWNER,
        Kind::Objective => OBJECTIVE,
        Kind::Team => Node::Fields(&[("MemberNamePrefix", TEXT), ("MemberNameSuffix", TEXT), ("DisplayName", TEXT)]),
        Kind::WorldGenSettings => WORLD_GEN_SETTINGS,
        Kind::LevelSummary
        | Kind::PoiChunk
        | Kind::Options
        | Kind::DebugProfile
        | Kind::BlockState
        | Kind::FlatBlockState
        | Kind::StructureFeature => Node::Plain,
        Kind::BlockName
        | Kind::ItemName
        | Kind::EntityName
        | Kind::GameEventName
        | Kind::Biome
        | Kind::Recipe
        | Kind::MultiNoiseParameterList => Node::Namespaced,
    }
}

const PLAYER: Node = Node::All(&[
    Node::Of(Kind::EntityEquipment),
    Node::Fields(&[
        ("RootVehicle", Node::Fields(&[("Entity", ENTITY_TREE)])),
        ("ender_pearls", ENTITY_TREES),
        ("Inventory", ITEMS),
        ("EnderItems", ITEMS),
        ("ShoulderEntityLeft", ENTITY_TREE),
        ("ShoulderEntityRight", ENTITY_TREE),
        ("recipeBook", Node::Fields(&[("recipes", Node::List(&RECIPE)), ("toBeDisplayed", Node::List(&RECIPE))])),
    ]),
]);

const CHUNK: Node = Node::Fields(&[
    ("entities", ENTITY_TREES),
    // A block entity the game does not know is kept as it is.
    ("block_entities", Node::List(&Node::Either(&[BLOCK_ENTITY, Node::Plain]))),
    ("block_ticks", Node::List(&Node::Required(&[("i", BLOCK_NAME)]))),
    (
        "sections",
        Node::List(&Node::Fields(&[
            ("biomes", Node::Fields(&[("palette", Node::List(&BIOME))])),
            ("block_states", Node::Fields(&[("palette", Node::List(&STATE))])),
        ])),
    ),
    ("structures", Node::Fields(&[("starts", Node::Values(&Node::Of(Kind::StructureFeature)))])),
]);

const STRUCTURE: Node = Node::Fields(&[
    ("entities", Node::List(&Node::Fields(&[("nbt", ENTITY_TREE)]))),
    ("blocks", Node::List(&Node::Fields(&[("nbt", BLOCK_ENTITY)]))),
    ("palette", Node::List(&STATE)),
    ("palettes", Node::List(&Node::List(&STATE))),
]);

const STATS: Node = Node::Fields(&[(
    "stats",
    Node::Fields(&[
        ("minecraft:mined", Node::KeysOf(Kind::BlockName, &Node::Number)),
        ("minecraft:crafted", Node::KeysOf(Kind::ItemName, &Node::Number)),
        ("minecraft:used", Node::KeysOf(Kind::ItemName, &Node::Number)),
        ("minecraft:broken", Node::KeysOf(Kind::ItemName, &Node::Number)),
        ("minecraft:picked_up", Node::KeysOf(Kind::ItemName, &Node::Number)),
        ("minecraft:dropped", Node::KeysOf(Kind::ItemName, &Node::Number)),
        ("minecraft:killed", Node::KeysOf(Kind::EntityName, &Node::Number)),
        ("minecraft:killed_by", Node::KeysOf(Kind::EntityName, &Node::Number)),
        ("minecraft:custom", Node::NamespacedKeys(&Node::Number)),
    ]),
)]);

/// The mobs an advancement counts, one criterion each.
const MOBS: Node = Node::Fields(&[("criteria", Node::KeysOf(Kind::EntityName, &Node::Text))]);

const ADVANCEMENTS: Node = Node::Fields(&[
    ("minecraft:adventure/adventuring_time", Node::Fields(&[("criteria", Node::KeysOf(Kind::Biome, &Node::Text))])),
    ("minecraft:adventure/kill_a_mob", MOBS),
    ("minecraft:adventure/kill_all_mobs", MOBS),
    ("minecraft:husbandry/bred_all_animals", MOBS),
]);

fn saved_data(data: SavedData) -> Node {
    match data {
        SavedData::CustomBossEvents => Node::Fields(&[("data", Node::Values(&Node::Fields(&[("Name", TEXT)])))]),
        SavedData::MapData => {
            Node::Fields(&[("data", Node::Fields(&[("banners", Node::List(&Node::Fields(&[("name", TEXT)])))]))])
        }
        SavedData::Scoreboard => Node::Fields(&[(
            "data",
            Node::Fields(&[
                ("Objectives", Node::List(&Node::Of(Kind::Objective))),
                ("Teams", Node::List(&Node::Of(Kind::Team))),
                ("PlayerScores", Node::List(&Node::Fields(&[("display", TEXT)]))),
            ]),
        )]),
        SavedData::StructureFeatureIndices => {
            Node::Fields(&[("data", Node::Fields(&[("Features", Node::Values(&Node::Of(Kind::StructureFeature)))]))])
        }
        SavedData::WorldGenSettings => Node::Required(&[("data", Node::Of(Kind::WorldGenSettings))]),
        SavedData::CommandStorage
        | SavedData::EnderDragonFight
        | SavedData::GameRules
        | SavedData::Tickets
        | SavedData::MapIndex
        | SavedData::Raids
        | SavedData::RandomSequences
        | SavedData::ScheduledEvents
        | SavedData::Stopwatches
        | SavedData::WanderingTrader
        | SavedData::Weather
        | SavedData::WorldBorder
        | SavedData::WorldClocks => Node::Plain,
    }
}

const EQUIPMENT: Node = Node::Fields(&[(
    "equipment",
    Node::Fields(&[
        ("mainhand", ITEM),
        ("offhand", ITEM),
        ("feet", ITEM),
        ("legs", ITEM),
        ("chest", ITEM),
        ("head", ITEM),
        ("body", ITEM),
        ("saddle", ITEM),
    ]),
)]);

/// A game event listener (sculk sensors, wardens, allays).
const LISTENER: Node = Node::Fields(&[(
    "listener",
    Node::Fields(&[("event", Node::Fields(&[("game_event", Node::Of(Kind::GameEventName))]))]),
)]);

const SPAWNER: Node = Node::Fields(&[
    ("SpawnPotentials", Node::List(&Node::Required(&[("data", Node::Required(&[("entity", ENTITY_TREE)]))]))),
    ("SpawnData", Node::Required(&[("entity", ENTITY_TREE)])),
]);

const TRADES: Node = Node::Fields(&[("Recipes", Node::List(&Node::Of(Kind::VillagerTrade)))]);

/// An entity: its equipment, its name, then the fields its identifier gives it.
const ENTITY: Node = Node::All(&[
    Node::Of(Kind::EntityEquipment),
    Node::Fields(&[("CustomName", TEXT)]),
    Node::Choice { key: "id", namespaced: true, cases: ENTITIES, plain: PLAIN_ENTITIES },
]);

/// Entities whose identifier gives them nested data (the minecart and boat families, item
/// holders, traders...), or known only from some version on.
const ENTITIES: &[Case] = &[
    case("acacia_chest_boat", CHEST_ITEMS),
    case("allay", Node::All(&[Node::Fields(&[("Inventory", ITEMS)]), LISTENER])),
    case("area_effect_cloud", Node::Fields(&[("custom_particle", Node::Of(Kind::Particle))])),
    case("arrow", ARROW),
    case("bamboo_chest_raft", CHEST_ITEMS),
    case("birch_chest_boat", CHEST_ITEMS),
    case("block_display", Node::Fields(&[("block_state", STATE)])),
    case("cherry_chest_boat", CHEST_ITEMS),
    case("chest_minecart", Node::Fields(&[("DisplayState", STATE), ("Items", ITEMS)])),
    case("command_block_minecart", Node::Fields(&[("DisplayState", STATE), ("LastOutput", TEXT)])),
    case("cushion", Node::Plain).since(5000, 0),
    case("dark_oak_chest_boat", CHEST_ITEMS),
    case("donkey", CHEST_ITEMS),
    case("enderman", Node::Fields(&[("carriedBlockState", STATE)])),
    case("falling_block", Node::Fields(&[("BlockState", STATE), ("TileEntityData", BLOCK_ENTITY)])),
    case("firework_rocket", Node::Fields(&[("FireworksItem", ITEM)])),
    case("furnace_minecart", MINECART),
    case("glow_item_frame", HELD_ITEM),
    case("hopper_minecart", Node::Fields(&[("DisplayState", STATE), ("Items", ITEMS)])),
    case("item", HELD_ITEM),
    case("item_display", Node::Fields(&[("item", ITEM)])),
    case("item_frame", HELD_ITEM),
    case("jungle_chest_boat", CHEST_ITEMS),
    case("lingering_potion", HELD_ITEM),
    case("llama", CHEST_ITEMS),
    case("mangrove_chest_boat", CHEST_ITEMS),
    case("minecart", MINECART),
    case("mule", CHEST_ITEMS),
    case("oak_chest_boat", CHEST_ITEMS),
    case("ominous_item_spawner", Node::Fields(&[("item", ITEM)])),
    case("pale_oak_chest_boat", CHEST_ITEMS),
    case("piglin", Node::Fields(&[("Inventory", ITEMS)])),
    case("pillager", Node::Fields(&[("Inventory", ITEMS)])),
    case("poplar_boat", Node::Plain).since(4997, 0),
    case("poplar_chest_boat", CHEST_ITEMS).since(4997, 0),
    case("spawner_minecart", Node::All(&[MINECART, Node::Of(Kind::UntaggedSpawner)])),
    case("spectral_arrow", ARROW),
    case("splash_potion", HELD_ITEM),
    case("spruce_chest_boat", CHEST_ITEMS),
    case("text_display", Node::Fields(&[("text", TEXT)])),
    case("tnt", Node::Fields(&[("block_state", STATE)])),
    case("tnt_minecart", MINECART),
    case("trader_llama", CHEST_ITEMS),
    case("trident", Node::Fields(&[("inBlockState", STATE), ("item", ITEM)])),
    case("villager", TRADER),
    case("wandering_trader", TRADER),
    case("warden", LISTENER),
    case("zombie_villager", Node::Fields(&[("Offers", TRADES)])),
];

const CHEST_ITEMS: Node = Node::Fields(&[("Items", ITEMS)]);
const HELD_ITEM: Node = Node::Fields(&[("Item", ITEM)]);
const MINECART: Node = Node::Fields(&[("DisplayState", STATE)]);
const ARROW: Node = Node::Fields(&[("inBlockState", STATE), ("item", ITEM), ("weapon", ITEM)]);
const TRADER: Node = Node::Fields(&[("Inventory", ITEMS), ("Offers", TRADES)]);

/// Entities known at every version of this map to hold nothing nested beyond their equipment and
/// name.
#[rustfmt::skip]
const PLAIN_ENTITIES: &[&str] = &[
    "acacia_boat", "armadillo", "armor_stand", "axolotl", "bamboo_raft", "bat", "bee",
    "bee_stinger", "birch_boat", "blaze", "bogged", "breeze", "breeze_wind_charge", "camel",
    "camel_husk", "cat", "cave_spider", "cherry_boat", "chicken", "cod", "copper_golem", "cow",
    "creaking", "creaking_transient", "creeper", "dark_oak_boat", "dolphin", "dragon_fireball",
    "drowned", "egg", "elder_guardian", "end_crystal", "ender_dragon", "ender_pearl",
    "endermite", "evoker", "evoker_fangs", "experience_bottle", "experience_orb",
    "eye_of_ender", "fireball", "fox", "frog", "ghast", "giant", "glow_squid", "goat",
    "guardian", "happy_ghast", "hoglin", "horse", "husk", "illusioner", "interaction",
    "iron_golem", "jungle_boat", "leash_knot", "llama_spit", "magma_cube", "mangrove_boat",
    "mannequin", "marker", "mooshroom", "nautilus", "oak_boat", "ocelot", "painting",
    "pale_oak_boat", "panda", "parched", "parrot", "phantom", "pig", "piglin_brute",
    "polar_bear", "pufferfish", "rabbit", "ravager", "salmon", "sheep", "shulker",
    "shulker_bullet", "silverfish", "skeleton", "skeleton_horse", "slime", "small_fireball",
    "sniffer", "snow_golem", "snowball", "spider", "spruce_boat", "squid", "stray", "strider",
    "sulfur_cube", "tadpole", "tropical_fish", "turtle", "vex", "vindicator", "wind_charge",
    "witch", "wither", "wither_skeleton", "wither_skull", "wolf", "zoglin", "zombie",
    "zombie_horse", "zombie_nautilus", "zombified_piglin",
];

/// A block entity: its components, then the fields its identifier gives it.
const BLOCK_ENTITY_FIELDS: Node = Node::All(&[
    Node::Fields(&[("components", Node::Of(Kind::DataComponents))]),
    Node::Choice { key: "id", namespaced: true, cases: BLOCK_ENTITIES, plain: PLAIN_BLOCK_ENTITIES },
]);

/// Four item stacks, one per side (pot decorations since 4996, sherds since 4996.1).
const POT_FACES: Node = Node::Fields(&[("back", ITEM), ("left", ITEM), ("right", ITEM), ("front", ITEM)]);

/// Block entities whose identifier gives them nested data.
const BLOCK_ENTITIES: &[Case] = &[
    case("banner", NAMED),
    case("barrel", NAMED_CONTAINER),
    case("beacon", NAMED),
    case("beehive", Node::Fields(&[("bees", Node::List(&Node::Fields(&[("entity_data", ENTITY_TREE)])))])),
    case("blast_furnace", COOKER),
    case("brewing_stand", NAMED_CONTAINER),
    case("brushable_block", Node::Fields(&[("item", ITEM)])),
    case("campfire", CONTAINER),
    case("chest", NAMED_CONTAINER),
    case("chiseled_bookshelf", CONTAINER),
    case("command_block", Node::Fields(&[("CustomName", TEXT), ("LastOutput", TEXT)])),
    case("crafter", NAMED_CONTAINER),
    case("decorated_pot", Node::Fields(&[("sherds", Node::List(&ITEM_NAME)), ("item", ITEM)])).until(4996, 1),
    case("decorated_pot", Node::Fields(&[("sherds", POT_FACES), ("item", ITEM)])).since(4996, 1),
    case("dispenser", NAMED_CONTAINER),
    case("dropper", NAMED_CONTAINER),
    case("enchanting_table", NAMED),
    case("furnace", COOKER),
    case("hanging_sign", SIGN),
    case("hopper", NAMED_CONTAINER),
    case("jigsaw", Node::Fields(&[("final_state", Node::Of(Kind::FlatBlockState))])),
    case("jukebox", Node::Fields(&[("RecordItem", ITEM)])),
    case("lectern", Node::Fields(&[("Book", ITEM)])),
    case("mob_spawner", Node::Of(Kind::UntaggedSpawner)),
    case("piston", Node::Fields(&[("blockState", STATE)])),
    case("sculk_sensor", LISTENER),
    case("sculk_shrieker", LISTENER),
    case("shelf", CONTAINER),
    case("shulker_box", NAMED_CONTAINER),
    case("sign", SIGN),
    case("skull", Node::Fields(&[("custom_name", TEXT)])),
    case("smoker", COOKER),
    case(
        "test_instance_block",
        Node::Fields(&[
            ("data", Node::Fields(&[("error_message", TEXT)])),
            ("errors", Node::List(&Node::Fields(&[("text", TEXT)]))),
        ]),
    ),
    case("trapped_chest", NAMED_CONTAINER),
    case(
        "trial_spawner",
        Node::Fields(&[
            ("spawn_potentials", Node::List(&Node::Required(&[("data", Node::Required(&[("entity", ENTITY_TREE)]))]))),
            ("spawn_data", Node::Required(&[("entity", ENTITY_TREE)])),
        ]),
    ),
    case(
        "vault",
        Node::Fields(&[
            ("config", Node::Fields(&[("key_item", ITEM)])),
            ("server_data", Node::Fields(&[("items_to_eject", ITEMS)])),
            ("shared_data", Node::Fields(&[("display_item", ITEM)])),
        ]),
    ),
];

const NAMED: Node = Node::Fields(&[("CustomName", TEXT)]);
const CONTAINER: Node = Node::Fields(&[("Items", ITEMS)]);
const NAMED_CONTAINER: Node = Node::Fields(&[("Items", ITEMS), ("CustomName", TEXT)]);
const COOKER: Node =
    Node::Fields(&[("Items", ITEMS), ("CustomName", TEXT), ("RecipesUsed", Node::KeysOf(Kind::Recipe, &Node::Number))]);
const SIGN_SIDE: Node = Node::Fields(&[("messages", TEXTS), ("filtered_messages", TEXTS)]);
const SIGN: Node = Node::Fields(&[("front_text", SIGN_SIDE), ("back_text", SIGN_SIDE)]);

#[rustfmt::skip]
const PLAIN_BLOCK_ENTITIES: &[&str] = &[
    "DUMMY", "bell", "calibrated_sculk_sensor", "comparator", "conduit", "copper_golem_statue",
    "creaking_heart", "daylight_detector", "end_gateway", "end_portal", "ender_chest", "potent_sulfur",
    "sculk_catalyst", "structure_block", "test_block",
];

/// The components of an item stack or a block entity. From 4996 the game's map of them starts
/// again from the one of 4059: `can_break` and `can_place_on` take back that older layout.
fn data_components(schema: Schema) -> Node {
    if schema.at_least(4996, 0) { COMPONENTS_SINCE_4996 } else { COMPONENTS_BEFORE_4996 }
}

/// The blocks an adventure mode predicate names: one identifier or a list.
const PREDICATE_BLOCKS: Node = Node::Fields(&[("blocks", Node::Either(&[BLOCK_NAME, Node::List(&BLOCK_NAME)]))]);
/// Can-break / can-place-on before 4996: one predicate or a list of them.
const ADVENTURE_PREDICATES_BEFORE_4996: Node = Node::Either(&[PREDICATE_BLOCKS, Node::List(&PREDICATE_BLOCKS)]);
/// Can-break / can-place-on since 4996: the predicates under `predicates`.
const ADVENTURE_PREDICATES_SINCE_4996: Node = Node::Fields(&[("predicates", Node::List(&PREDICATE_BLOCKS))]);

/// The components, with the two layouts that differ between the epochs given.
macro_rules! components {
    ($adventure:expr, $pot_decorations:expr) => {
        Node::Fields(&[
            ("minecraft:bees", Node::List(&Node::Fields(&[("entity_data", ENTITY_TREE)]))),
            ("minecraft:block_entity_data", BLOCK_ENTITY),
            ("minecraft:bundle_contents", ITEMS),
            ("minecraft:can_break", $adventure),
            ("minecraft:can_place_on", $adventure),
            ("minecraft:charged_projectiles", ITEMS),
            ("minecraft:container", Node::List(&Node::Fields(&[("item", ITEM)]))),
            ("minecraft:entity_data", ENTITY_TREE),
            ("minecraft:pot_decorations", $pot_decorations),
            ("minecraft:custom_name", TEXT),
            ("minecraft:item_name", TEXT),
            ("minecraft:lore", TEXTS),
            (
                "minecraft:written_book_content",
                Node::Fields(&[(
                    "pages",
                    Node::List(&Node::Either(&[Node::Fields(&[("raw", TEXT), ("filtered", TEXT)]), TEXT])),
                )]),
            ),
            ("minecraft:use_remainder", ITEM),
            (
                "minecraft:equippable",
                Node::Fields(&[("allowed_entities", Node::Either(&[ENTITY_NAME, Node::List(&ENTITY_NAME)]))]),
            ),
            ("minecraft:sulfur_cube_content", ITEM),
        ])
    };
}

const COMPONENTS_BEFORE_4996: Node = components!(ADVENTURE_PREDICATES_BEFORE_4996, Node::List(&ITEM_NAME));
const COMPONENTS_SINCE_4996: Node = components!(ADVENTURE_PREDICATES_SINCE_4996, POT_FACES);

/// A text: plain text, a list of texts, or a compound with children and a hover event.
const TEXT_COMPONENT: Node = Node::Either(&[
    Node::Text,
    TEXTS,
    Node::Fields(&[
        ("extra", TEXTS),
        ("separator", TEXT),
        ("hover_event", Node::Choice { key: "action", namespaced: false, cases: HOVER_EVENTS, plain: &[] }),
    ]),
]);

const HOVER_EVENTS: &[Case] = &[
    case("show_entity", Node::Fields(&[("id", ENTITY_NAME), ("name", TEXT)])),
    // The hover event compound is the shown item stack itself.
    case("show_item", ITEM),
    case("show_text", Node::Fields(&[("value", TEXT)])),
];

/// `CriteriaType` is the text `CriteriaName` as the rules see it (`walk::split_criterion`).
const OBJECTIVE: Node = Node::Fields(&[
    ("CriteriaType", Node::Choice { key: "type", namespaced: false, cases: CRITERIA, plain: &[] }),
    ("DisplayName", TEXT),
]);

/// What a criterion counts, by type; `_special` is any criterion that is no statistic.
const CRITERIA: &[Case] = &[
    case("_special", Node::Fields(&[("id", Node::Text)])),
    case("minecraft:broken", Node::Fields(&[("id", ITEM_NAME)])),
    case("minecraft:crafted", Node::Fields(&[("id", ITEM_NAME)])),
    case("minecraft:custom", Node::Fields(&[("id", Node::Namespaced)])),
    case("minecraft:dropped", Node::Fields(&[("id", ITEM_NAME)])),
    case("minecraft:killed", Node::Fields(&[("id", ENTITY_NAME)])),
    case("minecraft:killed_by", Node::Fields(&[("id", ENTITY_NAME)])),
    case("minecraft:mined", Node::Fields(&[("id", BLOCK_NAME)])),
    case("minecraft:picked_up", Node::Fields(&[("id", ITEM_NAME)])),
    case("minecraft:used", Node::Fields(&[("id", ITEM_NAME)])),
];

/// The dimensions, each through its generator; the types are compared as they are written.
const WORLD_GEN_SETTINGS: Node = Node::Required(&[(
    "dimensions",
    Node::NamespacedKeys(&Node::Required(&[(
        "generator",
        Node::Choice { key: "type", namespaced: false, cases: GENERATORS, plain: &["minecraft:debug"] },
    )])),
)]);

const GENERATORS: &[Case] = &[
    case(
        "minecraft:flat",
        Node::Fields(&[(
            "settings",
            Node::Fields(&[("biome", BIOME), ("layers", Node::List(&Node::Fields(&[("block", BLOCK_NAME)])))]),
        )]),
    ),
    case(
        "minecraft:noise",
        Node::Fields(&[
            (
                "biome_source",
                Node::Choice { key: "type", namespaced: false, cases: BIOME_SOURCES, plain: &["minecraft:the_end"] },
            ),
            (
                "settings",
                Node::Either(&[
                    Node::Text,
                    Node::Fields(&[("default_block", BLOCK_NAME), ("default_fluid", BLOCK_NAME)]),
                ]),
            ),
        ]),
    ),
];

const BIOME_SOURCES: &[Case] = &[
    case("minecraft:checkerboard", Node::Required(&[("biomes", Node::List(&BIOME))])),
    case("minecraft:fixed", Node::Required(&[("biome", BIOME)])),
    // The list describes the biome source compound itself: only the first form ever reads.
    case(
        "minecraft:multi_noise",
        Node::Either(&[
            Node::Required(&[("preset", Node::Of(Kind::MultiNoiseParameterList))]),
            Node::List(&Node::Required(&[("biome", BIOME)])),
        ]),
    ),
];
