//! The map from the oldest step (99) to step 1451.7, which stays in force until 1456. A step
//! changes a layout through `schema.at_least` in [`shape`], and the identifiers known by a choice
//! through the versions of their [`Case`]s. Entities until 704 and block entities until 703 are
//! named by a text of no namespace, compared as it is written: they have lists of their own.

use super::*;
use crate::SavedData;

/// Where `kind` holds other data, in `schema`.
pub(super) fn shape(kind: Kind, schema: Schema) -> Node {
    match kind {
        Kind::Level => LEVEL,
        Kind::Player if schema.at_least(1022, 0) => PLAYER,
        Kind::Player if schema.at_least(135, 0) => PLAYER_BEFORE_1022,
        Kind::Player => PLAYER_BEFORE_135,
        Kind::Chunk if schema.at_least(1451, 1) => Node::Required(&[("Level", CHUNK_LEVEL)]),
        Kind::Chunk => Node::Required(&[("Level", CHUNK_LEVEL_BEFORE_1451_1)]),
        Kind::SavedData(SavedData::MapData) => {
            Node::Fields(&[("data", Node::Fields(&[("banners", Node::List(&Node::Fields(&[("Name", TEXT)])))]))])
        }
        Kind::EntityTree if schema.at_least(135, 0) => {
            Node::All(&[Node::Fields(&[("Passengers", ENTITY_TREES)]), Node::Of(Kind::Entity)])
        }
        // The outermost entity is the rider, its vehicle inside.
        Kind::EntityTree => Node::All(&[Node::Fields(&[("Riding", ENTITY_TREE)]), Node::Of(Kind::Entity)]),
        Kind::Entity if schema.at_least(705, 0) => ENTITY,
        Kind::Entity => ENTITY_BEFORE_705,
        Kind::EntityEquipment if schema.at_least(100, 0) => EQUIPMENT,
        Kind::EntityEquipment => Node::Fields(&[("Equipment", ITEMS)]),
        Kind::BlockEntity if schema.at_least(704, 0) => BLOCK_ENTITY_FIELDS,
        Kind::BlockEntity => BLOCK_ENTITY_FIELDS_BEFORE_704,
        Kind::ItemStack if schema.at_least(102, 0) => Node::Fields(&[("id", ITEM_NAME), ("tag", ITEM_TAG)]),
        Kind::ItemStack => Node::Fields(&[("id", NUMBER_OR_ITEM_NAME), ("tag", ITEM_TAG)]),
        Kind::UntaggedSpawner if schema.at_least(106, 0) => SPAWNER,
        Kind::BlockName if !schema.at_least(1451, 4) => Node::Either(&[Node::Number, Node::Namespaced]),
        Kind::Particle | Kind::TextComponent => Node::Text,
        Kind::Stats | Kind::Objective if !schema.at_least(1451, 6) => Node::Plain,
        Kind::DataComponents | Kind::UntaggedSpawner | Kind::WorldGenSettings => Node::Plain,
        // As at 1456, at every step (statistics and objectives: from 1451.6).
        _ => from_1456::shape(kind, schema),
    }
}

const LEVEL: Node = Node::All(&[
    Node::Fields(&[("CustomBossEvents", Node::Values(&Node::Fields(&[("Name", TEXT)])))]),
    Node::Of(Kind::LevelSummary),
]);

const PLAYER_BEFORE_135: Node = Node::Fields(&[("Inventory", ITEMS), ("EnderItems", ITEMS)]);
const PLAYER_BEFORE_1022: Node = Node::All(&[
    Node::Fields(&[("RootVehicle", Node::Fields(&[("Entity", ENTITY_TREE)])), ("ender_pearls", ENTITY_TREES)]),
    PLAYER_BEFORE_135,
]);
const PLAYER: Node = Node::All(&[
    PLAYER_BEFORE_1022,
    Node::Fields(&[
        ("ShoulderEntityLeft", ENTITY_TREE),
        ("ShoulderEntityRight", ENTITY_TREE),
        ("recipeBook", Node::Fields(&[("recipes", Node::List(&RECIPE)), ("toBeDisplayed", Node::List(&RECIPE))])),
    ]),
]);

