//! Rules on world generation settings: 2537, 2538, 2550 to 2553, 2558. The second rule of 2558 is on
//! the official client's options, which nothing imports.

use crate::SavedData;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(2537, 0, Kind::Player, |player, _| name_dimension(player, "Dimension")),
    rule(2537, 0, Kind::SavedData(SavedData::MapData), |file, _| {
        if let Some(map) = field_mut(file, "data") {
            name_dimension(map, "dimension");
        }
    }),
    rule(2538, 0, Kind::Level, gather_settings),
    rule(2550, 0, Kind::WorldGenSettings, build_settings),
    rule(2551, 0, Kind::WorldGenSettings, order_dimensions).layouts(&[Kind::WorldGenSettings]).whole(),
    rule(2552, 0, Kind::Biome, |biome, _| rename_id(biome, &[("minecraft:nether", "minecraft:nether_wastes")])),
    rule(2553, 0, Kind::Biome, |biome, _| rename_id(biome, BIOMES)),
    rule(2558, 0, Kind::WorldGenSettings, add_missing_dimensions),
];

/// 2537: the number of a dimension becomes its name, the overworld's for an unknown one.
fn name_dimension(holder: &mut Nbt, name: &str) {
    let Some(dimension) = field_mut(holder, name) else { return };
    if let Some(number) = as_i32(dimension) {
        *dimension = text(match number {
            -1 => "minecraft:the_nether",
            1 => "minecraft:the_end",
            _ => "minecraft:overworld",
        });
    }
}

/// 2538: the generator's settings, spread over the level, become one compound, always there. When
/// there is something else under its name, it stays, and they are lost.
fn gather_settings(level: &mut Nbt, _: &Step<'_>) {
    let mut settings = remove(level, "WorldGenSettings").unwrap_or_else(|| compound([]));
    for name in [
        "RandomSeed",
        "generatorName",
        "generatorOptions",
        "generatorVersion",
        "legacy_custom_options",
        "MapFeatures",
        "BonusChest",
    ] {
        if let Some(value) = remove(level, name) {
            set(&mut settings, name, value);
        }
    }
    set(level, "WorldGenSettings", settings);
}

// ---- Settings by dimension ----

/// 2550: the name and options of the world's generator become one generator per dimension. Nothing
/// else is kept.
fn build_settings(settings: &mut Nbt, _: &Step<'_>) {
    let seed = long_or(settings, "RandomSeed", 0);
    let name = text_or(settings, "generatorName", "").to_lowercase();
    let options = settings.get("generatorOptions");
    let overworld = match name.as_str() {
        "flat" => compound([("type", text("minecraft:flat")), ("settings", flat_settings(options))]),
        "debug_all_block_states" => compound([("type", text("minecraft:debug"))]),
        "buffet" => buffet_generator(seed, options),
        name => {
            let preset = if name == "amplified" { "minecraft:amplified" } else { "minecraft:overworld" };
            // The biomes of 1.1: the default ones as well until they had a version.
            let old = name == "default_1_1" || (name == "default" && int_or(settings, "generatorVersion", 0) == 0);
            noise_generator(seed, preset, layered_biomes(seed, name == "largebiomes", old))
        }
    };
    let custom = settings.get("legacy_custom_options").and_then(Nbt::as_str);
    let custom = custom.or_else(|| options.filter(|_| name == "customized").and_then(Nbt::as_str)).map(text);
    let flag = |name: &str, default: bool| Nbt::Byte(bool_or(settings, name, default).into());
    let mut built = compound([
        ("seed", Nbt::Long(seed)),
        ("generate_features", flag("MapFeatures", true)),
        ("bonus_chest", flag("BonusChest", false)),
        ("dimensions", usual_dimensions(seed, overworld)),
    ]);
    if let Some(custom) = custom {
        set(&mut built, "legacy_custom_options", custom);
    }
    *settings = built;
}

