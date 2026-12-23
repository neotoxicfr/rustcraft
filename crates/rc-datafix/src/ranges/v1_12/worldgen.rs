//! Rule 1506: a world type's options, a text, become the settings of its generator.

use crate::ranges::v1_16::chunk_height::BIOME_NUMBERS;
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

/// The biome of a number, written the usual way (`01` is none), by its name of the time.
fn biome_of_number(number: &str) -> Option<&'static str> {
    // From 168 on, those of 1.14 and later.
    let &(_, name) = BIOME_NUMBERS.iter().find(|(known, _)| *known < 168 && known.to_string() == number)?;
    Some(if name == "nether_wastes" { "nether" } else { name })
}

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