const CHUNK_LEVEL_BEFORE_1451_1: Node = Node::Fields(&[
    ("Entities", ENTITY_TREES),
    // A block entity the game does not know is kept as it is.
    ("TileEntities", Node::List(&Node::Either(&[BLOCK_ENTITY, Node::Plain]))),
    ("TileTicks", Node::List(&Node::Required(&[("i", BLOCK_NAME)]))),
]);
const CHUNK_LEVEL: Node = Node::All(&[
    CHUNK_LEVEL_BEFORE_1451_1,
    Node::Fields(&[("Sections", Node::List(&Node::Fields(&[("Palette", Node::List(&STATE))])))]),
]);

const EQUIPMENT: Node =
    Node::Fields(&[("ArmorItems", ITEMS), ("HandItems", ITEMS), ("body_armor_item", ITEM), ("saddle", ITEM)]);

const NUMBER_OR_ITEM_NAME: Node = Node::Either(&[Node::Number, ITEM_NAME]);

/// The `tag` of an item stack.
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

const SPAWNER: Node = Node::Fields(&[
    ("SpawnPotentials", Node::List(&Node::Required(&[("Entity", ENTITY_TREE)]))),
    ("SpawnData", ENTITY_TREE),
]);

// ---- Entities ----

/// An entity: its equipment, its name (not a text component yet), then the fields its identifier
/// gives it.
macro_rules! entity {
    ($namespaced:expr, $cases:expr, $plain:expr) => {
        Node::All(&[
            Node::Of(Kind::EntityEquipment),
            Node::Fields(&[("CustomName", Node::Text)]),
            Node::Choice { key: "id", namespaced: $namespaced, cases: $cases, plain: $plain },
        ])
    };
}

const ENTITY_BEFORE_705: Node = entity!(false, ENTITIES_BEFORE_705, PLAIN_ENTITIES_BEFORE_705);
const ENTITY: Node = entity!(true, ENTITIES, PLAIN_ENTITIES);

/// A projectile, and the block it is stuck in.
const IN_TILE: Node = Node::Fields(&[("inTile", BLOCK_NAME)]);
const CARRIED: Node = Node::Fields(&[("carried", BLOCK_NAME)]);
const FALLING_BLOCK: Node = Node::Fields(&[("Block", BLOCK_NAME), ("TileEntityData", BLOCK_ENTITY)]);
/// A minecart, and the block it shows.
const MINECART: Node = Node::Fields(&[("DisplayTile", BLOCK_NAME)]);
const CHEST_MINECART: Node = Node::Fields(&[("DisplayTile", BLOCK_NAME), ("Items", ITEMS)]);
const COMMAND_MINECART: Node = Node::Fields(&[("DisplayTile", BLOCK_NAME), ("LastOutput", TEXT)]);
const SPAWNER_MINECART: Node = Node::All(&[MINECART, Node::Of(Kind::UntaggedSpawner)]);

// The same since 1451.3.
const IN_STATE: Node = Node::Fields(&[("inBlockState", STATE)]);
const CARRIED_STATE: Node = Node::Fields(&[("carriedBlockState", STATE)]);
const FALLING_STATE: Node = Node::Fields(&[("BlockState", STATE), ("TileEntityData", BLOCK_ENTITY)]);
const STATE_MINECART: Node = Node::Fields(&[("DisplayState", STATE)]);
const CHEST_STATE_MINECART: Node = Node::Fields(&[("DisplayState", STATE), ("Items", ITEMS)]);
const COMMAND_STATE_MINECART: Node = Node::Fields(&[("DisplayState", STATE), ("LastOutput", TEXT)]);
const SPAWNER_STATE_MINECART: Node = Node::All(&[STATE_MINECART, Node::Of(Kind::UntaggedSpawner)]);

