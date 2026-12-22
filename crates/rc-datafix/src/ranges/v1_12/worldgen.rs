//! Rule 1506: a world type's options, a text, become the settings of its generator.

use crate::ranges::v1_21_2::json::Json;
use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[fallible_rule(1506, 0, Kind::Level, read_options).whole()];

/// 1506: the options of a flat or "buffet" world become the compound their text describes. Those
/// of the other types stay as they are.
fn read_options(level: &mut Nbt, _: &Step<'_>) -> Fixed {
    let name = text_or(level, "generatorName", "");
    let options = level.get("generatorOptions").and_then(Nbt::as_str);
    let read = if name.eq_ignore_ascii_case("flat") {
        Some(flat_options(options.unwrap_or_default()))
    } else if name.eq_ignore_ascii_case("buffet")
        && let Some(options) = options
    {
        match Json::parse(options).ok_or("generator options that are not JSON")? {
            // The game puts there something that is no data, and later takes it for nothing.
            Json::Null => None,
            json => Some(json.into_nbt().ok_or("generator options with a null or a number out of bounds")?),
        }
    } else {
        return Ok(());
    };
    match read {
        Some(read) => set(level, "generatorOptions", read),
        None => _ = remove(level, "generatorOptions"),
    }
    Ok(())
}

// ---- Flat worlds ----

/// The options of a flat world: its layers, the number of its biome and its structures, with `;`
/// between them. What follows is ignored.
fn flat_options(options: &str) -> Nbt {
    let options = if options.is_empty() { "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block" } else { options };
    let mut parts = options.split(';');
    let layers = flat_layers(parts.next().unwrap_or_default());
    let (biome, structures) = if layers.is_empty() {
        // The rest is not even read.
        (None, compound([]))
    } else {
        (parts.next().and_then(biome_of_number), flat_structures(parts.next().unwrap_or("village")))
    };
    compound([
        ("layers", Nbt::List(layers)),
        ("biome", text(format!("minecraft:{}", biome.unwrap_or("plains")))),
        ("structures", structures),
    ])
}

/// Layers of a flat world, `block` or `height*block`, with `,` between them; the last ones do not
/// count when they are empty. There is none at all when a height is not a number.
fn flat_layers(layers: &str) -> Vec<Nbt> {
    let kept = layers.trim_end_matches(',');
    if kept.is_empty() && !layers.is_empty() {
        return Vec::new();
    }
    let read = |layer: &str| {
        let (height, block) = layer.split_once('*').unwrap_or(("1", layer));
        Some(compound([("height", Nbt::Int(height.parse().ok()?)), ("block", text(block))]))
    };
    kept.split(',').map(read).collect::<Option<_>>().unwrap_or_default()
}

/// Structures of a flat world, `name` or `name(option=value option=value)`, with `,` between them.
/// Of two of the same name, the last one counts.
fn flat_structures(structures: &str) -> Nbt {
    let mut read = compound([]);
    for structure in structures.to_lowercase().split(',') {
        let (name, options) = structure.split_once('(').unwrap_or((structure, ""));
        if name.is_empty() {
            continue;
        }
        let mut values = compound([]);
        for option in options.strip_suffix(')').unwrap_or_default().split(' ') {
            if let Some((option, value)) = option.split_once('=') {
                set(&mut values, option, text(value));
            }
        }
        set(&mut read, name, values);
    }
    read
}

/// The biome of a number, written the usual way (`01` is none).
fn biome_of_number(number: &str) -> Option<&'static str> {
    BIOMES.iter().find(|(known, _)| *known == number).map(|&(_, name)| name)
}

