//! Rules on world generation settings and structures: 2693, 2701, 2707, 2825, 2832 (first rule),
//! 2833, 2852.

use crate::ranges::*;

pub(crate) const RULES: &[Rule] = &[
    rule(2693, 0, Kind::WorldGenSettings, |settings, _| mark_height(settings, false)),
    rule(2701, 0, Kind::StructureFeature, name_pool_features),
    rule(2707, 0, Kind::WorldGenSettings, |settings, _| mark_height(settings, true)).nth(1),
    rule(2825, 0, Kind::WorldGenSettings, |settings, _| mark_height(settings, false)),
    fallible_rule(2832, 0, Kind::WorldGenSettings, raise_overworld).layouts(&[Kind::WorldGenSettings]),
    fallible_rule(2833, 0, Kind::WorldGenSettings, refuse_types_in_full),
    fallible_rule(2852, 0, Kind::WorldGenSettings, refuse_types_in_full),
];

// ---- World generation settings ----

/// Whether the overworld has the height of 1.18 already. The game wrote it in the snapshots that
/// tried this height; 2832 takes it away.
const ALREADY_HIGH: &str = "has_increased_height_already";

/// 2693, 2707, 2825: settings that do not say whether the overworld is high get the value of the
/// versions before the rule. Those of 2825 and later stay without it, which 2832 tells apart.
fn mark_height(settings: &mut Nbt, high: bool) {
    if settings.get(ALREADY_HIGH).is_none() {
        set(settings, ALREADY_HIGH, Nbt::Byte(high.into()));
    }
}

/// 2832: the overworld starts 64 blocks lower and has the biomes of 1.18. All the dimensions are
/// read again, in another order than from the file: one that does not read makes others get lost,
/// be it the overworld.
fn raise_overworld(settings: &mut Nbt, step: &Step<'_>) -> Fixed {
    let unmarked = settings.get(ALREADY_HIGH).is_none();
    let already_high = bool_or(settings, ALREADY_HIGH, true);
    remove(settings, ALREADY_HIGH);
    step.write_out(Kind::WorldGenSettings, settings, &["dimensions"])?;
    let Some(dimensions) = field_mut(settings, "dimensions") else { return Ok(()) };
    if let Some(generator) = field_mut(dimensions, "minecraft:overworld").and_then(|d| field_mut(d, "generator")) {
        match text_or(generator, "type", "") {
            "minecraft:noise" => use_overworld_preset(generator, unmarked),
            "minecraft:flat" if !already_high => add_air_below(generator),
            _ => {}
        }
    }
    if let Nbt::Compound(entries) = dimensions {
        sort_like_the_game(entries, 1);
    }
    step.read_again(Kind::WorldGenSettings, settings, &["dimensions"])
}

/// The biome source of 1.17 and before becomes the overworld's preset, and so does the list of
/// biomes of the snapshots from 2825 on. Large biomes are now told by the generator's settings.
fn use_overworld_preset(generator: &mut Nbt, unmarked: bool) {
    let Some(source) = field_mut(generator, "biome_source") else { return };
    let replaced = match text_or(source, "type", "") {
        "minecraft:vanilla_layered" => true,
        "minecraft:multi_noise" => unmarked,
        _ => false,
    };
    if !replaced {
        return;
    }
    let large = bool_or(source, "large_biomes", false);
    *source = compound([("preset", text("minecraft:overworld")), ("type", text("minecraft:multi_noise"))]);
    if large && text_or(generator, "settings", "") == "minecraft:overworld" {
        set(generator, "settings", text("minecraft:large_biomes"));
    }
}

/// A flat world stays at its height: air fills the 64 new blocks under its first layer.
fn add_air_below(generator: &mut Nbt) {
    let Some(layers) = field_mut(generator, "settings").and_then(|s| field_mut(s, "layers")) else { return };
    let air = compound([("height", Nbt::Int(64)), ("block", text("minecraft:air"))]);
    array_to_list(layers);
    match layers {
        Nbt::List(layers) => layers.insert(0, air),
        other => *other = Nbt::List(vec![air]),
    }
}

/// 2833, 2852: a dimension whose type is written in full, not named, comes from a custom world of
/// 1.16, which no longer opens. The dimensions that did not read count too, unless one that did
/// takes their name.
fn refuse_types_in_full(settings: &mut Nbt, step: &Step<'_>) -> Fixed {
    // A copy: the game does not read the dimensions again here.
    let mut written = settings.clone();
    step.write_out(Kind::WorldGenSettings, &mut written, &["dimensions"])?;
    let Some(Nbt::Compound(dimensions)) = written.get("dimensions") else { return Ok(()) };
    let named = |dimension: &Nbt| dimension.get("type").and_then(Nbt::as_str).is_some();
    if dimensions.iter().all(|(_, dimension)| named(dimension)) {
        Ok(())
    } else {
        Err("a dimension type written in full")
    }
}

// ---- Structures ----