/// The three dimensions of a world, with the generator of the overworld.
fn usual_dimensions(seed: i64, overworld: Nbt) -> Nbt {
    let caves = text_or(&overworld, "settings", "") == "minecraft:caves";
    let overworld_type = if caves { "minecraft:overworld_caves" } else { "minecraft:overworld" };
    let nether_biomes = compound([
        ("type", text("minecraft:multi_noise")),
        ("seed", Nbt::Long(seed)),
        ("preset", text("minecraft:nether")),
    ]);
    let end_biomes = compound([("type", text("minecraft:the_end")), ("seed", Nbt::Long(seed))]);
    let dimension = |of_type: &str, generator: Nbt| compound([("type", text(of_type)), ("generator", generator)]);
    compound([
        ("minecraft:overworld", dimension(overworld_type, overworld)),
        (
            "minecraft:the_nether",
            dimension("minecraft:the_nether", noise_generator(seed, "minecraft:nether", nether_biomes)),
        ),
        ("minecraft:the_end", dimension("minecraft:the_end", noise_generator(seed, "minecraft:end", end_biomes))),
    ])
}

fn noise_generator(seed: i64, settings: &str, biome_source: Nbt) -> Nbt {
    compound([
        ("type", text("minecraft:noise")),
        ("biome_source", biome_source),
        ("seed", Nbt::Long(seed)),
        ("settings", text(settings)),
    ])
}

/// The biomes of the overworld until 1.17: `large` ones, or with the `old` first layer of 1.1.
fn layered_biomes(seed: i64, large: bool, old: bool) -> Nbt {
    let mut source = compound([
        ("type", text("minecraft:vanilla_layered")),
        ("seed", Nbt::Long(seed)),
        ("large_biomes", Nbt::Byte(large.into())),
    ]);
    if old {
        set(&mut source, "legacy_biome_init_layer", Nbt::Byte(1));
    }
    source
}

/// A "buffet" world: the overworld, caves or floating islands, with one biome (`minecraft:fixed`),
/// or another source of biomes, which stays as it is.
fn buffet_generator(seed: i64, options: Option<&Nbt>) -> Nbt {
    let option = |name: &str| options.and_then(|options| options.get(name));
    let settings = match option("chunk_generator").map_or("", |generator| text_or(generator, "type", "")) {
        "minecraft:caves" => "minecraft:caves",
        "minecraft:floating_islands" => "minecraft:floating_islands",
        _ => "minecraft:overworld",
    };
    let fixed = || compound([("type", text("minecraft:fixed"))]);
    let mut source = option("biome_source").cloned().unwrap_or_else(fixed);
    if text_or(&source, "type", "") == "minecraft:fixed" {
        let biomes = remove(&mut source, "options").and_then(|mut options| remove(&mut options, "biomes"));
        let first = match &biomes {
            Some(Nbt::List(biomes)) => biomes.first().and_then(Nbt::as_str),
            _ => None,
        };
        set(&mut source, "biome", text(first.unwrap_or("minecraft:ocean")));
    }
    noise_generator(seed, settings, source)
}

// ---- Flat worlds ----

fn flat_settings(options: Option<&Nbt>) -> Nbt {
    let layers = options.and_then(|options| options.get("layers")).cloned().unwrap_or_else(|| {
        let layer = |(height, block): (i32, &str)| compound([("height", Nbt::Int(height)), ("block", text(block))]);
        let usual = [(1, "minecraft:bedrock"), (2, "minecraft:dirt"), (1, "minecraft:grass_block")];
        Nbt::List(usual.map(layer).into())
    });
    let biome = options.map_or("minecraft:plains", |options| text_or(options, "biome", "minecraft:plains"));
    compound([("structures", flat_structures(options)), ("layers", layers), ("biome", text(biome))])
}

/// Structures a flat world can have: identifier, name in the old options, usual spacing,
/// separation and salt, smallest spacing.
const STRUCTURES: &[(&str, &str, i32, i32, i32, i32)] = &[
    ("minecraft:village", "village", 32, 8, 10387312, 9),
    ("minecraft:desert_pyramid", "biome_1", 32, 8, 14357617, 9),
    ("minecraft:igloo", "biome_1", 32, 8, 14357618, 9),
    ("minecraft:jungle_pyramid", "biome_1", 32, 8, 14357619, 9),
    ("minecraft:swamp_hut", "biome_1", 32, 8, 14357620, 9),
    ("minecraft:pillager_outpost", "biome_1", 32, 8, 165745296, 9),
    ("minecraft:monument", "oceanmonument", 32, 5, 10387313, 1),
    ("minecraft:endcity", "endcity", 20, 11, 10387313, 1),
    ("minecraft:mansion", "mansion", 80, 20, 10387319, 1),
];

