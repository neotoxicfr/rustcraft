//! Dimension types, biomes and timelines in force in an open world: the game's, or what the
//! world's data packs put in their place.

use std::sync::Arc;

use rc_data::{VersionData, WorldEntries, WorldTypes};

use crate::registries::{Jar, Registries, SYNCED};

/// Folders of the registries the game freezes when a world opens, besides those it sends to the
/// clients ([`crate::registries::SYNCED`]).
const OTHER_FROZEN: [&str; 20] = [
    "dimension",
    "enchantment_provider",
    "trade_set",
    "trial_spawner",
    "villager_trade",
    "worldgen/carver",
    "worldgen/density_function",
    "worldgen/feature",
    "worldgen/flat_level_generator_preset",
    "worldgen/material_condition",
    "worldgen/material_rule",
    "worldgen/multi_noise_biome_source_parameter_list",
    "worldgen/noise",
    "worldgen/noise_settings",
    "worldgen/placed_feature",
    "worldgen/processor_list",
    "worldgen/structure",
    "worldgen/structure_set",
    "worldgen/template_pool",
    "worldgen/world_preset",
];

/// Fields naming a tag at the top of a registry's entries: folder of the entries, field, registry
/// of the tag. The timelines of the dimension types are left to [`WorldEntries::resolve`].
const NAMED_TAGS: [(&str, &str, &str); 11] = [
    ("dialog", "dialogs", "dialog"),
    ("dimension_type", "infiniburn", "block"),
    ("enchantment", "exclusive_set", "enchantment"),
    ("enchantment", "primary_items", "item"),
    ("enchantment", "supported_items", "item"),
    ("enchantment_provider", "enchantments", "enchantment"),
    ("sulfur_cube_archetype", "items", "item"),
    ("trade_set", "trades", "villager_trade"),
    ("villager_trade", "double_trade_price_enchantments", "enchantment"),
    ("worldgen/biome", "carvers", "worldgen/carver"),
    ("worldgen/structure", "biomes", "worldgen/biome"),
];

/// Folders of all the registries frozen at the opening.
fn frozen_folders() -> Vec<&'static str> {
    let synced = SYNCED.iter().map(|name| name.strip_prefix("minecraft:").unwrap_or(name));
    synced.chain(OTHER_FROZEN).collect()
}

/// Can a world open under the pack stack `jar`? All the checks of this module and of the world types, for the screens that
/// ask before anything is loaded.
pub(crate) fn check(jar: &Jar, data: &VersionData) -> Result<(), crate::Error> {
    check_files(jar)?;
    let regs = crate::registries::load_jar(jar, data);
    check_tags(jar, &regs)?;
    crate::world_presets::check(jar, data)?;
    block_sounds_of(&regs, data)?;
    types_of(&stacked_entries(&regs), data).map(|_| ())
}

/// Refuses the pack stack `jar` when a pack placed a file that is no JSON in a registry frozen at
/// the opening: the game does not open a world with one. Files of the reloadable registries
/// (recipes, loot…) and unreadable tag files are only left out. A timeline placed by a pack has all
/// the timelines checked, those of the game with it.
pub(crate) fn check_files(jar: &Jar) -> Result<(), crate::Error> {
    let folders = frozen_folders();
    let mut placed: Vec<&String> = jar.origins.keys().collect();
    placed.sort_unstable();
    for key in placed {
        let path = key.strip_prefix("data/").and_then(|k| k.split_once('/')).map_or("", |(_, path)| path);
        let frozen = |folder: &&str| path.strip_prefix(*folder).is_some_and(|rest| rest.starts_with('/'));
        let Some(bytes) = jar.files.get(key).filter(|_| path.ends_with(".json") && folders.iter().any(frozen)) else {
            continue;
        };
        if !rc_data::pack_format::is_json(bytes) {
            return Err(crate::Error::Refused(format!("{key}: not JSON")));
        }
    }
    let timelines = jar.resources_in("timeline");
    if timelines.iter().any(|(_, key, _)| jar.origins.contains_key(*key)) {
        let read = |(name, _, file): (String, &str, &Arc<[u8]>)| (name, serde_json::from_slice(file).unwrap_or_default());
        let timelines: Vec<_> = timelines.into_iter().map(read).collect();
        rc_data::check_world_timelines(&timelines).map_err(|e| crate::Error::Refused(e.to_string()))?;
    }
    Ok(())
}