const HELD_ITEM: Node = Node::Fields(&[("Item", ITEM)]);
const FIREWORK: Node = Node::Fields(&[("FireworksItem", ITEM)]);
const EFFECT_CLOUD: Node = Node::Fields(&[("Particle", Node::Of(Kind::Particle))]);
const SADDLED: Node = Node::Fields(&[("SaddleItem", ITEM)]);
const HORSE: Node = Node::Fields(&[("ArmorItem", ITEM), ("SaddleItem", ITEM)]);
const CHESTED_HORSE: Node = Node::Fields(&[("Items", ITEMS), ("SaddleItem", ITEM)]);
const OFFERS: Node =
    Node::Fields(&[("Offers", Node::Fields(&[("Recipes", Node::List(&Node::Of(Kind::VillagerTrade)))]))]);
const VILLAGER: Node = Node::All(&[Node::Fields(&[("Inventory", ITEMS)]), OFFERS]);

/// Entities until 704 whose identifier gives them nested data, or known only at some steps.
const ENTITIES_BEFORE_705: &[Case] = &[
    case("AreaEffectCloud", EFFECT_CLOUD),
    case("Arrow", IN_TILE),
    case("Donkey", CHESTED_HORSE).since(703, 0),
    case("ElderGuardian", Node::Plain).since(700, 0),
    case("Enderman", CARRIED),
    case("EntityHorse", Node::Fields(&[("Items", ITEMS), ("ArmorItem", ITEM), ("SaddleItem", ITEM)])).until(703, 0),
    case("FallingSand", FALLING_BLOCK),
    case("Fireball", IN_TILE),
    case("FireworksRocketEntity", FIREWORK),
    case("Horse", HORSE).since(703, 0),
    case("Husk", Node::Plain).since(702, 0),
    case("Item", HELD_ITEM),
    case("ItemFrame", HELD_ITEM),
    // Rideable, chest or furnace: the rule of 107 tells them apart by their `Type`.
    case("Minecart", CHEST_MINECART).until(107, 0),
    case("MinecartChest", CHEST_MINECART),
    case("MinecartCommandBlock", COMMAND_MINECART),
    case("MinecartFurnace", MINECART),
    case("MinecartHopper", CHEST_MINECART),
    case("MinecartRideable", MINECART),
    case("MinecartSpawner", SPAWNER_MINECART),
    case("MinecartTNT", MINECART),
    case("Mule", CHESTED_HORSE).since(703, 0),
    case("PolarBear", Node::Plain).since(501, 0),
    case("SkeletonHorse", SADDLED).since(703, 0),
    case("SmallFireball", IN_TILE),
    case("Snowball", IN_TILE),
    case("SpectralArrow", IN_TILE),
    case("Stray", Node::Plain).since(701, 0),
    case("ThrownEgg", IN_TILE),
    case("ThrownEnderpearl", IN_TILE),
    case("ThrownExpBottle", IN_TILE),
    case("ThrownPotion", Node::Fields(&[("inTile", BLOCK_NAME), ("Potion", ITEM)])),
    case("TippedArrow", IN_TILE).until(143, 0),
    case("Villager", VILLAGER),
    case("WitherSkeleton", Node::Plain).since(701, 0),
    case("WitherSkull", IN_TILE),
    case("ZombieHorse", SADDLED).since(703, 0),
    case("ZombieVillager", OFFERS).since(702, 0),
];

/// Entities known at every step until 704 to hold nothing nested beyond their equipment.
#[rustfmt::skip]
const PLAIN_ENTITIES_BEFORE_705: &[&str] = &[
    "ArmorStand", "Bat", "Blaze", "Boat", "CaveSpider", "Chicken", "Cow", "Creeper", "DragonFireball",
    "EnderCrystal", "EnderDragon", "Endermite", "EyeOfEnderSignal", "Ghast", "Giant", "Guardian",
    "LavaSlime", "LeashKnot", "MushroomCow", "Ozelot", "Painting", "Pig", "PigZombie", "PrimedTnt",
    "Rabbit", "Sheep", "Shulker", "ShulkerBullet", "Silverfish", "Skeleton", "Slime", "SnowMan",
    "Spider", "Squid", "VillagerGolem", "Witch", "WitherBoss", "Wolf", "XPOrb", "Zombie",
];

