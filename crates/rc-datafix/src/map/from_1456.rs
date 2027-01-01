//! The map from step 1456 on, up to the current version. A step changes a layout through `since`
//! in [`shape`], or through the versions of the [`Case`]s of a choice: an identifier absent from
//! the `cases` in force and from the `plain` list is not known at that step.
//!
//! The layouts are those the official converter gives at each step (`tests/maps.rs`), oddities
//! included. Constants without a version in their name are the current layouts.

use super::*;
use crate::SavedData;

/// Where `kind` holds other data, in `schema`.
pub(super) fn shape(kind: Kind, schema: Schema) -> Node {
    let since = |version: i32, step: i32| schema.at_least(version, step);
    match kind {
        Kind::Level if since(4771, 0) => Node::Of(Kind::LevelSummary),
        Kind::Level => LEVEL_BEFORE_4771,
        Kind::Player if since(4312, 0) => PLAYER,
        Kind::Player => PLAYER_FIELDS,
        Kind::Chunk if since(5123, 0) => CHUNK,
        Kind::Chunk if since(5116, 0) => CHUNK_BEFORE_5123,
        Kind::Chunk if since(2842, 0) => CHUNK_BEFORE_5116,
        Kind::Chunk if since(2832, 0) => CHUNK_BEFORE_2842,
        Kind::Chunk if since(1466, 0) => CHUNK_BEFORE_2832,
        Kind::Chunk => CHUNK_BEFORE_1466,
        Kind::EntityChunk => Node::Fields(&[("Entities", ENTITY_TREES)]),
        Kind::Hotbar => Node::Values(&ITEMS),
        Kind::Structure => STRUCTURE,
        Kind::Stats => STATS,
        Kind::Advancements => ADVANCEMENTS,
        Kind::SavedData(data) => saved_data(data, schema),
        Kind::EntityTree => Node::All(&[Node::Fields(&[("Passengers", ENTITY_TREES)]), Node::Of(Kind::Entity)]),
        Kind::Entity if since(1458, 0) => ENTITY,
        Kind::Entity => ENTITY_BEFORE_1458,
        Kind::EntityEquipment if since(4301, 0) => EQUIPMENT,
        Kind::EntityEquipment => EQUIPMENT_BEFORE_4301,
        Kind::BlockEntity => BLOCK_ENTITY_FIELDS,
        Kind::ItemStack if schema.stacks_have_components() => {
            Node::Fields(&[("id", ITEM_NAME), ("components", Node::Of(Kind::DataComponents))])
        }
        Kind::ItemStack => Node::Fields(&[("id", ITEM_NAME), ("tag", ITEM_TAG)]),
        Kind::DataComponents => data_components(schema),
        Kind::VillagerTrade => Node::Fields(&[("buy", ITEM), ("buyB", ITEM), ("sell", ITEM)]),
        Kind::Particle if since(3818, 4) => Node::Fields(&[("item", ITEM), ("block_state", STATE)]),
        Kind::Particle => Node::Text,
        Kind::TextComponent if since(4292, 0) => TEXT_COMPONENT,
        Kind::TextComponent if since(4290, 0) => TEXT_COMPONENT_BEFORE_4292,
        // JSON in a text: only the rules look into it.
        Kind::TextComponent => Node::Text,
        Kind::UntaggedSpawner if since(2831, 0) => SPAWNER,
        Kind::UntaggedSpawner => SPAWNER_BEFORE_2831,
        Kind::Objective => OBJECTIVE,
        Kind::Team => Node::Fields(&[("MemberNamePrefix", TEXT), ("MemberNameSuffix", TEXT), ("DisplayName", TEXT)]),
        Kind::WorldGenSettings if since(2551, 0) => WORLD_GEN_SETTINGS,
        Kind::WorldGenSettings
        | Kind::LevelSummary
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
        | Kind::FluidName
        | Kind::Biome
        | Kind::Recipe
        | Kind::MultiNoiseParameterList => Node::Namespaced,
    }
}

const BOSS_EVENTS: Node = Node::Values(&Node::Fields(&[("Name", TEXT)]));

/// The player and the world generation settings it holds are converted as files of their own.
const LEVEL_BEFORE_4771: Node =
    Node::All(&[Node::Fields(&[("CustomBossEvents", BOSS_EVENTS)]), Node::Of(Kind::LevelSummary)]);

const PLAYER: Node = Node::All(&[Node::Of(Kind::EntityEquipment), PLAYER_FIELDS]);
const PLAYER_FIELDS: Node = Node::Fields(&[
    ("RootVehicle", Node::Fields(&[("Entity", ENTITY_TREE)])),
    ("ender_pearls", ENTITY_TREES),
    ("Inventory", ITEMS),
    ("EnderItems", ITEMS),
    ("ShoulderEntityLeft", ENTITY_TREE),
    ("ShoulderEntityRight", ENTITY_TREE),
    ("recipeBook", Node::Fields(&[("recipes", Node::List(&RECIPE)), ("toBeDisplayed", Node::List(&RECIPE))])),
]);

