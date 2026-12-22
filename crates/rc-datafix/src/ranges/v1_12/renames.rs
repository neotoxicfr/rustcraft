//! Renames and texts, 1470 to 1515.
//!
//! The game's rules of 1470 and 1481 only make identifiers known: they are in the map. Those of
//! 1488 are in [`super::entities`], 1493 moves files and is no rule on data.
//!
//! The game also renames the blocks of states written as texts: none is saved before 1909.

use crate::ranges::v1_13::rest::plain_text_to_component;
use crate::ranges::v1_16::rest::{rename_statistic_criterion, rename_statistics};
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(1474, 0, Kind::Entity, colorless_shulker),
    rule(1474, 0, Kind::BlockName, |name, _| rename_id(name, SHULKER_BOX)).nth(1),
    rule(1474, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", SHULKER_BOX)).nth(1),
    rule(1474, 0, Kind::ItemName, |name, _| rename_id(name, SHULKER_BOX)).nth(2),
    rule(1475, 0, Kind::BlockName, |name, _| rename_id(name, LIQUIDS)),
    rule(1475, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", LIQUIDS)),
    rule(1480, 0, Kind::BlockName, |name, _| rename_id(name, CORALS)),
    rule(1480, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", CORALS)),
    rule(1480, 0, Kind::ItemName, |name, _| rename_id(name, CORALS)).nth(1),
    rule(1483, 0, Kind::Entity, |entity, _| rename_id_in(entity, "id", PUFFERFISH)).layouts(&[Kind::Entity]),
    rule(1483, 0, Kind::EntityName, |name, _| rename_id(name, PUFFERFISH)),
    rule(1483, 0, Kind::ItemName, |name, _| rename_id(name, PUFFERFISH_EGG)).nth(1),
    rule(1484, 0, Kind::ItemName, |name, _| rename_id(name, SEAGRASS)),
    rule(1484, 0, Kind::BlockName, |name, _| rename_id(name, SEAGRASS)).nth(1),
    rule(1484, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", SEAGRASS)).nth(1),
    rule(1484, 0, Kind::Chunk, rename_heightmaps).nth(2),
    rule(1486, 0, Kind::Entity, |entity, _| rename_id_in(entity, "id", FISH)).layouts(&[Kind::Entity]),
    rule(1486, 0, Kind::EntityName, |name, _| rename_id(name, FISH)),
    rule(1486, 0, Kind::ItemName, |name, _| rename_id(name, FISH_EGGS)).nth(1),
    rule(1487, 0, Kind::ItemName, |name, _| rename_id(name, PRISMARINE_BRICKS)),
    rule(1487, 0, Kind::BlockName, |name, _| rename_id(name, PRISMARINE_BRICKS)).nth(1),
    rule(1487, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", PRISMARINE_BRICKS)).nth(1),
    rule(1490, 0, Kind::BlockName, |name, _| rename_id(name, MELON_BLOCK)),
    rule(1490, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", MELON_BLOCK)),
    rule(1490, 0, Kind::ItemName, |name, _| rename_id(name, MELON_ITEMS)).nth(1),
    rule(1492, 0, Kind::StructureFeature, rename_piece_templates),
    rule(1494, 0, Kind::ItemStack, name_enchantments),
    rule(1500, 0, Kind::BlockEntity, keep_placeholders_packed),
    fallible_rule(1501, 0, Kind::Advancements, |file, _| rename_keys(file, RECIPE_ADVANCEMENTS)),
    rule(1502, 0, Kind::Recipe, rename_recipe),
    rule(1510, 0, Kind::BlockName, |name, _| rename_id(name, BLOCKS_OF_1510)),
    rule(1510, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", BLOCKS_OF_1510)),
    rule(1510, 0, Kind::ItemName, |name, _| {
        rename_id(name, BLOCKS_OF_1510);
        rename_id(name, ITEMS_OF_1510);
    })
    .nth(1),
    rule(1510, 0, Kind::Recipe, |name, _| rename_id(name, BARK_RECIPES)).nth(2),
    rule(1510, 0, Kind::Entity, |entity, _| rename_id_in(entity, "id", ENTITIES_OF_1510))
        .nth(3)
        .layouts(&[Kind::Entity]),
    rule(1510, 0, Kind::EntityName, rename_mob).nth(3),
    rule(1510, 0, Kind::Stats, |file, _| rename_statistics(file, SWIMMING)).nth(4),
    rule(1510, 0, Kind::Objective, |objective, _| rename_statistic_criterion(objective, SWIMMING)).nth(4),
    rule(1514, 0, Kind::Objective, display_name_to_component),
    rule(1514, 0, Kind::Team, display_name_to_component).nth(1),
    rule(1514, 0, Kind::Objective, give_render_type).nth(2),
    rule(1515, 0, Kind::BlockName, |name, _| rename_id(name, CORAL_FANS)),
    rule(1515, 0, Kind::BlockState, |state, _| rename_id_in(state, "Name", CORAL_FANS)),
];

// ---- Blocks and items ----

/// 1474, of blocks and items: a shulker box without a color is no longer the purple one.
const SHULKER_BOX: Renames = &[("minecraft:purple_shulker_box", "minecraft:shulker_box")];

/// 1475, of blocks.
const LIQUIDS: Renames =
    &[("minecraft:flowing_water", "minecraft:water"), ("minecraft:flowing_lava", "minecraft:lava")];

/// 1480, of blocks and items: corals by their kind, no longer by their color.
const CORALS: Renames = &[
    ("minecraft:blue_coral", "minecraft:tube_coral_block"),
    ("minecraft:pink_coral", "minecraft:brain_coral_block"),
    ("minecraft:purple_coral", "minecraft:bubble_coral_block"),
    ("minecraft:red_coral", "minecraft:fire_coral_block"),
    ("minecraft:yellow_coral", "minecraft:horn_coral_block"),
    ("minecraft:blue_coral_plant", "minecraft:tube_coral"),
    ("minecraft:pink_coral_plant", "minecraft:brain_coral"),
    ("minecraft:purple_coral_plant", "minecraft:bubble_coral"),
    ("minecraft:red_coral_plant", "minecraft:fire_coral"),
    ("minecraft:yellow_coral_plant", "minecraft:horn_coral"),
    ("minecraft:blue_coral_fan", "minecraft:tube_coral_fan"),
    ("minecraft:pink_coral_fan", "minecraft:brain_coral_fan"),
    ("minecraft:purple_coral_fan", "minecraft:bubble_coral_fan"),
    ("minecraft:red_coral_fan", "minecraft:fire_coral_fan"),
    ("minecraft:yellow_coral_fan", "minecraft:horn_coral_fan"),
    ("minecraft:blue_dead_coral", "minecraft:dead_tube_coral"),
    ("minecraft:pink_dead_coral", "minecraft:dead_brain_coral"),
    ("minecraft:purple_dead_coral", "minecraft:dead_bubble_coral"),
    ("minecraft:red_dead_coral", "minecraft:dead_fire_coral"),
    ("minecraft:yellow_dead_coral", "minecraft:dead_horn_coral"),
];

/// 1484, of items and blocks.
const SEAGRASS: Renames =
    &[("minecraft:sea_grass", "minecraft:seagrass"), ("minecraft:tall_sea_grass", "minecraft:tall_seagrass")];

/// 1487, of items and blocks.
const PRISMARINE_BRICKS: Renames = &[
    ("minecraft:prismarine_bricks_slab", "minecraft:prismarine_brick_slab"),
    ("minecraft:prismarine_bricks_stairs", "minecraft:prismarine_brick_stairs"),
];

/// 1490, of blocks.
const MELON_BLOCK: Renames = &[("minecraft:melon_block", "minecraft:melon")];

/// 1490, of items: the block takes the name its slice had. A name is looked up once.
const MELON_ITEMS: Renames = &[
    ("minecraft:melon_block", "minecraft:melon"),
    ("minecraft:melon", "minecraft:melon_slice"),
    ("minecraft:speckled_melon", "minecraft:glistering_melon_slice"),
];

/// 1510, of blocks and items.
const BLOCKS_OF_1510: Renames = &[
    ("minecraft:portal", "minecraft:nether_portal"),
    ("minecraft:oak_bark", "minecraft:oak_wood"),
    ("minecraft:spruce_bark", "minecraft:spruce_wood"),
    ("minecraft:birch_bark", "minecraft:birch_wood"),
    ("minecraft:jungle_bark", "minecraft:jungle_wood"),
    ("minecraft:acacia_bark", "minecraft:acacia_wood"),
    ("minecraft:dark_oak_bark", "minecraft:dark_oak_wood"),
    ("minecraft:stripped_oak_bark", "minecraft:stripped_oak_wood"),
    ("minecraft:stripped_spruce_bark", "minecraft:stripped_spruce_wood"),
    ("minecraft:stripped_birch_bark", "minecraft:stripped_birch_wood"),
    ("minecraft:stripped_jungle_bark", "minecraft:stripped_jungle_wood"),
    ("minecraft:stripped_acacia_bark", "minecraft:stripped_acacia_wood"),
    ("minecraft:stripped_dark_oak_bark", "minecraft:stripped_dark_oak_wood"),
    ("minecraft:mob_spawner", "minecraft:spawner"),
];

/// 1510, of items only.
const ITEMS_OF_1510: Renames = &[
    ("minecraft:clownfish", "minecraft:tropical_fish"),
    ("minecraft:chorus_fruit_popped", "minecraft:popped_chorus_fruit"),
    ("minecraft:evocation_illager_spawn_egg", "minecraft:evoker_spawn_egg"),
    ("minecraft:vindication_illager_spawn_egg", "minecraft:vindicator_spawn_egg"),
];

/// 1515, of blocks: the items keep the old names.
const CORAL_FANS: Renames = &[
    ("minecraft:tube_coral_fan", "minecraft:tube_coral_wall_fan"),
    ("minecraft:brain_coral_fan", "minecraft:brain_coral_wall_fan"),
    ("minecraft:bubble_coral_fan", "minecraft:bubble_coral_wall_fan"),
    ("minecraft:fire_coral_fan", "minecraft:fire_coral_wall_fan"),
    ("minecraft:horn_coral_fan", "minecraft:horn_coral_wall_fan"),
];

/// 1494: enchantments by name, no longer by number.
fn name_enchantments(stack: &mut Nbt, _: &Step<'_>) {
    let Some(tag) = field_mut(stack, "tag") else { return };
    if name_enchantments_of(tag, "ench") {
        rename(tag, "ench", "Enchantments");
    }
    name_enchantments_of(tag, "StoredEnchantments");
}

/// Names the enchantments of the list `list` of `tag`; whether there is such a list.
fn name_enchantments_of(tag: &mut Nbt, list: &str) -> bool {
    if let Some(enchantments) = field_mut(tag, list) {
        array_to_list(enchantments);
    }
    let Some(enchantments) = list_mut(tag, list) else { return false };
    for enchantment in enchantments {
        let name = enchantment_name(int_or(enchantment, "id", 0));
        set(enchantment, "id", text(name));
    }
    true
}

fn enchantment_name(number: i32) -> &'static str {
    match number {
        0 => "minecraft:protection",
        1 => "minecraft:fire_protection",
        2 => "minecraft:feather_falling",
        3 => "minecraft:blast_protection",
        4 => "minecraft:projectile_protection",
        5 => "minecraft:respiration",
        6 => "minecraft:aqua_affinity",
        7 => "minecraft:thorns",
        8 => "minecraft:depth_strider",
        9 => "minecraft:frost_walker",
        10 => "minecraft:binding_curse",
        16 => "minecraft:sharpness",
        17 => "minecraft:smite",
        18 => "minecraft:bane_of_arthropods",
        19 => "minecraft:knockback",
        20 => "minecraft:fire_aspect",
        21 => "minecraft:looting",
        22 => "minecraft:sweeping",
        32 => "minecraft:efficiency",
        33 => "minecraft:silk_touch",
        34 => "minecraft:unbreaking",
        35 => "minecraft:fortune",
        48 => "minecraft:power",
        49 => "minecraft:punch",
        50 => "minecraft:flame",
        51 => "minecraft:infinity",
        61 => "minecraft:luck_of_the_sea",
        62 => "minecraft:lure",
        65 => "minecraft:loyalty",
        66 => "minecraft:impaling",
        67 => "minecraft:riptide",
        68 => "minecraft:channeling",
        70 => "minecraft:mending",
        71 => "minecraft:vanishing_curse",
        _ => "null",
    }
}

// ---- Entities and block entities ----

/// 1474: a shulker of the color it had by default, purple, has none.
fn colorless_shulker(entity: &mut Nbt, _: &Step<'_>) {
    if text_or(entity, "id", "") == "minecraft:shulker" && int_or(entity, "Color", 0) == 10 {
        set(entity, "Color", Nbt::Byte(16));
    }
}

/// 1483: the entity, then the item that spawns it.
const PUFFERFISH: Renames = &[("minecraft:puffer_fish", "minecraft:pufferfish")];
const PUFFERFISH_EGG: Renames = &[("minecraft:puffer_fish_spawn_egg", "minecraft:pufferfish_spawn_egg")];

/// 1486: the entities, then the items that spawn them.
const FISH: Renames = &[("minecraft:salmon_mob", "minecraft:salmon"), ("minecraft:cod_mob", "minecraft:cod")];
const FISH_EGGS: Renames = &[
    ("minecraft:salmon_mob_spawn_egg", "minecraft:salmon_spawn_egg"),
    ("minecraft:cod_mob_spawn_egg", "minecraft:cod_spawn_egg"),
];

/// 1510, also of entity names in statistics and advancements ([`rename_mob`]).
const ENTITIES_OF_1510: Renames = &[
    ("minecraft:commandblock_minecart", "minecraft:command_block_minecart"),
    ("minecraft:ender_crystal", "minecraft:end_crystal"),
    ("minecraft:snowman", "minecraft:snow_golem"),
    ("minecraft:evocation_illager", "minecraft:evoker"),
    ("minecraft:evocation_fangs", "minecraft:evoker_fangs"),
    ("minecraft:illusion_illager", "minecraft:illusioner"),
    ("minecraft:vindication_illager", "minecraft:vindicator"),
    ("minecraft:villager_golem", "minecraft:iron_golem"),
    ("minecraft:xp_orb", "minecraft:experience_orb"),
    ("minecraft:xp_bottle", "minecraft:experience_bottle"),
    ("minecraft:eye_of_ender_signal", "minecraft:eye_of_ender"),
    ("minecraft:fireworks_rocket", "minecraft:firework_rocket"),
];

/// 1510, of statistics and advancements: the animals bred are named without `bred_` too.
fn rename_mob(name: &mut Nbt, _: &Step<'_>) {
    if let Nbt::String(name) = name
        && let Some(animal) = name.strip_prefix("minecraft:bred_")
    {
        *name = format!("minecraft:{animal}");
    }
    rename_id(name, ENTITIES_OF_1510);
}

/// 1500: a placeholder, whose block entity is made when its chunk loads, is marked as such.
fn keep_placeholders_packed(block_entity: &mut Nbt, _: &Step<'_>) {
    if text_or(block_entity, "id", "") == "DUMMY" {
        set(block_entity, "keepPacked", Nbt::Byte(1));
    }
}

// ---- Chunks and structures ----

/// 1484: the height maps, some of which become two.
const HEIGHTMAPS: &[(&str, &[&str])] = &[
    ("LIQUID", &["WORLD_SURFACE_WG"]),
    ("SOLID", &["OCEAN_FLOOR_WG", "OCEAN_FLOOR"]),
    ("LIGHT", &["LIGHT_BLOCKING"]),
    ("RAIN", &["MOTION_BLOCKING", "MOTION_BLOCKING_NO_LEAVES"]),
];

/// 1484: an old map replaces the ones it becomes.
fn rename_heightmaps(chunk: &mut Nbt, _: &Step<'_>) {
    let Some(maps) = field_mut(chunk, "Level").and_then(|level| field_mut(level, "Heightmaps")) else { return };
    for (old, new) in HEIGHTMAPS {
        if let Some(heights) = remove(maps, old) {
            new.iter().for_each(|name| set(maps, name, heights.clone()));
        }
    }
}

/// 1492: the templates of the pieces of some structures. The pieces always end up as a list.
fn rename_piece_templates(start: &mut Nbt, _: &Step<'_>) {
    let structure = text_or(start, "id", "").to_owned();
    if let Some(pieces) = field_mut(start, "Children") {
        array_to_list(pieces);
        if !matches!(pieces, Nbt::List(_)) {
            *pieces = Nbt::List(Vec::new());
        }
    }
    for piece in list_mut(start, "Children").into_iter().flatten() {
        if let Some(new) = piece_template(&structure, text_or(piece, "id", ""), text_or(piece, "Template", "")) {
            set(piece, "Template", text(new));
        }
    }
}

/// The new template of a piece, often the same; `None` for a piece the game does not look at. All
/// is compared as it is written.
fn piece_template(structure: &str, piece: &str, old: &str) -> Option<String> {
    let new = match (structure, piece) {
        ("EndCity", "ECP") => match old {
            "second_floor" | "third_floor" => Some(format!("{old}_1")),
            "third_floor_c" => Some("third_floor_2".to_owned()),
            _ => None,
        },
        ("Mansion", "WMP") => match old {
            "carpet_south" | "carpet_west" | "indoors_door" | "indoors_wall" => Some(format!("{old}_1")),
            _ => None,
        },
        ("Igloo", "Iglu") => match old.strip_prefix("minecraft:igloo/igloo_") {
            Some(part @ ("bottom" | "middle" | "top")) => Some(format!("minecraft:igloo/{part}")),
            _ => None,
        },
        ("Ocean_Ruin", "ORP") => underwater_ruin(old),
        _ => return None,
    };
    Some(new.unwrap_or_else(|| old.to_owned()))
}

/// The ruins there are: size, material, numbers.
const RUINS: &[(&str, &str, &[u8])] = &[
    ("", "brick", &[1, 2, 3, 4, 5, 6, 7, 8]),
    ("", "cracked", &[1, 2, 3, 4, 5, 6, 7, 8]),
    ("", "mossy", &[1, 2, 3, 4, 5, 6, 7, 8]),
    ("", "warm", &[1, 2, 3, 4, 5, 6, 7, 8]),
    ("big_", "brick", &[1, 2, 3, 8]),
    ("big_", "cracked", &[1, 2, 3, 8]),
    ("big_", "mossy", &[1, 2, 3, 8]),
    ("big_", "warm", &[4, 5, 6, 7]),
];

/// The new template of an ocean ruin: `ruin/ruin8_mossy` and `ruin/ruin_warm8` become
/// `underwater_ruin/mossy_8` and `underwater_ruin/warm_8`. Some big ones were `ruin/big_mossy_8`.
fn underwater_ruin(template: &str) -> Option<String> {
    let old = template.strip_prefix("minecraft:ruin/")?;
    for (size, material, numbers) in RUINS {
        for number in *numbers {
            let new = format!("{size}{material}_{number}");
            let first = match *material {
                "warm" => format!("{size}ruin_warm{number}"),
                _ => format!("{size}ruin{number}_{material}"),
            };
            if old == first || (*size == "big_" && old == new) {
                return Some(format!("minecraft:underwater_ruin/{new}"));
            }
        }
    }
    None
}

// ---- Recipes ----

/// The recipes renamed, by the folder of the advancement that gives them, as two tables.
macro_rules! recipes {
    ($($folder:literal: $($old:literal => $new:literal),+;)+) => {
        /// 1501: the advancements. Compared as they are written, unlike those of the later
        /// versions: one without its namespace stays.
        const RECIPE_ADVANCEMENTS: Renames = &[$($((
            concat!("minecraft:recipes/", $folder, "/", $old),
            concat!("minecraft:recipes/", $folder, "/", $new),
        ),)+)+];
        /// 1502: the recipes themselves, but for the one [`rename_recipe`] leaves out.
        const RECIPES: Renames = &[$($((concat!("minecraft:", $old), concat!("minecraft:", $new)),)+)+];
    };
}

recipes! {
    "brewing": "speckled_melon" => "glistering_melon_slice";
    "building_blocks":
        "black_stained_hardened_clay" => "black_terracotta",
        "blue_stained_hardened_clay" => "blue_terracotta",
        "brown_stained_hardened_clay" => "brown_terracotta",
        "cyan_stained_hardened_clay" => "cyan_terracotta",
        "gray_stained_hardened_clay" => "gray_terracotta",
        "green_stained_hardened_clay" => "green_terracotta",
        "light_blue_stained_hardened_clay" => "light_blue_terracotta",
        "light_gray_stained_hardened_clay" => "light_gray_terracotta",
        "lime_stained_hardened_clay" => "lime_terracotta",
        "magenta_stained_hardened_clay" => "magenta_terracotta",
        "orange_stained_hardened_clay" => "orange_terracotta",
        "pink_stained_hardened_clay" => "pink_terracotta",
        "purple_stained_hardened_clay" => "purple_terracotta",
        "red_stained_hardened_clay" => "red_terracotta",
        "white_stained_hardened_clay" => "white_terracotta",
        "yellow_stained_hardened_clay" => "yellow_terracotta",
        "acacia_wooden_slab" => "acacia_slab",
        "birch_wooden_slab" => "birch_slab",
        "dark_oak_wooden_slab" => "dark_oak_slab",
        "jungle_wooden_slab" => "jungle_slab",
        "oak_wooden_slab" => "oak_slab",
        "spruce_wooden_slab" => "spruce_slab",
        "brick_block" => "bricks",
        "chiseled_stonebrick" => "chiseled_stone_bricks",
        "end_bricks" => "end_stone_bricks",
        "lit_pumpkin" => "jack_o_lantern",
        "magma" => "magma_block",
        "melon_block" => "melon",
        "mossy_stonebrick" => "mossy_stone_bricks",
        "nether_brick" => "nether_bricks",
        "pillar_quartz_block" => "quartz_pillar",
        "red_nether_brick" => "red_nether_bricks",
        "snow" => "snow_block",
        "smooth_red_sandstone" => "cut_red_sandstone",
        "smooth_sandstone" => "cut_sandstone",
        "stonebrick" => "stone_bricks",
        "stone_stairs" => "cobblestone_stairs",
        "string_to_wool" => "white_wool_from_string";
    "decorations":
        "fence" => "oak_fence",
        "purple_shulker_box" => "shulker_box",
        "slime" => "slime_block",
        "snow_layer" => "snow";
    "misc":
        "bone_meal_from_block" => "bone_meal_from_bone_block",
        "bone_meal_from_bone" => "bone_meal",
        "gold_ingot_from_block" => "gold_ingot_from_gold_block",
        "iron_ingot_from_block" => "iron_ingot_from_iron_block";
    "redstone":
        "fence_gate" => "oak_fence_gate",
        "noteblock" => "note_block",
        "trapdoor" => "oak_trapdoor",
        "wooden_button" => "oak_button",
        "wooden_door" => "oak_door",
        "wooden_pressure_plate" => "oak_pressure_plate";
    "transportation":
        "boat" => "oak_boat",
        "golden_rail" => "powered_rail";
}

/// 1502: a recipe of the player's book. The game forgets the one of the nether bricks, whose
/// advancement it renames.
fn rename_recipe(name: &mut Nbt, _: &Step<'_>) {
    if name.as_str() != Some("minecraft:nether_brick") {
        rename_id(name, RECIPES);
    }
}

/// 1510.
const BARK_RECIPES: Renames = &[
    ("minecraft:acacia_bark", "minecraft:acacia_wood"),
    ("minecraft:birch_bark", "minecraft:birch_wood"),
    ("minecraft:dark_oak_bark", "minecraft:dark_oak_wood"),
    ("minecraft:jungle_bark", "minecraft:jungle_wood"),
    ("minecraft:oak_bark", "minecraft:oak_wood"),
    ("minecraft:spruce_bark", "minecraft:spruce_wood"),
];

// ---- Statistics and scoreboard ----

/// 1510: the distances swum and dived are now said to be walked on and under water.
const SWIMMING: Renames = &[
    ("minecraft:swim_one_cm", "minecraft:walk_on_water_one_cm"),
    ("minecraft:dive_one_cm", "minecraft:walk_under_water_one_cm"),
];

/// 1514: the name shown of an objective or a team is a text component.
fn display_name_to_component(shown: &mut Nbt, _: &Step<'_>) {
    if let Some(name) = field_mut(shown, "DisplayName") {
        plain_text_to_component(name);
    }
}

/// 1514: an objective says how its scores are drawn.
fn give_render_type(objective: &mut Nbt, _: &Step<'_>) {
    if objective.get("RenderType").and_then(Nbt::as_str).is_some() {
        return;
    }
    let drawn_as = if text_or(objective, "CriteriaName", "") == "health" { "hearts" } else { "integer" };
    set(objective, "RenderType", text(drawn_as));
}