/// The structure pieces that hold an element of a pool.
const POOL_PIECES: &[&str] =
    &["minecraft:jigsaw", "minecraft:nvi", "minecraft:pcp", "minecraft:bastionremnant", "minecraft:runtime"];

/// 2701: the features placed by the pieces of a structure (a village's trees, hay piles...) were
/// written in full, they are now named. Nothing in a structure start is data of another kind:
/// reading it again, as the game does, would change nothing.
fn name_pool_features(start: &mut Nbt, _: &Step<'_>) {
    let Some(children) = field_mut(start, "Children") else { return };
    array_to_list(children);
    let Nbt::List(children) = children else { return };
    for piece in children {
        if POOL_PIECES.contains(&text_or(piece, "id", ""))
            && let Some(element) = field_mut(piece, "pool_element")
            && text_or(element, "element_type", "") == "minecraft:feature_pool_element"
            && let Some(feature) = field_mut(element, "feature")
            && let Some(name) = feature_name(feature)
        {
            *feature = text(name);
        }
    }
}

const SIMPLE: &str = "minecraft:simple_state_provider";
const ROTATED: &str = "minecraft:rotated_block_provider";
const WEIGHTED: &str = "minecraft:weighted_state_provider";

/// The name of a feature written in full; `None` when it is not one the game placed this way.
fn feature_name(feature: &Nbt) -> Option<&'static str> {
    let kind = match (text_or(feature, "type", ""), text_or(feature, "name", "")) {
        ("", "minecraft:normal_tree") => "minecraft:tree",
        ("", name) => name,
        (kind, _) => kind,
    };
    let provider = text_at(feature, &["config", "state_provider", "type"]);
    let state = if provider == WEIGHTED {
        match at(feature, &["config", "state_provider", "entries"]) {
            Some(Nbt::List(entries)) => entries.first().and_then(|first| first.get("data")),
            _ => None,
        }
    } else {
        at(feature, &["config", "state_provider", "state"])
    };
    let block = state.map_or("", |state| text_or(state, "Name", ""));
    Some(match (kind, provider, block) {
        ("minecraft:random_patch", SIMPLE, "minecraft:sweet_berry_bush") => "minecraft:patch_berry_bush",
        ("minecraft:random_patch", SIMPLE, "minecraft:cactus") => "minecraft:patch_cactus",
        ("minecraft:random_patch", WEIGHTED, "minecraft:grass" | "minecraft:fern") => "minecraft:patch_taiga_grass",
        ("minecraft:block_pile", SIMPLE | ROTATED, "minecraft:hay_block") => "minecraft:pile_hay",
        ("minecraft:block_pile", SIMPLE | ROTATED, "minecraft:melon") => "minecraft:pile_melon",
        ("minecraft:block_pile", SIMPLE | ROTATED, "minecraft:snow") => "minecraft:pile_snow",
        ("minecraft:block_pile", WEIGHTED, "minecraft:packed_ice" | "minecraft:blue_ice") => "minecraft:pile_ice",
        ("minecraft:block_pile", WEIGHTED, "minecraft:jack_o_lantern" | "minecraft:pumpkin") => {
            "minecraft:pile_pumpkin"
        }
        ("minecraft:flower", _, _) => "minecraft:flower_plain",
        ("minecraft:tree", _, _) => match text_at(feature, &["config", "foliage_placer", "type"]) {
            "minecraft:acacia_foliage_placer" => "minecraft:acacia",
            "minecraft:blob_foliage_placer"
                if text_at(feature, &["config", "leaves_provider", "state", "Name"]) == "minecraft:oak_leaves" =>
            {
                "minecraft:oak"
            }
            "minecraft:pine_foliage_placer" => "minecraft:pine",
            "minecraft:spruce_foliage_placer" => "minecraft:spruce",
            _ => return None,
        },
        _ => return None,
    })
}

/// The value at `path` in `value`: names of fields, from the outermost one.
fn at<'a>(value: &'a Nbt, path: &[&str]) -> Option<&'a Nbt> {
    path.iter().try_fold(value, |value, name| value.get(name))
}

/// The text at `path` in `value`, empty when there is none.
fn text_at<'a>(value: &'a Nbt, path: &[&str]) -> &'a str {
    at(value, path).and_then(Nbt::as_str).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use crate::chain::apply;
    use crate::tests::snbt::nbt;
    use crate::{Context, Kind};

    /// Two dimensions of the same name once completed, only the first one readable. The answers
    /// are the game's.
    #[test]
    fn a_dimension_that_does_not_read_counts_unless_replaced() {
        let opens = |name: &str| {
            let read = "{type: 'minecraft:overworld', generator: {type: 'minecraft:debug'}}";
            let unread = "{generator: {type: 'flat'}}";
            let mut settings = nbt(&format!("{{dimensions: {{{name}: {read}, 'minecraft:{name}': {unread}}}}}"));
            apply(Kind::WorldGenSettings, &mut settings, 2832, 2833, &Context::default()).is_ok()
        };
        assert!(opens("the_nether"), "the readable one takes the name");
        assert!(!opens("overworld"), "the readable one comes after the other, and is lost");
    }
}