const CHUNK: Node = Node::Fields(&[
    ("entities", ENTITY_TREES),
    ("block_entities", CHUNK_BLOCK_ENTITIES),
    ("block_ticks", BLOCK_TICKS),
    ("fluid_ticks", FLUID_TICKS),
    ("UpgradeData", Node::Fields(&[("neighbor_block_ticks", BLOCK_TICKS), ("neighbor_fluid_ticks", FLUID_TICKS)])),
    ("sections", SECTIONS),
    ("structures", Node::Fields(&[("starts", STARTS)])),
]);
const CHUNK_BEFORE_5123: Node = Node::Fields(&[
    ("entities", ENTITY_TREES),
    ("block_entities", CHUNK_BLOCK_ENTITIES),
    ("block_ticks", BLOCK_TICKS),
    ("sections", SECTIONS),
    ("structures", Node::Fields(&[("starts", STARTS)])),
]);
const CHUNK_BEFORE_5116: Node = Node::Fields(&[
    ("entities", ENTITY_TREES),
    ("block_entities", CHUNK_BLOCK_ENTITIES),
    ("block_ticks", BLOCK_TICKS),
    ("sections", SECTIONS_BEFORE_5116),
    ("structures", Node::Fields(&[("starts", STARTS)])),
]);
/// A block entity the game does not know is kept as it is.
const CHUNK_BLOCK_ENTITIES: Node = Node::List(&Node::Either(&[BLOCK_ENTITY, Node::Plain]));
const BLOCK_TICKS: Node = Node::List(&Node::Required(&[("i", BLOCK_NAME)]));
const FLUID_TICKS: Node = Node::List(&Node::Required(&[("i", FLUID_NAME)]));
const SECTION_BIOMES: Node = Node::Fields(&[("palette", Node::List(&BIOME))]);
const SECTIONS: Node = Node::List(&Node::Fields(&[
    ("biomes", SECTION_BIOMES),
    ("noise_biomes", SECTION_BIOMES),
    ("block_states", Node::Fields(&[("palette", Node::List(&STATE))])),
]));
/// The biomes of 4 x 4 x 4 blocks, which `noise_biomes` holds since.
const SECTIONS_BEFORE_5116: Node = Node::List(&Node::Fields(&[
    ("biomes", SECTION_BIOMES),
    ("block_states", Node::Fields(&[("palette", Node::List(&STATE))])),
]));
const STARTS: Node = Node::Values(&Node::Of(Kind::StructureFeature));

/// Before 2842 everything is under `Level`, without which a chunk does not read.
const CHUNK_BEFORE_2842: Node =
    Node::Required(&[("Level", Node::All(&[LEVEL_FIELDS, Node::Fields(&[("Sections", SECTIONS_BEFORE_5116)]), LEVEL_STRUCTURES]))]);
const CHUNK_BEFORE_2832: Node =
    Node::Required(&[("Level", Node::All(&[LEVEL_FIELDS, SECTIONS_BEFORE_2832, LEVEL_STRUCTURES]))]);
const CHUNK_BEFORE_1466: Node = Node::Required(&[("Level", Node::All(&[LEVEL_FIELDS, SECTIONS_BEFORE_2832]))]);
const LEVEL_FIELDS: Node =
    Node::Fields(&[("Entities", ENTITY_TREES), ("TileEntities", CHUNK_BLOCK_ENTITIES), ("TileTicks", BLOCK_TICKS)]);
const SECTIONS_BEFORE_2832: Node =
    Node::Fields(&[("Sections", Node::List(&Node::Fields(&[("Palette", Node::List(&STATE))])))]);
const LEVEL_STRUCTURES: Node = Node::Fields(&[("Structures", Node::Fields(&[("Starts", STARTS)]))]);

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