/// Entities since 705 whose identifier gives them nested data.
const ENTITIES: &[Case] = &[
    case("area_effect_cloud", EFFECT_CLOUD),
    case("arrow", IN_TILE).until(1451, 3),
    case("arrow", IN_STATE).since(1451, 3),
    case("chest_minecart", CHEST_MINECART).until(1451, 3),
    case("chest_minecart", CHEST_STATE_MINECART).since(1451, 3),
    case("commandblock_minecart", COMMAND_MINECART).until(1451, 3),
    case("commandblock_minecart", COMMAND_STATE_MINECART).since(1451, 3),
    case("donkey", CHESTED_HORSE),
    case("egg", IN_TILE).until(1451, 3),
    case("egg", Node::Plain).since(1451, 3),
    case("ender_pearl", IN_TILE).until(1451, 3),
    case("ender_pearl", Node::Plain).since(1451, 3),
    case("enderman", CARRIED).until(1451, 3),
    case("enderman", CARRIED_STATE).since(1451, 3),
    case("falling_block", FALLING_BLOCK).until(1451, 3),
    case("falling_block", FALLING_STATE).since(1451, 3),
    case("fireball", IN_TILE).until(1451, 3),
    case("fireball", Node::Plain).since(1451, 3),
    case("fireworks_rocket", FIREWORK),
    case("furnace_minecart", MINECART).until(1451, 3),
    case("furnace_minecart", STATE_MINECART).since(1451, 3),
    case("hopper_minecart", CHEST_MINECART).until(1451, 3),
    case("hopper_minecart", CHEST_STATE_MINECART).since(1451, 3),
    case("horse", HORSE),
    case("item", HELD_ITEM),
    case("item_frame", HELD_ITEM),
    case("llama", Node::Fields(&[("Items", ITEMS), ("SaddleItem", ITEM), ("DecorItem", ITEM)])),
    case("minecart", MINECART).until(1451, 3),
    case("minecart", STATE_MINECART).since(1451, 3),
    case("mule", CHESTED_HORSE),
    // The potion before the block, after it until 704: that makes the game's rule of 705 fail.
    case("potion", Node::Fields(&[("Potion", ITEM), ("inTile", BLOCK_NAME)])).until(1451, 3),
    case("potion", Node::Fields(&[("Potion", ITEM)])).since(1451, 3),
    case("skeleton_horse", SADDLED),
    case("small_fireball", IN_TILE).until(1451, 3),
    case("small_fireball", Node::Plain).since(1451, 3),
    case("snowball", IN_TILE).until(1451, 3),
    case("snowball", Node::Plain).since(1451, 3),
    case("spawner_minecart", SPAWNER_MINECART).until(1451, 3),
    case("spawner_minecart", SPAWNER_STATE_MINECART).since(1451, 3),
    case("spectral_arrow", IN_TILE).until(1451, 3),
    case("spectral_arrow", IN_STATE).since(1451, 3),
    case("tnt_minecart", MINECART).until(1451, 3),
    case("tnt_minecart", STATE_MINECART).since(1451, 3),
    case("villager", VILLAGER),
    case("wither_skull", IN_TILE).until(1451, 3),
    case("wither_skull", Node::Plain).since(1451, 3),
    case("xp_bottle", IN_TILE).until(1451, 3),
    case("xp_bottle", Node::Plain).since(1451, 3),
    case("zombie_horse", SADDLED),
    case("zombie_villager", OFFERS),
];