/// The structures of a flat world: those with an option that counts, only villages and strongholds
/// in a world without options.
fn flat_structures(options: Option<&Nbt>) -> Nbt {
    let named = options.and_then(|options| options.get("structures"));
    let of = |structure: &str| named.and_then(|named| named.get(structure));
    let mut structures = compound([]);
    for &(id, name, spacing, separation, salt, least) in STRUCTURES {
        let option = |key: &str| of(name).and_then(|options| options.get(key));
        let spacing = match name {
            "oceanmonument" => of(name).and_then(|options| monument_spacing(options, spacing, separation, least)),
            "village" if options.is_none() => Some(spacing),
            _ => option("distance").map(|value| int_in_text(value, spacing, least)),
        };
        if let Some(spacing) = spacing {
            let placement =
                [("spacing", spacing), ("separation", separation), ("salt", salt)].map(|(k, v)| (k, Nbt::Int(v)));
            set(&mut structures, id, compound(placement));
        }
    }
    let mut result = compound([("structures", structures)]);
    let stronghold = of("stronghold");
    // Any option asks for them, even an unknown one.
    if options.is_none() || matches!(stronghold, Some(Nbt::Compound(options)) if !options.is_empty()) {
        let rings = [("distance", 32), ("spread", 3), ("count", 128)].map(|(name, usual)| {
            let value = stronghold.and_then(|options| options.get(name));
            (name, Nbt::Int(value.map_or(usual, |value| int_in_text(value, usual, 1))))
        });
        set(&mut result, "stronghold", compound(rings));
    }
    result
}

/// The spacing of monuments, which the game writes their separation over: of the two options, the
/// last one it walks decides.
fn monument_spacing(options: &Nbt, spacing: i32, separation: i32, least: i32) -> Option<i32> {
    let Nbt::Compound(options) = options else { return None };
    let mut options = options.clone();
    sort_like_the_game(&mut options, 16);
    options.iter().fold(None, |found, (key, value)| match key.as_str() {
        "spacing" => Some(int_in_text(value, found.unwrap_or(spacing), least)),
        "separation" => Some(int_in_text(value, separation, least)),
        _ => found,
    })
}

/// An int written as a text, `usual` when it is not one, raised to `least`.
fn int_in_text(value: &Nbt, usual: i32, least: i32) -> i32 {
    value.as_str().and_then(parse_int).unwrap_or(usual).max(least)
}

/// A text as the game reads an int: the decimal digits of every script are digits.
fn parse_int(text: &str) -> Option<i32> {
    let ascii = |c: char| {
        let digit = DIGIT_ZEROS.iter().map(|&zero| u32::from(c).wrapping_sub(zero)).find(|&digit| digit < 10);
        digit.and_then(|digit| char::from_digit(digit, 10)).unwrap_or(c)
    };
    text.chars().map(ascii).collect::<String>().parse().ok()
}

/// The digit zero of each script, which the nine others follow. To the game, a character of two
/// UTF-16 units is no digit: those are left out.
const DIGIT_ZEROS: [u32; 36] = [
    0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0DE6, 0x0E50,
    0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50,
    0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10,
];

// ---- Dimensions read one by one ----

/// 2551: the dimensions are read for the first time, each through its generator. They are in the
/// order of the file, or all of them read.
fn order_dimensions(settings: &mut Nbt, _: &Step<'_>) {
    if let Some(Nbt::Compound(dimensions)) = field_mut(settings, "dimensions") {
        sort_like_the_game(dimensions, 16);
    }
}

