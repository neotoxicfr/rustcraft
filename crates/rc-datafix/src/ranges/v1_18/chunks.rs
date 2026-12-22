//! Rules on chunks, structures and world generation: 2967, 2970, 3077, 3108, 3450, 3451, 3459.

use crate::ranges::*;
use crate::walk::namespace_in_place;

pub(crate) const RULES: &[Rule] = &[
    fallible_rule(2967, 0, Kind::WorldGenSettings, one_level_of_structures),
    rule(2970, 0, Kind::Chunk, full_structure_names).whole(),
    rule(3077, 0, Kind::Chunk, drop_light_of_unlit_chunks),
    rule(3108, 0, Kind::Chunk, drop_blending_outside_the_overworld),
    rule(3450, 0, Kind::Chunk, rename_chunk_steps),
    rule(3451, 0, Kind::Chunk, drop_light),
    rule(3459, 0, Kind::Level, copy_dragon_fight),
];

// ---- World generation settings ----

/// 2967: the structures of every generator that lists its own lose one level. Dimensions that do
/// not read are changed too: the rule works on what is written.
fn one_level_of_structures(settings: &mut Nbt, step: &Step<'_>) -> Fixed {
    step.write_out(Kind::WorldGenSettings, settings, &["dimensions"])?;
    if let Some(Nbt::Compound(dimensions)) = field_mut(settings, "dimensions") {
        for (_, dimension) in dimensions.iter_mut() {
            let path = ["generator", "settings", "structures"];
            if let Some(structures) = path.into_iter().try_fold(dimension, field_mut) {
                merge_stronghold(structures);
            }
        }
        sort_like_the_game(dimensions, 16);
    }
    step.read_again(Kind::WorldGenSettings, settings, &["dimensions"])
}

/// `{stronghold: S, structures: {A, B}}` becomes `{A, B, minecraft:stronghold: S}`, each with the
/// `type` of its placement; what is no compound gets none.
fn merge_stronghold(structures: &mut Nbt) {
    let mut sets = remove(structures, "structures").unwrap_or_else(|| compound([]));
    if let Nbt::Compound(sets) = &mut sets {
        for (_, placement) in sets {
            set(placement, "type", text("minecraft:random_spread"));
        }
    }
    if let Some(mut stronghold) = remove(structures, "stronghold") {
        set(&mut stronghold, "type", text("minecraft:concentric_rings"));
        set(&mut sets, "minecraft:stronghold", stronghold);
    }
    *structures = sets;
}

// ---- Structures of a chunk ----

/// Names some biomes give a structure: each name, then its biomes (without `minecraft:`).
type NamesByBiome = &'static [(&'static str, &'static [&'static str])];