/// Entities known at every step since 705 to hold nothing nested beyond their equipment.
#[rustfmt::skip]
const PLAIN_ENTITIES: &[&str] = &[
    "armor_stand", "bat", "blaze", "boat", "cave_spider", "chicken", "cow", "creeper", "dragon_fireball",
    "elder_guardian", "ender_crystal", "ender_dragon", "endermite", "evocation_fangs", "evocation_illager",
    "eye_of_ender_signal", "ghast", "giant", "guardian", "husk", "illusion_illager", "leash_knot",
    "llama_spit", "magma_cube", "mooshroom", "ocelot", "painting", "parrot", "pig", "polar_bear", "rabbit",
    "sheep", "shulker", "shulker_bullet", "silverfish", "skeleton", "slime", "snowman", "spider", "squid",
    "stray", "tnt", "vex", "villager_golem", "vindication_illager", "witch", "wither", "wither_skeleton",
    "wolf", "xp_orb", "zombie", "zombie_pigman",
];

// ---- Block entities ----

/// A block entity: its components, then the fields its identifier gives it.
macro_rules! block_entity {
    ($namespaced:expr, $cases:expr, $plain:expr) => {
        Node::All(&[
            Node::Fields(&[("components", Node::Of(Kind::DataComponents))]),
            Node::Choice { key: "id", namespaced: $namespaced, cases: $cases, plain: $plain },
        ])
    };
}

const BLOCK_ENTITY_FIELDS_BEFORE_704: Node =
    block_entity!(false, BLOCK_ENTITIES_BEFORE_704, PLAIN_BLOCK_ENTITIES_BEFORE_704);
const BLOCK_ENTITY_FIELDS: Node = block_entity!(true, BLOCK_ENTITIES, PLAIN_BLOCK_ENTITIES);

const CONTAINER: Node = Node::Fields(&[("Items", ITEMS)]);
const JUKEBOX: Node = Node::Fields(&[("RecordItem", ITEM)]);
const SIGN: Node = Node::Fields(&[
    ("Text1", TEXT),
    ("Text2", TEXT),
    ("Text3", TEXT),
    ("Text4", TEXT),
    ("FilteredText1", TEXT),
    ("FilteredText2", TEXT),
    ("FilteredText3", TEXT),
    ("FilteredText4", TEXT),
]);
const COMMAND_BLOCK: Node = Node::Fields(&[("LastOutput", TEXT)]);
const SKULL: Node = Node::Fields(&[("custom_name", TEXT)]);
const BANNER: Node = Node::Fields(&[("CustomName", TEXT)]);
const FLOWER_POT: Node = Node::Fields(&[("Item", NUMBER_OR_ITEM_NAME)]);

/// Block entities until 703 whose identifier gives them nested data.
const BLOCK_ENTITIES_BEFORE_704: &[Case] = &[
    case("Banner", BANNER),
    // The brewing stand; the command block is `Control`, the dispenser `Trap`.
    case("Cauldron", CONTAINER),
    case("Chest", CONTAINER),
    case("Control", COMMAND_BLOCK),
    case("Dropper", CONTAINER),
    case("FlowerPot", FLOWER_POT),
    case("Furnace", CONTAINER),
    case("Hopper", CONTAINER),
    case("MobSpawner", Node::Of(Kind::UntaggedSpawner)),
    case("RecordPlayer", JUKEBOX),
    case("Sign", SIGN),
    case("Skull", SKULL),
    case("Trap", CONTAINER),
];

#[rustfmt::skip]
const PLAIN_BLOCK_ENTITIES_BEFORE_704: &[&str] = &[
    "Airportal", "Beacon", "Comparator", "DLDetector", "EnchantTable", "EndGateway", "EnderChest", "Music",
    "Piston", "Structure",
];

/// Block entities since 704 whose identifier gives them nested data, or known only at some steps.
const BLOCK_ENTITIES: &[Case] = &[
    case("banner", BANNER),
    case("bed", Node::Plain).since(1125, 0),
    case("brewing_stand", CONTAINER),
    case("chest", CONTAINER),
    case("command_block", COMMAND_BLOCK),
    case("dispenser", CONTAINER),
    case("dropper", CONTAINER),
    case("flower_pot", FLOWER_POT).until(1451, 5),
    case("furnace", CONTAINER),
    case("hopper", CONTAINER),
    case("jukebox", JUKEBOX),
    case("mob_spawner", Node::Of(Kind::UntaggedSpawner)),
    case("noteblock", Node::Plain).until(1451, 5),
    case("piston", Node::Plain).until(1451, 2),
    case("piston", Node::Fields(&[("blockState", STATE)])).since(1451, 2),
    case("shulker_box", CONTAINER).since(808, 0),
    case("sign", SIGN),
    case("skull", SKULL),
    case("trapped_chest", CONTAINER).since(1451, 0),
];