/// 2558: when no dimension reads, the three usual ones come beside those there are, or over the
/// ones of the same name. They are not read, unlike in the game: no rule changes a name they hold.
fn add_missing_dimensions(settings: &mut Nbt, _: &Step<'_>) {
    let seed = long_or(settings, "seed", 0);
    let Some(Nbt::Compound(dimensions)) = field_mut(settings, "dimensions") else { return };
    // The keys of those that did not read are the conversion's own.
    if dimensions.iter().any(|(key, _)| !key.starts_with('\u{1}')) {
        return;
    }
    let overworld = noise_generator(seed, "minecraft:overworld", layered_biomes(seed, false, false));
    if let Nbt::Compound(usual) = usual_dimensions(seed, overworld) {
        dimensions.extend(usual);
    }
}

// ---- Biomes ----

/// 2553: the names of 1.12 and before, which 1.13 had changed.
const BIOMES: Renames = &[
    ("minecraft:extreme_hills", "minecraft:mountains"),
    ("minecraft:swampland", "minecraft:swamp"),
    ("minecraft:hell", "minecraft:nether_wastes"),
    ("minecraft:sky", "minecraft:the_end"),
    ("minecraft:ice_flats", "minecraft:snowy_tundra"),
    ("minecraft:ice_mountains", "minecraft:snowy_mountains"),
    ("minecraft:mushroom_island", "minecraft:mushroom_fields"),
    ("minecraft:mushroom_island_shore", "minecraft:mushroom_field_shore"),
    ("minecraft:beaches", "minecraft:beach"),
    ("minecraft:forest_hills", "minecraft:wooded_hills"),
    ("minecraft:smaller_extreme_hills", "minecraft:mountain_edge"),
    ("minecraft:stone_beach", "minecraft:stone_shore"),
    ("minecraft:cold_beach", "minecraft:snowy_beach"),
    ("minecraft:roofed_forest", "minecraft:dark_forest"),
    ("minecraft:taiga_cold", "minecraft:snowy_taiga"),
    ("minecraft:taiga_cold_hills", "minecraft:snowy_taiga_hills"),
    ("minecraft:redwood_taiga", "minecraft:giant_tree_taiga"),
    ("minecraft:redwood_taiga_hills", "minecraft:giant_tree_taiga_hills"),
    ("minecraft:extreme_hills_with_trees", "minecraft:wooded_mountains"),
    ("minecraft:savanna_rock", "minecraft:savanna_plateau"),
    ("minecraft:mesa", "minecraft:badlands"),
    ("minecraft:mesa_rock", "minecraft:wooded_badlands_plateau"),
    ("minecraft:mesa_clear_rock", "minecraft:badlands_plateau"),
    ("minecraft:sky_island_low", "minecraft:small_end_islands"),
    ("minecraft:sky_island_medium", "minecraft:end_midlands"),
    ("minecraft:sky_island_high", "minecraft:end_highlands"),
    ("minecraft:sky_island_barren", "minecraft:end_barrens"),
    ("minecraft:void", "minecraft:the_void"),
    ("minecraft:mutated_plains", "minecraft:sunflower_plains"),
    ("minecraft:mutated_desert", "minecraft:desert_lakes"),
    ("minecraft:mutated_extreme_hills", "minecraft:gravelly_mountains"),
    ("minecraft:mutated_forest", "minecraft:flower_forest"),
    ("minecraft:mutated_taiga", "minecraft:taiga_mountains"),
    ("minecraft:mutated_swampland", "minecraft:swamp_hills"),
    ("minecraft:mutated_ice_flats", "minecraft:ice_spikes"),
    ("minecraft:mutated_jungle", "minecraft:modified_jungle"),
    ("minecraft:mutated_jungle_edge", "minecraft:modified_jungle_edge"),
    ("minecraft:mutated_birch_forest", "minecraft:tall_birch_forest"),
    ("minecraft:mutated_birch_forest_hills", "minecraft:tall_birch_hills"),
    ("minecraft:mutated_roofed_forest", "minecraft:dark_forest_hills"),
    ("minecraft:mutated_taiga_cold", "minecraft:snowy_taiga_mountains"),
    ("minecraft:mutated_redwood_taiga", "minecraft:giant_spruce_taiga"),
    ("minecraft:mutated_redwood_taiga_hills", "minecraft:giant_spruce_taiga_hills"),
    ("minecraft:mutated_extreme_hills_with_trees", "minecraft:modified_gravelly_mountains"),
    ("minecraft:mutated_savanna", "minecraft:shattered_savanna"),
    ("minecraft:mutated_savanna_rock", "minecraft:shattered_savanna_plateau"),
    ("minecraft:mutated_mesa", "minecraft:eroded_badlands"),
    ("minecraft:mutated_mesa_rock", "minecraft:modified_wooded_badlands_plateau"),
    ("minecraft:mutated_mesa_clear_rock", "minecraft:modified_badlands_plateau"),
    ("minecraft:warm_deep_ocean", "minecraft:deep_warm_ocean"),
    ("minecraft:lukewarm_deep_ocean", "minecraft:deep_lukewarm_ocean"),
    ("minecraft:cold_deep_ocean", "minecraft:deep_cold_ocean"),
    ("minecraft:frozen_deep_ocean", "minecraft:deep_frozen_ocean"),
];