/// Old key of a structure in lower case, its new identifier, the ones it has in some biomes.
const STRUCTURES: &[(&str, &str, NamesByBiome)] = &[
    (
        "mineshaft",
        "minecraft:mineshaft",
        &[("minecraft:mineshaft_mesa", &["badlands", "eroded_badlands", "wooded_badlands"])],
    ),
    ("shipwreck", "minecraft:shipwreck", &[("minecraft:shipwreck_beached", &["beach", "snowy_beach"])]),
    (
        "ocean_ruin",
        "minecraft:ocean_ruin_cold",
        &[("minecraft:ocean_ruin_warm", &["warm_ocean", "lukewarm_ocean", "deep_lukewarm_ocean"])],
    ),
    (
        "village",
        "minecraft:village_plains",
        &[
            ("minecraft:village_desert", &["desert"]),
            ("minecraft:village_savanna", &["savanna"]),
            ("minecraft:village_snowy", &["snowy_plains"]),
            ("minecraft:village_taiga", &["taiga"]),
        ],
    ),
    (
        "ruined_portal",
        "minecraft:ruined_portal",
        &[
            ("minecraft:ruined_portal_desert", &["desert"]),
            (
                "minecraft:ruined_portal_mountain",
                &[
                    "badlands",
                    "eroded_badlands",
                    "wooded_badlands",
                    "windswept_hills",
                    "windswept_forest",
                    "windswept_gravelly_hills",
                    "savanna_plateau",
                    "windswept_savanna",
                    "stony_shore",
                    "meadow",
                    "frozen_peaks",
                    "jagged_peaks",
                    "stony_peaks",
                    "snowy_slopes",
                ],
            ),
            ("minecraft:ruined_portal_jungle", &["bamboo_jungle", "jungle", "sparse_jungle"]),
            (
                "minecraft:ruined_portal_ocean",
                &[
                    "deep_frozen_ocean",
                    "deep_cold_ocean",
                    "deep_ocean",
                    "deep_lukewarm_ocean",
                    "frozen_ocean",
                    "ocean",
                    "cold_ocean",
                    "lukewarm_ocean",
                    "warm_ocean",
                ],
            ),
        ],
    ),
    ("pillager_outpost", "minecraft:pillager_outpost", &[]),
    ("mansion", "minecraft:mansion", &[]),
    ("jungle_pyramid", "minecraft:jungle_pyramid", &[]),
    ("desert_pyramid", "minecraft:desert_pyramid", &[]),
    ("igloo", "minecraft:igloo", &[]),
    ("swamp_hut", "minecraft:swamp_hut", &[]),
    ("stronghold", "minecraft:stronghold", &[]),
    ("monument", "minecraft:monument", &[]),
    ("fortress", "minecraft:fortress", &[]),
    ("endcity", "minecraft:end_city", &[]),
    ("buried_treasure", "minecraft:buried_treasure", &[]),
    ("nether_fossil", "minecraft:nether_fossil", &[]),
    ("bastion_remnant", "minecraft:bastion_remnant", &[]),
];

/// 2970: structure starts and references take full identifiers, more precise ones by the biomes
/// of the chunk. What has no new name is lost, like starts without a usable `id` and empty lists
/// of references. Of two starts with the same new name (their old ones differ by case), the first
/// one stays; two lists of references are joined.
fn full_structure_names(chunk: &mut Nbt, _: &Step<'_>) {
    // Out of the chunk while its biomes are looked at.
    let Some(mut structures) = remove(chunk, "structures") else { return };
    if let Some(starts) = field_mut(&mut structures, "starts") {
        for (old_name, mut start) in take_entries(starts) {
            let id = start.get("id").and_then(Nbt::as_str);
            if id.is_none_or(|id| id == "INVALID") {
                continue;
            }
            if let Some(name) = structure_name(&old_name, chunk)
                && starts.get(name).is_none()
            {
                set(&mut start, "id", text(name));
                set(starts, name, start);
            }
        }
    }
    if let Some(references) = field_mut(&mut structures, "References") {
        for (old_name, list) in take_entries(references) {
            let chunks = longs(&list);
            if chunks.is_empty() {
                continue;
            }
            if let Some(name) = structure_name(&old_name, chunk) {
                let joined = references.get(name).map(|first| Nbt::LongArray([longs(first), chunks].concat()));
                set(references, name, joined.unwrap_or(list));
            }
        }
    }
    set(chunk, "structures", structures);
}

/// Empties a compound of its entries, given in the order the game walks them. Any other value
/// becomes an empty compound.
fn take_entries(value: &mut Nbt) -> Vec<(String, Nbt)> {
    let Nbt::Compound(mut entries) = std::mem::replace(value, compound([])) else { return Vec::new() };
    sort_like_the_game(&mut entries, 16);
    entries
}

/// A list or an array of numbers, as longs; nothing when it is anything else.
fn longs(value: &Nbt) -> Vec<i64> {
    let mut list = value.clone();
    array_to_list(&mut list);
    let Nbt::List(items) = list else { return Vec::new() };
    items.iter().map(as_i64).collect::<Option<Vec<i64>>>().unwrap_or_default()
}