fn saved_data(data: SavedData, schema: Schema) -> Node {
    match data {
        SavedData::CustomBossEvents => Node::Fields(&[("data", BOSS_EVENTS)]),
        SavedData::MapData if schema.at_least(3813, 0) => {
            Node::Fields(&[("data", Node::Fields(&[("banners", Node::List(&Node::Fields(&[("name", TEXT)])))]))])
        }
        SavedData::MapData => {
            Node::Fields(&[("data", Node::Fields(&[("banners", Node::List(&Node::Fields(&[("Name", TEXT)])))]))])
        }
        SavedData::Scoreboard => Node::Fields(&[(
            "data",
            Node::Fields(&[
                ("Objectives", Node::List(&Node::Of(Kind::Objective))),
                ("Teams", Node::List(&Node::Of(Kind::Team))),
                ("PlayerScores", Node::List(&Node::Fields(&[("display", TEXT)]))),
            ]),
        )]),
        SavedData::StructureFeatureIndices => Node::Fields(&[("data", Node::Fields(&[("Features", STARTS)]))]),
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

const EQUIPMENT_BEFORE_4301: Node =
    Node::Fields(&[("ArmorItems", ITEMS), ("HandItems", ITEMS), ("body_armor_item", ITEM), ("saddle", ITEM)]);

/// A game event listener (sculk sensors, wardens, allays).
const LISTENER: Node = Node::Fields(&[(
    "listener",
    Node::Fields(&[("event", Node::Fields(&[("game_event", Node::Of(Kind::GameEventName))]))]),
)]);

/// The entity of one spawn: `data` of a potential spawn, `SpawnData`.
const SPAWN: Node = Node::Required(&[("entity", ENTITY_TREE)]);
const SPAWNS: Node = Node::List(&Node::Required(&[("data", SPAWN)]));
const SPAWNER: Node = Node::Fields(&[("SpawnPotentials", SPAWNS), ("SpawnData", SPAWN)]);
const SPAWNER_BEFORE_2831: Node = Node::Fields(&[
    ("SpawnPotentials", Node::List(&Node::Required(&[("Entity", ENTITY_TREE)]))),
    ("SpawnData", ENTITY_TREE),
]);

const TRADES: Node = Node::Fields(&[("Recipes", Node::List(&Node::Of(Kind::VillagerTrade)))]);

/// An entity: its equipment, its name, then the fields its identifier gives it.
const ENTITY: Node =
    Node::All(&[Node::Of(Kind::EntityEquipment), Node::Fields(&[("CustomName", TEXT)]), ENTITY_OF_ITS_ID]);
/// Before 1458 the name is plain text, no text component.
const ENTITY_BEFORE_1458: Node =
    Node::All(&[Node::Of(Kind::EntityEquipment), Node::Fields(&[("CustomName", Node::Text)]), ENTITY_OF_ITS_ID]);
const ENTITY_OF_ITS_ID: Node = Node::Choice { key: "id", namespaced: true, cases: ENTITIES, plain: PLAIN_ENTITIES };

/// Entities whose identifier gives them nested data (the minecart and boat families, item
/// holders, traders...), or known only from some version on, or until one.
const ENTITIES: &[Case] = &[
    case("acacia_boat", Node::Plain).since(4067, 0),
    case("acacia_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("allay", Node::All(&[Node::Fields(&[("Inventory", ITEMS)]), LISTENER])).since(3083, 0),
    case("area_effect_cloud", Node::Fields(&[("Particle", Node::Of(Kind::Particle))])).until(4420, 0),
    case("area_effect_cloud", Node::Fields(&[("custom_particle", Node::Of(Kind::Particle))])).since(4420, 0),
    case("armadillo", Node::Plain).since(3799, 0),
    case("arrow", ARROW_BEFORE_3685).until(3685, 0),
    case("arrow", ARROW_BEFORE_3938).since(3685, 0).until(3938, 0),
    case("arrow", ARROW).since(3938, 0),
    case("axolotl", Node::Plain).since(2686, 0),
    case("bamboo_chest_raft", CHEST_ITEMS).since(4067, 0),
    case("bamboo_raft", Node::Plain).since(4067, 0),
    case("bee", Node::Plain).since(2100, 0),
    case("bee_stinger", Node::Plain).since(2100, 0),
    case("birch_boat", Node::Plain).since(4067, 0),
    case("birch_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("block_display", Node::Fields(&[("block_state", STATE)])).since(3325, 0),
    case("boat", Node::Plain).until(4067, 0),
    case("bogged", Node::Plain).since(3816, 0),
    case("breeze", Node::Plain).since(3689, 0),
    case("breeze_wind_charge", Node::Plain).since(3689, 0),
    // Its `SaddleItem` is not listed, unlike the ones of the other mounts.
    case("camel", Node::Plain).since(3203, 0),
    case("camel_husk", Node::Plain).since(4656, 0),
    case("cat", Node::Plain).since(1904, 0),
    case("cherry_boat", Node::Plain).since(4067, 0),
    case("cherry_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("chest_boat", CHEST_ITEMS).since(3082, 0).until(4067, 0),
    case("chest_minecart", CHEST_MINECART),
    case("cod", Node::Plain).since(1486, 0),
    case("cod_mob", Node::Plain).since(1470, 0).until(1486, 0),
    case("command_block_minecart", COMMAND_BLOCK_MINECART).since(1510, 0),
    case("commandblock_minecart", COMMAND_BLOCK_MINECART).until(1510, 0),
    case("copper_golem", Node::Plain).since(4531, 0),
    case("creaking", Node::Plain).since(4071, 0),
    case("creaking_transient", Node::Plain).since(4071, 0),
    case("cushion", Node::Plain).since(5000, 0),
    case("dark_oak_boat", Node::Plain).since(4067, 0),
    case("dark_oak_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("dolphin", Node::Plain).since(1470, 0),
    case("donkey", SADDLED_CHEST).until(4300, 0),
    case("donkey", CHEST_ITEMS).since(4300, 0),
    case("drowned", Node::Plain).since(1470, 0),
    case("end_crystal", Node::Plain).since(1510, 0),
    case("ender_crystal", Node::Plain).until(1510, 0),
    case("enderman", Node::Fields(&[("carriedBlockState", STATE)])),
    case("evocation_fangs", Node::Plain).until(1510, 0),
    case("evocation_illager", Node::Plain).until(1510, 0),
    case("evoker", Node::Plain).since(1510, 0),
    case("evoker_fangs", Node::Plain).since(1510, 0),
    case("experience_bottle", Node::Plain).since(1510, 0),
    case("experience_orb", Node::Plain).since(1510, 0),
    case("eye_of_ender", Node::Plain).since(1510, 0),
    case("eye_of_ender_signal", Node::Plain).until(1510, 0),
    case("falling_block", Node::Fields(&[("BlockState", STATE), ("TileEntityData", BLOCK_ENTITY)])),
    case("firework_rocket", FIREWORK).since(1510, 0),
    case("fireworks_rocket", FIREWORK).until(1510, 0),
    case("fox", Node::Plain).since(1931, 0),
    case("frog", Node::Plain).since(3078, 0),
    case("frostbite", Node::Plain).since(5121, 0),
    case("furnace_minecart", MINECART),
    case("glow_item_frame", HELD_ITEM).since(2688, 0),
    case("glow_squid", Node::Plain).since(2688, 0),
    case("goat", Node::Plain).since(2571, 0),
    case("happy_ghast", Node::Plain).since(4421, 0),
    case("hoglin", Node::Plain).since(2502, 0),
    case("hopper_minecart", CHEST_MINECART),
    case("horse", Node::Fields(&[("ArmorItem", ITEM), ("SaddleItem", ITEM)])).until(3808, 0),
    case("horse", SADDLED).since(3808, 0).until(4300, 0),
    case("horse", Node::Plain).since(4300, 0),
    case("ice_ball", HELD_ITEM).since(5121, 0),
    case("illager_beast", Node::Plain).since(1801, 0).until(1928, 0),
    case("illusion_illager", Node::Plain).until(1510, 0),
    case("illusioner", Node::Plain).since(1510, 0),
    case("interaction", Node::Plain).since(3328, 0),
    case("iron_golem", Node::Plain).since(1510, 0),
    case("item", HELD_ITEM),
    case("item_display", LOWERCASE_ITEM).since(3325, 0),
    case("item_frame", HELD_ITEM),
    case("jungle_boat", Node::Plain).since(4067, 0),
    case("jungle_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("lingering_potion", HELD_ITEM).since(4306, 0),
    case("llama", LLAMA_WITH_DECOR).until(3808, 1),
    case("llama", SADDLED_CHEST).since(3808, 1).until(4300, 0),
    case("llama", CHEST_ITEMS).since(4300, 0),
    case("mangrove_boat", Node::Plain).since(4067, 0),
    case("mangrove_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("mannequin", Node::Plain).since(4543, 0),
    case("marker", Node::Plain).since(2707, 0),
    case("minecart", MINECART),
    case("mule", SADDLED_CHEST).until(4300, 0),
    case("mule", CHEST_ITEMS).since(4300, 0),
    case("nautilus", Node::Plain).since(4648, 0),
    case("oak_boat", Node::Plain).since(4067, 0),
    case("oak_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("ominous_item_spawner", LOWERCASE_ITEM).since(3825, 0),
    case("pale_oak_boat", Node::Plain).since(4070, 0),
    case("pale_oak_chest_boat", CHEST_ITEMS).since(4070, 0),
    case("panda", Node::Plain).since(1800, 0),
    case("parched", Node::Plain).since(4656, 0),
    case("phantom", Node::Plain).since(1470, 0),
    case("piglin", Node::Fields(&[("Inventory", ITEMS)])).since(2505, 0),
    case("piglin_brute", Node::Plain).since(2568, 0),
    case("pillager", Node::Fields(&[("Inventory", ITEMS)])).since(1800, 0),
    case("poplar_boat", Node::Plain).since(4997, 0),
    case("poplar_chest_boat", CHEST_ITEMS).since(4997, 0),
    case("potion", Node::Fields(&[("Potion", ITEM)])).until(2511, 1),
    case("potion", HELD_ITEM).since(2511, 1).until(4306, 0),
    case("puffer_fish", Node::Plain).since(1470, 0).until(1483, 0),
    case("pufferfish", Node::Plain).since(1483, 0),
    case("ravager", Node::Plain).since(1928, 0),
    case("salmon", Node::Plain).since(1486, 0),
    case("salmon_mob", Node::Plain).since(1470, 0).until(1486, 0),
    case("skeleton_horse", SADDLED).until(4300, 0),
    case("skeleton_horse", Node::Plain).since(4300, 0),
    case("sniffer", Node::Plain).since(3326, 0),
    case("snow_golem", Node::Plain).since(1510, 0),
    case("snowman", Node::Plain).until(1510, 0),
    case("spawner_minecart", Node::All(&[MINECART, Node::Of(Kind::UntaggedSpawner)])),
    case("spectral_arrow", ARROW_BEFORE_3685).until(3685, 0),
    case("spectral_arrow", ARROW_BEFORE_3938).since(3685, 0).until(3938, 0),
    case("spectral_arrow", ARROW).since(3938, 0),
    case("splash_potion", HELD_ITEM).since(4306, 0),
    case("spruce_boat", Node::Plain).since(4067, 0),
    case("spruce_chest_boat", CHEST_ITEMS).since(4067, 0),
    case("strider", Node::Plain).since(2519, 0),
    case("sulfur_cube", Node::Plain).since(4881, 0),
    case("tadpole", Node::Plain).since(3078, 0),
    case("text_display", Node::Fields(&[("text", TEXT)])).since(3325, 0),
    case("tnt", Node::Plain).until(3683, 0),
    case("tnt", Node::Fields(&[("block_state", STATE)])).since(3683, 0),
    case("tnt_minecart", MINECART),
    case("trader_llama", LLAMA_WITH_DECOR).since(1929, 0).until(3808, 2),
    case("trader_llama", SADDLED_CHEST).since(3808, 2).until(4300, 0),
    case("trader_llama", CHEST_ITEMS).since(4300, 0),
    case("trident", Node::Fields(&[("inBlockState", STATE), ("Trident", ITEM)])).since(1470, 0).until(3685, 0),
    case("trident", ARROW_BEFORE_3938).since(3685, 0),
    case("tropical_fish", Node::Plain).since(1470, 0),
    case("turtle", Node::Plain).since(1470, 0),
    case("villager", TRADER),
    case("villager_golem", Node::Plain).until(1510, 0),
    case("vindication_illager", Node::Plain).until(1510, 0),
    case("vindicator", Node::Plain).since(1510, 0),
    case("wandering_trader", TRADER).since(1929, 0),
    case("warden", LISTENER).since(3081, 0),
    case("wind_charge", Node::Plain).since(3689, 0),
    case("xp_bottle", Node::Plain).until(1510, 0),
    case("xp_orb", Node::Plain).until(1510, 0),
    case("zoglin", Node::Plain).since(2522, 0),
    case("zombie_horse", SADDLED).until(4300, 0),
    case("zombie_horse", Node::Plain).since(4300, 0),
    case("zombie_nautilus", Node::Plain).since(4648, 0),
    case("zombie_pigman", Node::Plain).until(2509, 0),
    case("zombie_villager", Node::Fields(&[("Offers", TRADES)])),
    case("zombified_piglin", Node::Plain).since(2509, 0),
];

const CHEST_ITEMS: Node = Node::Fields(&[("Items", ITEMS)]);
const HELD_ITEM: Node = Node::Fields(&[("Item", ITEM)]);
const LOWERCASE_ITEM: Node = Node::Fields(&[("item", ITEM)]);
const FIREWORK: Node = Node::Fields(&[("FireworksItem", ITEM)]);
const MINECART: Node = Node::Fields(&[("DisplayState", STATE)]);
const CHEST_MINECART: Node = Node::Fields(&[("DisplayState", STATE), ("Items", ITEMS)]);
const COMMAND_BLOCK_MINECART: Node = Node::Fields(&[("DisplayState", STATE), ("LastOutput", TEXT)]);
const ARROW: Node = Node::Fields(&[("inBlockState", STATE), ("item", ITEM), ("weapon", ITEM)]);
const ARROW_BEFORE_3938: Node = Node::Fields(&[("inBlockState", STATE), ("item", ITEM)]);
const ARROW_BEFORE_3685: Node = Node::Fields(&[("inBlockState", STATE)]);
const TRADER: Node = Node::Fields(&[("Inventory", ITEMS), ("Offers", TRADES)]);
/// Mounts before their saddle and armor join their equipment (3808 to 4300).
const SADDLED: Node = Node::Fields(&[("SaddleItem", ITEM)]);
const SADDLED_CHEST: Node = Node::Fields(&[("Items", ITEMS), ("SaddleItem", ITEM)]);
const LLAMA_WITH_DECOR: Node = Node::Fields(&[("Items", ITEMS), ("SaddleItem", ITEM), ("DecorItem", ITEM)]);

/// Entities known at every version of this map to hold nothing nested beyond their equipment and
/// name.
#[rustfmt::skip]
const PLAIN_ENTITIES: &[&str] = &[
    "armor_stand", "bat", "blaze", "cave_spider", "chicken", "cow", "creeper", "dragon_fireball",
    "egg", "elder_guardian", "ender_dragon", "ender_pearl", "endermite", "fireball", "ghast",
    "giant", "guardian", "husk", "leash_knot", "llama_spit", "magma_cube", "mooshroom", "ocelot",
    "painting", "parrot", "pig", "polar_bear", "rabbit", "sheep", "shulker", "shulker_bullet",
    "silverfish", "skeleton", "slime", "small_fireball", "snowball", "spider", "squid", "stray",
    "vex", "witch", "wither", "wither_skeleton", "wither_skull", "wolf", "zombie",
];

/// A block entity: its components, then the fields its identifier gives it.
const BLOCK_ENTITY_FIELDS: Node = Node::All(&[
    Node::Fields(&[("components", Node::Of(Kind::DataComponents))]),
    Node::Choice { key: "id", namespaced: true, cases: BLOCK_ENTITIES, plain: PLAIN_BLOCK_ENTITIES },
]);

/// Four item stacks, one per side (pot decorations since 4996, sherds since 4996.1).
const POT_FACES: Node = Node::Fields(&[("back", ITEM), ("left", ITEM), ("right", ITEM), ("front", ITEM)]);

/// Block entities whose identifier gives them nested data, or known only from some version on, or
/// until one.
const BLOCK_ENTITIES: &[Case] = &[
    case("DUMMY", Node::Plain).since(1466, 0),
    case("banner", NAMED),
    case("barrel", NAMED_CONTAINER).since(1906, 0),
    case("beacon", Node::Plain).until(1458, 0),
    case("beacon", NAMED).since(1458, 0),
    case("bed", Node::Plain).until(4885, 0),
    case("beehive", Node::Fields(&[("Bees", Node::List(&Node::Fields(&[("EntityData", ENTITY_TREE)])))]))
        .since(2100, 0)
        .until(3818, 0),
    case("beehive", Node::Fields(&[("bees", BEES)])).since(3818, 0),
    case("bell", Node::Plain).since(1906, 0),
    case("blast_furnace", NAMED_CONTAINER).since(1906, 0).until(2501, 0),
    case("blast_furnace", COOKER).since(2501, 0),
    case("brewing_stand", CONTAINER).until(1458, 0),
    case("brewing_stand", NAMED_CONTAINER).since(1458, 0),
    case("brushable_block", LOWERCASE_ITEM).since(3438, 0),
    case("calibrated_sculk_sensor", Node::Plain).since(3438, 0),
    case("campfire", CONTAINER).since(1920, 0),
    case("chest", CONTAINER).until(1458, 0),
    case("chest", NAMED_CONTAINER).since(1458, 0),
    case("chiseled_bookshelf", CONTAINER).since(3204, 0),
    case("command_block", Node::Fields(&[("LastOutput", TEXT)])).until(1488, 0),
    case("command_block", Node::Fields(&[("CustomName", TEXT), ("LastOutput", TEXT)])).since(1488, 0),
    case("conduit", Node::Plain).since(1481, 0),
    case("copper_golem_statue", Node::Plain).since(4532, 0),
    case("crafter", NAMED_CONTAINER).since(3682, 0),
    case("creaking_heart", Node::Plain).since(4071, 0),
    case("decorated_pot", Node::Fields(&[("shards", Node::List(&ITEM_NAME)), ("item", ITEM)]))
        .since(3327, 0)
        .until(3448, 0),
    case("decorated_pot", Node::Fields(&[("sherds", Node::List(&ITEM_NAME)), ("item", ITEM)]))
        .since(3448, 0)
        .until(4996, 1),
    case("decorated_pot", Node::Fields(&[("sherds", POT_FACES), ("item", ITEM)])).since(4996, 1),
    case("dispenser", CONTAINER).until(1458, 0),
    case("dispenser", NAMED_CONTAINER).since(1458, 0),
    case("dropper", CONTAINER).until(1458, 0),
    case("dropper", NAMED_CONTAINER).since(1458, 0),
    case("enchanting_table", Node::Plain).until(1458, 0),
    case("enchanting_table", NAMED).since(1458, 0),
    case("furnace", CONTAINER).until(1458, 0),
    case("furnace", NAMED_CONTAINER).since(1458, 0).until(2501, 0),
    case("furnace", COOKER).since(2501, 0),
    case("hanging_sign", SIGN_LINES).since(3202, 0).until(3439, 1),
    case("hanging_sign", SIGN).since(3439, 1),
    case("hopper", CONTAINER).until(1458, 0),
    case("hopper", NAMED_CONTAINER).since(1458, 0),
    case("jigsaw", Node::Fields(&[("final_state", Node::Of(Kind::FlatBlockState))])).since(1909, 0),
    case("jukebox", Node::Fields(&[("RecordItem", ITEM)])),
    case("lectern", Node::Fields(&[("Book", ITEM)])).since(1906, 0),
    case("mob_spawner", Node::Of(Kind::UntaggedSpawner)),
    case("piston", Node::Fields(&[("blockState", STATE)])),
    case("potent_sulfur", Node::Plain).since(4881, 0),
    case("sculk_catalyst", Node::Plain).since(3076, 0),
    case("sculk_sensor", LISTENER).since(2684, 0),
    case("sculk_shrieker", LISTENER).since(3078, 0),
    case("shelf", CONTAINER).since(4533, 0),
    case("shulker_box", CONTAINER).until(1458, 0),
    case("shulker_box", NAMED_CONTAINER).since(1458, 0),
    case("sign", SIGN_LINES).until(3439, 0),
    case("sign", SIGN).since(3439, 0),
    case("skull", Node::Fields(&[("custom_name", TEXT)])),
    case("smoker", NAMED_CONTAINER).since(1906, 0).until(2501, 0),
    case("smoker", COOKER).since(2501, 0),
    case("suspicious_sand", LOWERCASE_ITEM).since(3327, 0).until(3438, 0),
    case("test_block", Node::Plain).since(4302, 0),
    case(
        "test_instance_block",
        Node::Fields(&[
            ("data", Node::Fields(&[("error_message", TEXT)])),
            ("errors", Node::List(&Node::Fields(&[("text", TEXT)]))),
        ]),
    )
    .since(4302, 0),
    case("trapped_chest", CONTAINER).until(1458, 0),
    case("trapped_chest", NAMED_CONTAINER).since(1458, 0),
    case("trial_spawner", Node::Fields(&[("spawn_potentials", SPAWNS), ("spawn_data", SPAWN)])).since(3689, 0),
    case(
        "vault",
        Node::Fields(&[
            ("config", Node::Fields(&[("key_item", ITEM)])),
            ("server_data", Node::Fields(&[("items_to_eject", ITEMS)])),
            ("shared_data", Node::Fields(&[("display_item", ITEM)])),
        ]),
    )
    .since(3807, 0),
];

const NAMED: Node = Node::Fields(&[("CustomName", TEXT)]);
const CONTAINER: Node = Node::Fields(&[("Items", ITEMS)]);
const NAMED_CONTAINER: Node = Node::Fields(&[("Items", ITEMS), ("CustomName", TEXT)]);
const COOKER: Node =
    Node::Fields(&[("Items", ITEMS), ("CustomName", TEXT), ("RecipesUsed", Node::KeysOf(Kind::Recipe, &Node::Number))]);
const SIGN_SIDE: Node = Node::Fields(&[("messages", TEXTS), ("filtered_messages", TEXTS)]);
const SIGN: Node = Node::Fields(&[("front_text", SIGN_SIDE), ("back_text", SIGN_SIDE)]);
/// A sign with one side: 3439 for the standing and wall ones, 3439.1 for the hanging ones.
const SIGN_LINES: Node = Node::Fields(&[
    ("Text1", TEXT),
    ("Text2", TEXT),
    ("Text3", TEXT),
    ("Text4", TEXT),
    ("FilteredText1", TEXT),
    ("FilteredText2", TEXT),
    ("FilteredText3", TEXT),
    ("FilteredText4", TEXT),
]);
const BEES: Node = Node::List(&Node::Fields(&[("entity_data", ENTITY_TREE)]));

/// Block entities known at every version of this map to hold nothing nested beyond their
/// components.
#[rustfmt::skip]
const PLAIN_BLOCK_ENTITIES: &[&str] =
    &["comparator", "daylight_detector", "end_gateway", "end_portal", "ender_chest", "structure_block"];

/// The `tag` of an item stack, which the components replace at 3818.5.
const ITEM_TAG: Node = Node::Fields(&[
    ("EntityTag", ENTITY_TREE),
    ("BlockEntityTag", BLOCK_ENTITY),
    ("CanDestroy", Node::List(&BLOCK_NAME)),
    ("CanPlaceOn", Node::List(&BLOCK_NAME)),
    ("Items", ITEMS),
    ("ChargedProjectiles", ITEMS),
    ("pages", TEXTS),
    ("filtered_pages", Node::Values(&TEXT)),
    ("display", Node::Fields(&[("Name", TEXT), ("Lore", TEXTS)])),
]);

/// The components of an item stack or a block entity. From 4996 the game's map of them starts
/// again from the one of 4059: `can_break` and `can_place_on` take back that older layout.
fn data_components(schema: Schema) -> Node {
    if schema.at_least(4996, 0) {
        COMPONENTS
    } else if schema.at_least(4307, 0) {
        COMPONENTS_BEFORE_4996
    } else if schema.at_least(4059, 0) {
        COMPONENTS_BEFORE_4307
    } else if schema.at_least(3818, 3) {
        COMPONENTS_BEFORE_4059
    } else {
        Node::Plain
    }
}

/// The blocks an adventure mode predicate names: one identifier or a list.
const PREDICATE_BLOCKS: Node = Node::Fields(&[("blocks", Node::Either(&[BLOCK_NAME, Node::List(&BLOCK_NAME)]))]);
/// Can-break / can-place-on: the predicates under `predicates`.
const ADVENTURE_PREDICATES: Node = Node::Fields(&[("predicates", Node::List(&PREDICATE_BLOCKS))]);
/// Can-break / can-place-on from 4307 to 4996: one predicate or a list of them.
const BARE_ADVENTURE_PREDICATES: Node = Node::Either(&[PREDICATE_BLOCKS, Node::List(&PREDICATE_BLOCKS)]);

/// The components, with the two layouts that differ between the epochs given, and the components
/// that not every epoch lists.
macro_rules! components {
    ($adventure:expr, $pot_decorations:expr, $($more:expr),+) => {
        Node::Fields(&[
            ("minecraft:bees", BEES),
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
            $($more),+
        ])
    };
}

const COMPONENTS: Node = components!(ADVENTURE_PREDICATES, POT_FACES, USE_REMAINDER, EQUIPPABLE, SULFUR_CUBE_CONTENT);
const COMPONENTS_BEFORE_4996: Node =
    components!(BARE_ADVENTURE_PREDICATES, Node::List(&ITEM_NAME), USE_REMAINDER, EQUIPPABLE, SULFUR_CUBE_CONTENT);
const COMPONENTS_BEFORE_4307: Node =
    components!(ADVENTURE_PREDICATES, Node::List(&ITEM_NAME), USE_REMAINDER, EQUIPPABLE, SULFUR_CUBE_CONTENT);
const COMPONENTS_BEFORE_4059: Node = components!(
    ADVENTURE_PREDICATES,
    Node::List(&ITEM_NAME),
    ("minecraft:food", Node::Fields(&[("using_converts_to", ITEM)]))
);

const USE_REMAINDER: (&str, Node) = ("minecraft:use_remainder", ITEM);
const EQUIPPABLE: (&str, Node) = (
    "minecraft:equippable",
    Node::Fields(&[("allowed_entities", Node::Either(&[ENTITY_NAME, Node::List(&ENTITY_NAME)]))]),
);
const SULFUR_CUBE_CONTENT: (&str, Node) = ("minecraft:sulfur_cube_content", ITEM);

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
/// At 4290 and 4291.
const TEXT_COMPONENT_BEFORE_4292: Node = Node::Either(&[
    Node::Text,
    TEXTS,
    Node::Fields(&[
        ("extra", TEXTS),
        ("separator", TEXT),
        ("hoverEvent", Node::Choice { key: "action", namespaced: false, cases: HOVER_EVENTS_BEFORE_4292, plain: &[] }),
    ]),
]);

const HOVER_EVENTS: &[Case] = &[
    case("show_entity", Node::Fields(&[("id", ENTITY_NAME), ("name", TEXT)])),
    // The hover event compound is the shown item stack itself.
    case("show_item", ITEM),
    case("show_text", Node::Fields(&[("value", TEXT)])),
];
const HOVER_EVENTS_BEFORE_4292: &[Case] = &[
    case("show_entity", Node::Fields(&[("type", ENTITY_NAME), ("name", TEXT)])),
    // An item written as its identifier reads as a stack: the second form never serves.
    case("show_item", Node::Fields(&[("contents", Node::Either(&[ITEM, ITEM_NAME]))])),
    case("show_text", Node::Fields(&[("contents", TEXT)])),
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
    // The list describes the biome source compound itself, so it never reads.
    case("minecraft:multi_noise", NOISE_BIOMES).until(2832, 0),
    case(
        "minecraft:multi_noise",
        Node::Either(&[Node::Required(&[("preset", Node::Of(Kind::MultiNoiseParameterList))]), NOISE_BIOMES]),
    )
    .since(2832, 0),
    case("minecraft:vanilla_layered", Node::Plain).until(2832, 0),
];
const NOISE_BIOMES: Node = Node::List(&Node::Required(&[("biome", BIOME)]));