#[rustfmt::skip]
const PLAIN_BLOCK_ENTITIES: &[&str] = &[
    "beacon", "comparator", "daylight_detector", "enchanting_table", "end_gateway", "end_portal", "ender_chest",
    "structure_block",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The layout of `kind` in the map of version key `key`, and the identifiers known there.
    fn layout(kind: Kind, key: i32) -> (Node, Vec<(&'static str, Node)>) {
        let schema = Schema(key);
        let node = shape(kind, schema);
        let mut known = Vec::new();
        if let Node::All(parts) = node
            && let Some(Node::Choice { cases, plain, .. }) = parts.last()
        {
            known.extend(cases.iter().filter(|c| c.in_force(schema)).map(|c| (c.id, c.node)));
            known.extend(plain.iter().map(|&id| (id, Node::Plain)));
            known.sort_by_key(|&(id, _)| id);
        }
        (node, known)
    }

    /// Layouts and lists of identifiers change at the game's steps, and at no other.
    #[test]
    fn layouts_change_at_the_steps_of_the_game() {
        let changes: &[(Kind, &[i32])] = &[
            (Kind::Level, &[]),
            (Kind::Player, &[1350, 10220]),
            (Kind::Chunk, &[14511]),
            (Kind::EntityChunk, &[]),
            (Kind::Hotbar, &[]),
            (Kind::Structure, &[]),
            (Kind::Stats, &[14516]),
            (Kind::Advancements, &[]),
            (Kind::SavedData(SavedData::MapData), &[]),
            (Kind::SavedData(SavedData::Scoreboard), &[]),
            (Kind::EntityTree, &[1350]),
            (Kind::Entity, &[1070, 1430, 5010, 7000, 7010, 7020, 7030, 7050, 14513]),
            (Kind::EntityEquipment, &[1000]),
            (Kind::BlockEntity, &[7040, 8080, 11250, 14510, 14512, 14515]),
            (Kind::ItemStack, &[1020]),
            (Kind::DataComponents, &[]),
            (Kind::VillagerTrade, &[]),
            (Kind::Particle, &[]),
            (Kind::TextComponent, &[]),
            (Kind::UntaggedSpawner, &[1060]),
            (Kind::Objective, &[14516]),
            (Kind::Team, &[]),
            (Kind::WorldGenSettings, &[]),
            (Kind::BlockName, &[14514]),
            (Kind::ItemName, &[]),
            (Kind::EntityName, &[]),
        ];
        for &(kind, expected) in changes {
            let steps: Vec<i32> = (991..14560).filter(|&key| layout(kind, key) != layout(kind, key - 1)).collect();
            assert_eq!(steps, expected, "{kind:?}");
        }
    }

    /// As many identifiers as the game knows at each step that changes them, none twice.
    #[test]
    fn identifiers_are_all_there() {
        let count = |kind: Kind, key: i32| {
            let (_, known) = layout(kind, key);
            assert!(known.is_sorted_by(|a, b| a.0 < b.0), "an identifier known twice at {key}: {known:?}");
            known.len()
        };
        let entities = [990, 1070, 1430, 5010, 7000, 7010, 7020, 7030, 7040, 7050, 14513, 14517];
        assert_eq!(entities.map(|key| count(Kind::Entity, key)), [67, 66, 65, 66, 67, 69, 71, 75, 75, 83, 83, 83]);
        let block_entities = [990, 7030, 7040, 8080, 11250, 14510, 14512, 14515, 14517];
        assert_eq!(block_entities.map(|key| count(Kind::BlockEntity, key)), [23, 23, 23, 24, 25, 26, 26, 24, 24]);
    }
}