/// The biomes a flat world could name, by number.
const BIOMES: &[(&str, &str)] = &[
    ("0", "ocean"),
    ("1", "plains"),
    ("2", "desert"),
    ("3", "mountains"),
    ("4", "forest"),
    ("5", "taiga"),
    ("6", "swamp"),
    ("7", "river"),
    ("8", "nether"),
    ("9", "the_end"),
    ("10", "frozen_ocean"),
    ("11", "frozen_river"),
    ("12", "snowy_tundra"),
    ("13", "snowy_mountains"),
    ("14", "mushroom_fields"),
    ("15", "mushroom_field_shore"),
    ("16", "beach"),
    ("17", "desert_hills"),
    ("18", "wooded_hills"),
    ("19", "taiga_hills"),
    ("20", "mountain_edge"),
    ("21", "jungle"),
    ("22", "jungle_hills"),
    ("23", "jungle_edge"),
    ("24", "deep_ocean"),
    ("25", "stone_shore"),
    ("26", "snowy_beach"),
    ("27", "birch_forest"),
    ("28", "birch_forest_hills"),
    ("29", "dark_forest"),
    ("30", "snowy_taiga"),
    ("31", "snowy_taiga_hills"),
    ("32", "giant_tree_taiga"),
    ("33", "giant_tree_taiga_hills"),
    ("34", "wooded_mountains"),
    ("35", "savanna"),
    ("36", "savanna_plateau"),
    ("37", "badlands"),
    ("38", "wooded_badlands_plateau"),
    ("39", "badlands_plateau"),
    ("40", "small_end_islands"),
    ("41", "end_midlands"),
    ("42", "end_highlands"),
    ("43", "end_barrens"),
    ("44", "warm_ocean"),
    ("45", "lukewarm_ocean"),
    ("46", "cold_ocean"),
    ("47", "deep_warm_ocean"),
    ("48", "deep_lukewarm_ocean"),
    ("49", "deep_cold_ocean"),
    ("50", "deep_frozen_ocean"),
    ("127", "the_void"),
    ("129", "sunflower_plains"),
    ("130", "desert_lakes"),
    ("131", "gravelly_mountains"),
    ("132", "flower_forest"),
    ("133", "taiga_mountains"),
    ("134", "swamp_hills"),
    ("140", "ice_spikes"),
    ("149", "modified_jungle"),
    ("151", "modified_jungle_edge"),
    ("155", "tall_birch_forest"),
    ("156", "tall_birch_hills"),
    ("157", "dark_forest_hills"),
    ("158", "snowy_taiga_mountains"),
    ("160", "giant_spruce_taiga"),
    ("161", "giant_spruce_taiga_hills"),
    ("162", "modified_gravelly_mountains"),
    ("163", "shattered_savanna"),
    ("164", "shattered_savanna_plateau"),
    ("165", "eroded_badlands"),
    ("166", "modified_wooded_badlands_plateau"),
    ("167", "modified_badlands_plateau"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::apply_with;
    use crate::tests::snbt::{nbt, sorted};
    use crate::{Context, Failure};

    /// What the rule leaves as options of a world of type `name`.
    fn read(name: &str, options: &str) -> Result<Option<Nbt>, Failure> {
        let mut level = compound([("generatorName", text(name)), ("generatorOptions", text(options))]);
        let done = apply_with(RULES, Kind::Level, &mut level, 1505, 1506, &Context::default(), true)?;
        assert!(done, "a level that does not read");
        Ok(remove(&mut level, "generatorOptions"))
    }

    /// Texts no player would write, with what the game's converter makes of them.
    #[test]
    fn odd_options_of_flat_worlds() {
        let cases = [
            (";", r#"[{height: 1, block: ""}]"#, "plains", "{village: {}}"),
            (";;;", r#"[{height: 1, block: ""}]"#, "plains", "{}"),
            ("a,,;8", r#"[{height: 1, block: "a"}]"#, "nether", "{village: {}}"),
            ("2147483648*a;4", "[]", "plains", "{}"),
            ("*a;1;village", "[]", "plains", "{}"),
            (
                "2147483647*a,-2147483648*b;4;,,a,,",
                r#"[{height: 2147483647, block: "a"}, {height: -2147483648, block: "b"}]"#,
                "forest",
                "{a: {}}",
            ),
            (
                "+2*a,-0*b;01;village(  )",
                r#"[{height: 2, block: "a"}, {height: 0, block: "b"}]"#,
                "plains",
                "{village: {}}",
            ),
            (
                "2*,2*a*b;167;a)(b=c),d(e=f)g,h(i=j))",
                r#"[{height: 2, block: ""}, {height: 2, block: "a*b"}]"#,
                "modified_badlands_plateau",
                r#"{"a)": {b: "c"}, d: {}, h: {i: "j)"}}"#,
            ),
        ];
        for (options, layers, biome, structures) in cases {
            let expected =
                nbt(&format!(r#"{{layers: {layers}, biome: "minecraft:{biome}", structures: {structures}}}"#));
            let ours = read("Flat", options).map(|options| options.as_ref().map(sorted));
            assert_eq!(ours, Ok(Some(sorted(&expected))), "{options}");
        }
    }

    /// The type of the world is compared ignoring case, not spaces; options that hold no value go
    /// away, those the game cannot read stop the conversion.
    #[test]
    fn odd_options_of_buffet_worlds() {
        for options in ["", " \n\t", "null", "/* nothing */ // more"] {
            assert_eq!(read("buffet", options), Ok(None), "{options}");
        }
        assert_eq!(read("BUFFET", "5"), Ok(Some(Nbt::Byte(5))));
        assert_eq!(read("buffet ", "{bad"), Ok(Some(text("{bad"))));
        for options in ["{bad", ",", "/* x", "[null]", "1e10000"] {
            assert!(read("buffet", options).is_err(), "{options}");
        }
    }
}