/// Refuses the pack stack `jar` on a tag the registries frozen at the opening cannot do without, as
/// the game does: a tag of theirs requires an entry nothing declares, or one of their entries names
/// a tag that does not exist (left out, for instance, because it asks for a missing tag). A reload
/// finds the registries frozen already: it only leaves such a tag out ([`crate::packs::resolve_tags`]).
pub(crate) fn check_tags(jar: &Jar, regs: &Registries) -> Result<(), crate::Error> {
    let refused = |key: &str, missing: &str| Err(crate::Error::Refused(format!("{key}: {missing} does not exist")));
    let read = |file: &[u8]| serde_json::from_slice::<serde_json::Value>(file).unwrap_or_default();
    let folders = frozen_folders();
    for (key, file) in &jar.files {
        let path = key.strip_prefix("data/").and_then(|k| k.split_once('/')).map_or("", |(_, path)| path);
        let Some(tag) = path.strip_prefix("tags/") else { continue };
        let of = |folder: &&&str| tag.strip_prefix(**folder).is_some_and(|rest| rest.starts_with('/'));
        let Some(folder) = folders.iter().find(of) else { continue };
        for id in crate::packs::required_elements(&read(file)) {
            let declared = id.split_once(':').map(|(ns, name)| format!("data/{ns}/{folder}/{name}.json"));
            if declared.is_none_or(|entry| !jar.files.contains_key(&entry)) {
                return refused(key, &id);
            }
        }
    }
    for (folder, field, registry) in NAMED_TAGS {
        let known = tags_of(jar, regs, registry);
        for (_, key, file) in jar.resources_in(folder) {
            let entry = read(file);
            let named = entry.get(field).and_then(serde_json::Value::as_str).and_then(|name| name.strip_prefix('#'));
            let Some(tag) = named.map(crate::packs::id_of) else { continue };
            if !known.contains(&tag) {
                return refused(key, &format!("#{tag}"));
            }
        }
    }
    Ok(())
}

/// Names of the tags of a registry, those of `regs` or, for a registry the clients are not sent,
/// those of the stack.
fn tags_of(jar: &Jar, regs: &Registries, registry: &str) -> std::collections::BTreeSet<String> {
    if let Some((_, tags)) = regs.tags.iter().find(|(name, _)| name.strip_prefix("minecraft:") == Some(registry)) {
        return tags.iter().map(|(name, _)| name.clone()).collect();
    }
    let raw = crate::packs::raw_tags(jar, registry);
    let raw = raw.iter().map(|(name, v)| (name.clone(), v.as_array().map_or(&[][..], Vec::as_slice))).collect();
    // The entries they require were found just before.
    crate::packs::resolve_tags(&raw, &|_| Some(())).into_keys().collect()
}

/// Registry `name` as the pack stack gives it: contents only for the entries another pack than the
/// game's base pack placed.
fn stacked_registry(regs: &Registries, name: &str) -> rc_data::Entries {
    let Some(i) = regs.synced.iter().position(|(n, _)| n == name) else { return Vec::new() };
    let sources = regs.contents.sources[i].iter();
    let contents = sources.map(|s| match (s.known_pack, s.file.as_deref()) {
        (Some(0), _) | (_, None) => None,
        // Unreadable files were refused before (`check_files`).
        (_, Some(file)) => Some(serde_json::from_slice(file).unwrap_or_default()),
    });
    regs.synced[i].1.iter().cloned().zip(contents).collect()
}

/// The registries the look of a world comes from, as the pack stack gives them.
fn stacked_entries(regs: &Registries) -> WorldEntries {
    let entries = |name: &str| stacked_registry(regs, name);
    WorldEntries {
        dimension_types: entries("minecraft:dimension_type"),
        biomes: entries("minecraft:worldgen/biome"),
        timelines: entries("minecraft:timeline"),
        timeline_tags: regs
            .tags
            .iter()
            .find(|(r, _)| r == "minecraft:timeline")
            .map(|(_, tags)| tags.clone())
            .unwrap_or_default(),
        clocks: regs.entries("minecraft:world_clock").to_vec(),
    }
}

/// The block sound sets as the pack stack gives them; one the game cannot read refuses the world.
fn block_sounds_of(regs: &Registries, data: &VersionData) -> Result<rc_data::Entries, crate::Error> {
    let sets = stacked_registry(regs, "minecraft:block_sound_set");
    rc_data::check_block_sounds(&sets, data).map_err(|e| crate::Error::Refused(e.to_string()))?;
    Ok(sets)
}

fn types_of(entries: &WorldEntries, data: &VersionData) -> Result<WorldTypes, crate::Error> {
    entries.resolve(data).map_err(|e| crate::Error::Refused(e.to_string()))
}

/// Keeps the types in force in `regs` and returns the version data that carry them, with the block
/// sound sets in force: the game's own (`data` itself) unless a pack changed one. An invalid
/// timeline or block sound set, or the name of a clock no pack declares, refuses the world.
pub(crate) fn in_force(data: Arc<VersionData>, regs: &mut Registries) -> Result<Arc<VersionData>, crate::Error> {
    let entries = stacked_entries(regs);
    regs.types = Arc::new(types_of(&entries, &data)?);
    let placed = |list: &rc_data::Entries| list.iter().any(|(_, contents)| contents.is_some());
    let sounds = rc_data::replaced_block_sounds(&data, &block_sounds_of(regs, &data)?);
    if sounds.is_none() && ![&entries.dimension_types, &entries.biomes, &entries.timelines].into_iter().any(placed) {
        return Ok(data);
    }
    let mut data = VersionData::clone(&data);
    if let Some(sounds) = sounds {
        data.sound_types = sounds;
    }
    data.dimension_types.clone_from(&regs.types.dimension_types);
    data.biomes.clone_from(&regs.types.biomes);
    data.timelines.clone_from(&regs.types.timelines);
    Ok(Arc::new(data))
}