/// The new name of a structure in `chunk`: of the names its biomes give, the one with the most
/// entries in the palettes of the sections, the first one met when several have as many.
fn structure_name(old: &str, chunk: &Nbt) -> Option<&'static str> {
    let old = old.to_lowercase();
    let &(_, name, by_biome) = STRUCTURES.iter().find(|(key, ..)| *key == old)?;
    let mut counts: Vec<(&'static str, u32)> = Vec::new();
    for section in elements(chunk.get("sections")) {
        for biome in elements(section.get("biomes").and_then(|biomes| biomes.get("palette"))) {
            let Some(biome) = biome.as_str().and_then(|biome| biome.strip_prefix("minecraft:")) else { continue };
            let Some(&(name, _)) = by_biome.iter().find(|(_, biomes)| biomes.contains(&biome)) else { continue };
            match counts.iter_mut().find(|(counted, _)| *counted == name) {
                Some((_, count)) => *count += 1,
                None => counts.push((name, 1)),
            }
        }
    }
    let most = counts.into_iter().reduce(|best, next| if next.1 > best.1 { next } else { best });
    Some(most.map_or(name, |(name, _)| name))
}

/// The elements of a list; none when there is none.
fn elements(list: Option<&Nbt>) -> &[Nbt] {
    if let Some(Nbt::List(items)) = list { items } else { &[] }
}

// ---- Light, blending, steps of a chunk ----

/// 3077: light saved in a chunk whose light is not finished is not kept.
fn drop_light_of_unlit_chunks(chunk: &mut Nbt, _: &Step<'_>) {
    if !bool_or(chunk, "isLightOn", false) {
        drop_light_of_sections(chunk);
    }
}

/// 3451, and 4537 again: no chunk keeps its light, it has to be computed again.
pub(crate) fn drop_light(chunk: &mut Nbt, _: &Step<'_>) {
    remove(chunk, "isLightOn");
    drop_light_of_sections(chunk);
}

/// Nothing happens when one of the sections is no compound: the list did not read.
fn drop_light_of_sections(chunk: &mut Nbt) {
    for section in list_mut(chunk, "sections").into_iter().flatten() {
        remove(section, "BlockLight");
        remove(section, "SkyLight");
    }
}

/// 3108: only the overworld blends old terrain with new.
fn drop_blending_outside_the_overworld(chunk: &mut Nbt, step: &Step<'_>) {
    if step.dimension != Some("minecraft:overworld") {
        remove(chunk, "blending_data");
    }
}

/// The two generation steps that go, and the ones that take their place.
const CHUNK_STEPS: Renames =
    &[("minecraft:liquid_carvers", "minecraft:carvers"), ("minecraft:heightmaps", "minecraft:spawn")];

/// 3450: the step a chunk has reached, and the one an old chunk had before it was made deeper.
fn rename_chunk_steps(chunk: &mut Nbt, _: &Step<'_>) {
    rename_chunk_step(chunk, "Status");
    if let Some(retrogen) = field_mut(chunk, "below_zero_retrogen") {
        rename_chunk_step(retrogen, "target_status");
    }
}

/// A step that is not renamed gets its namespace all the same.
fn rename_chunk_step(holder: &mut Nbt, name: &str) {
    if let Some(status) = field_mut(holder, name) {
        namespace_in_place(status);
        rename_id(status, CHUNK_STEPS);
    }
}

// ---- Level ----

/// 3459: the dragon fight, kept with the data of the End, is copied to the root of the level,
/// empty when there was none. One already there stays as it is.
fn copy_dragon_fight(level: &mut Nbt, _: &Step<'_>) {
    if level.get("DragonFight").is_some() {
        return;
    }
    let of_the_end = level.get("DimensionData").and_then(|data| data.get("1")).and_then(|end| end.get("DragonFight"));
    let mut fight = of_the_end.cloned().unwrap_or_else(|| compound([]));
    if let Some(portal) = field_mut(&mut fight, "ExitPortalLocation") {
        position_to_ints(portal);
    }
    set(level, "DragonFight", fight);
}

/// A block position `{X, Y, Z}` as an array of three ints; anything else stays as it is. The same
/// change is made at 3807.1 and 3813.
pub(crate) fn position_to_ints(position: &mut Nbt) {
    let axis = |name: &str| position.get(name).and_then(as_i32);
    if let (Some(x), Some(y), Some(z)) = (axis("X"), axis("Y"), axis("Z")) {
        *position = Nbt::IntArray(vec![x, y, z]);
    }
}