#[cfg(test)]
mod tests {
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, FileKind, Outcome, convert};

    /// Values the reference cases leave out: the versions, the part to look at, and what the
    /// official converter makes of it.
    #[test]
    fn odd_settings_convert_like_the_games() {
        const FLAGS: &str = r#"{generatorName: "default", generatorVersion: 0.9d, MapFeatures: 0.5f, BonusChest: 256}"#;
        let cases = [
            // Those lost come after `mymod:void` in the game's tables, not in the file.
            (
                2550,
                2553,
                r#"{dimensions: {
                    "minecraft:the_end": {generator: {type: "minecraft:debug"}},
                    the_nether: {generator: {type: "minecraft:debug"}},
                    "mymod:void": {generator: {type: "mymod:void"}},
                    "minecraft:overworld": {generator: {type: "minecraft:flat", settings: {biome: "hell"}}},
                    "minecraft:the_nether": {generator: 5}}}"#,
                "dimensions",
                r#"{"minecraft:the_nether": {generator: {type: "minecraft:debug"}},
                    "minecraft:overworld": {generator: {type: "minecraft:flat",
                        settings: {biome: "minecraft:nether_wastes"}}},
                    "mymod:void": {generator: {type: "mymod:void"}}}"#,
            ),
            (
                2549,
                2550,
                r#"{generatorName: "flat", generatorOptions: {layers: [I; 1, 2], biome: "", structures: {
                    stronghold: [], endcity: {distance: "7", separation: "3", spacing: "4"},
                    oceanmonument: {distance: "9"}, "minecraft:village": {distance: "20"},
                    village: {distance: "09"}}}}"#,
                "dimensions/minecraft:overworld/generator/settings",
                r#"{layers: [I; 1, 2], biome: "", structures: {structures: {
                    "minecraft:village": {spacing: 9, separation: 8, salt: 10387312},
                    "minecraft:endcity": {spacing: 7, separation: 11, salt: 10387313}}}}"#,
            ),
            (
                2549,
                2550,
                r#"{generatorName: "buffet", generatorOptions: {chunk_generator: "minecraft:caves",
                    biome_source: {type: "minecraft:fixed", options: 5, biomes: ["a"]}}}"#,
                "dimensions/minecraft:overworld",
                r#"{type: "minecraft:overworld", generator: {type: "minecraft:noise", seed: 0L,
                    settings: "minecraft:overworld",
                    biome_source: {type: "minecraft:fixed", biomes: ["a"], biome: "minecraft:ocean"}}}"#,
            ),
            (2549, 2550, FLAGS, "generate_features", "1b"),
            (2549, 2550, FLAGS, "bonus_chest", "1b"),
            (
                2549,
                2550,
                FLAGS,
                "dimensions/minecraft:overworld/generator/biome_source",
                r#"{type: "minecraft:vanilla_layered", seed: 0L, large_biomes: 0b, legacy_biome_init_layer: 1b}"#,
            ),
        ];
        for (from, to, old, part, new) in cases {
            let mut settings = nbt(old);
            let outcome = convert(FileKind::WorldGenSettings, &mut settings, from, to, &Context::default());
            assert_eq!(outcome, Outcome::Upgraded(from), "{old}");
            let part = part.split('/').try_fold(&settings, |value, name| value.get(name));
            assert_eq!(part.map(sorted), Some(sorted(&nbt(new))), "{old}");
        }
    }
}
