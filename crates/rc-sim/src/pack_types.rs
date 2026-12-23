//! Dimension types, biomes and timelines in force in an open world: the game's, or what the
//! world's data packs put in their place.

use std::sync::Arc;

use rc_data::{VersionData, WorldEntries};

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

/// Refuses the pack stack `jar` when a pack placed a file that is no JSON in a registry frozen at
/// the opening: the game does not open a world with one. Files of the reloadable registries
/// (recipes, loot…) and tags are only left out. A timeline placed by a pack has all the timelines
/// checked, those of the game with it.
pub(crate) fn check_files(jar: &Jar) -> Result<(), crate::Error> {
    let synced = SYNCED.iter().map(|name| name.strip_prefix("minecraft:").unwrap_or(name));
    let folders: Vec<&str> = synced.chain(OTHER_FROZEN).collect();
    let mut placed: Vec<&String> = jar.origins.keys().collect();
    placed.sort_unstable();
    for key in placed {
        let path = key.strip_prefix("data/").and_then(|k| k.split_once('/')).map_or("", |(_, path)| path);
        let frozen = |folder: &&str| path.strip_prefix(*folder).is_some_and(|rest| rest.starts_with('/'));
        let Some(bytes) = jar.files.get(key).filter(|_| path.ends_with(".json") && folders.iter().any(frozen)) else {
            continue;
        };
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string());
        if let Err(e) = text.and_then(rc_worldgen::json::parse) {
            return Err(crate::Error::Refused(format!("{key}: {e}")));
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

/// The registries the look of a world comes from, as the pack stack gives them: contents only for
/// the entries another pack than the game's base pack placed.
fn stacked_entries(regs: &Registries) -> WorldEntries {
    let entries = |name: &str| {
        let Some(i) = regs.synced.iter().position(|(n, _)| n == name) else { return Vec::new() };
        let sources = regs.contents.sources[i].iter();
        let contents = sources.map(|s| match (s.known_pack, s.file.as_deref()) {
            (Some(0), _) | (_, None) => None,
            // Unreadable files were refused before (`check_files`).
            (_, Some(file)) => Some(serde_json::from_slice(file).unwrap_or_default()),
        });
        regs.synced[i].1.iter().cloned().zip(contents).collect()
    };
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

/// Keeps the types in force in `regs` and returns the version data that carry them: the game's
/// own (`data` itself) unless a pack placed one. An invalid timeline, or the name of a clock no
/// pack declares, refuses the world.
pub(crate) fn in_force(data: Arc<VersionData>, regs: &mut Registries) -> Result<Arc<VersionData>, crate::Error> {
    let entries = stacked_entries(regs);
    let types = entries.resolve(&data).map_err(|e| crate::Error::Refused(e.to_string()))?;
    regs.types = Arc::new(types);
    let placed = |list: &rc_data::Entries| list.iter().any(|(_, contents)| contents.is_some());
    if ![&entries.dimension_types, &entries.biomes, &entries.timelines].into_iter().any(placed) {
        return Ok(data);
    }
    let mut data = VersionData::clone(&data);
    data.dimension_types.clone_from(&regs.types.dimension_types);
    data.biomes.clone_from(&regs.types.biomes);
    data.timelines.clone_from(&regs.types.timelines);
    Ok(Arc::new(data))
}
