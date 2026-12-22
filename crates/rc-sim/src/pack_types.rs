//! Dimension types, biomes and timelines in force in an open world: the game's, or what the
//! world's data packs put in their place.

use std::sync::Arc;

use rc_data::{VersionData, WorldEntries};

use crate::registries::Registries;

/// The registries the look of a world comes from, as the pack stack gives them: contents only for
/// the entries another pack than the game's base pack placed.
fn stacked_entries(regs: &Registries) -> WorldEntries {
    let entries = |name: &str| {
        let Some(i) = regs.synced.iter().position(|(n, _)| n == name) else { return Vec::new() };
        let sources = regs.contents.sources[i].iter();
        let contents = sources.map(|s| match (s.known_pack, s.file.as_deref()) {
            (Some(0), _) | (_, None) => None,
            // An unreadable file reads as an empty one: a timeline is refused, the others keep
            // their default values.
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
    }
}

/// Keeps the types in force in `regs` and returns the version data that carry them: the game's
/// own (`data` itself) unless a pack placed one. An invalid timeline refuses the world.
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
