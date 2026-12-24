//! Identifiers added to an item stack's `tag` each time the stack is read, until 3818.4: the
//! block entity of its `BlockEntityTag` and the entity of its `EntityTag`, found from the item.
//!
//! The game's lists name items and block entities of much later versions, and miss some; both
//! are reproduced. An identifier the map of the step does not know leaves the tag unread.

use super::Schema;

type Families = [(&'static str, &'static [&'static str])];

/// The block entity a stack of `item` (with its namespace) holds.
pub(crate) fn block_entity_of_item(item: &str, schema: Schema) -> Option<String> {
    let item = item.strip_prefix("minecraft:")?;
    if !schema.at_least(704, 0) {
        return family_of(OLD_BLOCK_ENTITIES, item).map(str::to_owned);
    }
    let of_same_name = || BLOCK_ENTITIES_LIKE_THEIR_ITEM.iter().find(|&&id| id == item).copied();
    let coloured = || {
        ["banner", "shulker_box", "bed"].into_iter().find(|&id| {
            let colour = item.strip_suffix(id).and_then(|rest| rest.strip_suffix('_'));
            colour.is_some_and(|colour| COLOURS.contains(&colour))
        })
    };
    let id = family_of(BLOCK_ENTITIES, item).or_else(of_same_name).or_else(coloured)?;
    Some(format!("minecraft:{id}"))
}

/// The entity a stack of `item` (with its namespace) places or spawns.
pub(crate) fn entity_of_item(item: &str, schema: Schema) -> Option<String> {
    let item = item.strip_prefix("minecraft:")?;
    if !schema.at_least(705, 0) {
        return family_of(&[("ArmorStand", &["armor_stand"]), ("Painting", &["painting"])], item).map(str::to_owned);
    }
    let id = match item.strip_suffix("_spawn_egg") {
        Some(mob) if SPAWN_EGGS.contains(&mob) => mob,
        None if item == "boat" => "oak_boat",
        None if ENTITIES_LIKE_THEIR_ITEM.contains(&item) => item,
        _ => return None,
    };
    Some(format!("minecraft:{id}"))
}

fn family_of(families: &Families, item: &str) -> Option<&'static str> {
    families.iter().find(|(_, items)| items.contains(&item)).map(|&(id, _)| id)
}

/// Until 703.
const OLD_BLOCK_ENTITIES: &Families = &[
    ("Furnace", &["furnace", "lit_furnace"]),
    ("Chest", &["chest", "trapped_chest"]),
    ("EnderChest", &["ender_chest"]),
    ("RecordPlayer", &["jukebox"]),
    ("Trap", &["dispenser"]),
    ("Dropper", &["dropper"]),
    ("Sign", &["sign", "standing_sign", "wall_sign"]),
    ("MobSpawner", &["mob_spawner"]),
    ("Music", &["noteblock"]),
    ("Cauldron", &["brewing_stand"]),
    // Misspelt by the game: the real item finds nothing, here and in the later list.
    ("EnchantTable", &["enhanting_table"]),
    // Not the identifier of a command block at these steps (`Control`): such a tag never reads.
    ("CommandBlock", &["command_block", "repeating_command_block", "chain_command_block"]),
    ("Beacon", &["beacon"]),
    ("Skull", &["skull"]),
    ("DLDetector", &["daylight_detector", "daylight_detector_inverted"]),
    ("Hopper", &["hopper"]),
    ("Banner", &["banner", "wall_banner", "standing_banner", "shield"]),
    ("FlowerPot", &["flower_pot"]),
    ("Piston", &["piston_head"]),
    ("Comparator", &["unpowered_comparator", "powered_comparator"]),
    ("Structure", &["structure_block"]),
    ("Airportal", &["end_portal"]),
    ("EndGateway", &["end_gateway"]),
];

/// From 704, without the coloured items and the block entities named like their item.
const BLOCK_ENTITIES: &Families = &[
    ("furnace", &["furnace", "lit_furnace"]),
    ("chest", &["chest", "trapped_chest"]),
    (
        "sign",
        &[
            "sign",
            "standing_sign",
            "wall_sign",
            "oak_sign",
            "spruce_sign",
            "birch_sign",
            "jungle_sign",
            "acacia_sign",
            "dark_oak_sign",
            "crimson_sign",
            "warped_sign",
        ],
    ),
    ("mob_spawner", &["mob_spawner", "spawner"]),
    ("enchanting_table", &["enhanting_table"]),
    ("command_block", &["command_block", "repeating_command_block", "chain_command_block"]),
    (
        "skull",
        &[
            "skull",
            "skeleton_skull",
            "wither_skeleton_skull",
            "zombie_head",
            "player_head",
            "creeper_head",
            "dragon_head",
        ],
    ),
    ("daylight_detector", &["daylight_detector", "daylight_detector_inverted"]),
    ("banner", &["banner", "wall_banner", "standing_banner", "shield"]),
    ("shulker_box", &["shulker_box"]),
    ("bed", &["bed"]),
    ("piston", &["piston_head"]),
    ("comparator", &["unpowered_comparator", "powered_comparator"]),
    ("beehive", &["bee_nest", "beehive"]),
];

#[rustfmt::skip]
const BLOCK_ENTITIES_LIKE_THEIR_ITEM: &[&str] = &[
    "ender_chest", "jukebox", "dispenser", "dropper", "noteblock", "brewing_stand", "beacon", "hopper", "flower_pot",
    "structure_block", "end_portal", "end_gateway", "barrel", "conduit", "smoker", "blast_furnace", "lectern", "bell",
    "jigsaw", "campfire", "sculk_sensor", "decorated_pot", "crafter",
];

/// Of banners, shulker boxes and beds. Both names of light gray.
#[rustfmt::skip]
const COLOURS: &[&str] = &[
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "silver", "light_gray", "cyan",
    "purple", "blue", "brown", "green", "red", "black",
];

/// From 705.
#[rustfmt::skip]
const ENTITIES_LIKE_THEIR_ITEM: &[&str] = &[
    "armor_stand", "painting", "item_frame", "minecart", "chest_minecart", "furnace_minecart", "tnt_minecart",
    "hopper_minecart", "oak_boat", "oak_chest_boat", "spruce_boat", "spruce_chest_boat", "birch_boat",
    "birch_chest_boat", "jungle_boat", "jungle_chest_boat", "acacia_boat", "acacia_chest_boat", "cherry_boat",
    "cherry_chest_boat", "dark_oak_boat", "dark_oak_chest_boat", "mangrove_boat", "mangrove_chest_boat",
    "bamboo_raft", "bamboo_chest_raft",
];

/// From 705: the mobs whose spawn egg gives them.
#[rustfmt::skip]
const SPAWN_EGGS: &[&str] = &[
    "armadillo", "allay", "axolotl", "bat", "bee", "blaze", "bogged", "breeze", "cat", "camel", "cave_spider",
    "chicken", "cod", "cow", "creeper", "dolphin", "donkey", "drowned", "elder_guardian", "ender_dragon", "enderman",
    "endermite", "evoker", "fox", "frog", "ghast", "glow_squid", "goat", "guardian", "hoglin", "horse", "husk",
    "iron_golem", "llama", "magma_cube", "mooshroom", "mule", "ocelot", "panda", "parrot", "phantom", "pig", "piglin",
    "piglin_brute", "pillager", "polar_bear", "pufferfish", "rabbit", "ravager", "salmon", "sheep", "shulker",
    "silverfish", "skeleton", "skeleton_horse", "slime", "sniffer", "snow_golem", "spider", "squid", "stray",
    "strider", "tadpole", "trader_llama", "tropical_fish", "turtle", "vex", "villager", "vindicator",
    "wandering_trader", "warden", "witch", "wither", "wither_skeleton", "wolf", "zoglin", "zombie", "zombie_horse",
    "zombie_villager", "zombified_piglin",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The lists have the sizes of the game's.
    #[test]
    fn lists_are_whole() {
        let items = |families: &Families| families.iter().map(|(_, items)| items.len()).sum::<usize>();
        assert_eq!(items(OLD_BLOCK_ENTITIES), 34);
        assert_eq!(items(BLOCK_ENTITIES) + BLOCK_ENTITIES_LIKE_THEIR_ITEM.len() + 3 * COLOURS.len(), 115);
        assert_eq!(ENTITIES_LIKE_THEIR_ITEM.len() + 1 + SPAWN_EGGS.len(), 107);
    }

    #[test]
    fn names_follow_the_step() {
        let block_entity = |item: &str, version: i32| block_entity_of_item(item, Schema::of_version(version));
        let entity = |item: &str, version: i32| entity_of_item(item, Schema::of_version(version));
        assert_eq!(block_entity("minecraft:trapped_chest", 703).as_deref(), Some("Chest"));
        assert_eq!(block_entity("minecraft:trapped_chest", 704).as_deref(), Some("minecraft:chest"));
        assert_eq!(block_entity("minecraft:red_bed", 703), None);
        assert_eq!(block_entity("minecraft:red_bed", 1343).as_deref(), Some("minecraft:bed"));
        assert_eq!(block_entity("minecraft:light_gray_shulker_box", 3465).as_deref(), Some("minecraft:shulker_box"));
        assert_eq!(block_entity("minecraft:jukebox", 1343).as_deref(), Some("minecraft:jukebox"));
        for nothing in ["minecraft:enchanting_table", "minecraft:mangrove_sign", "minecraft:_bed", "chest", "a:chest"] {
            assert_eq!(block_entity(nothing, 3465), None, "{nothing}");
        }
        assert_eq!(entity("minecraft:painting", 704).as_deref(), Some("Painting"));
        assert_eq!(entity("minecraft:painting", 705).as_deref(), Some("minecraft:painting"));
        assert_eq!(entity("minecraft:cow_spawn_egg", 1451).as_deref(), Some("minecraft:cow"));
        assert_eq!(entity("minecraft:boat", 1451).as_deref(), Some("minecraft:oak_boat"));
        for nothing in ["minecraft:spawn_egg", "minecraft:command_block_minecart", "minecraft:nope_spawn_egg"] {
            assert_eq!(entity(nothing, 1451), None, "{nothing}");
        }
    }
}
