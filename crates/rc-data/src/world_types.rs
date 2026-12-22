//! Dimension types, biomes and timelines in force in a world: the game's own, or what a server
//! or the world's data packs declare under the same names and besides them.

use serde_json::{Value, json};

use crate::prepare::{biome_from_json, dimension_type_from_json, timeline_from_json};
use crate::{AirParticle, AirParticles, Biome, DimensionType, EnvEntry, EnvOp, Error, Result, Timeline, VersionData};

/// What the look of a world is computed from. Dimension types and biomes are in the order of
/// their network identifier.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldTypes {
    pub dimension_types: Vec<DimensionType>,
    pub biomes: Vec<Biome>,
    pub timelines: Vec<Timeline>,
}

/// A registry as received: names in network order, contents absent for an entry of the game's
/// own pack (both sides know it).
pub type Entries = Vec<(String, Option<Value>)>;

/// The registries [`WorldTypes`] come from, as a server or the world's pack stack gives them.
#[derive(Debug, Clone, Default)]
pub struct WorldEntries {
    pub dimension_types: Entries,
    pub biomes: Entries,
    pub timelines: Entries,
    /// Tags of the timeline registry: name, then network identifiers.
    pub timeline_tags: Vec<(String, Vec<i32>)>,
}

impl VersionData {
    /// The types of a world without data packs.
    pub fn world_types(&self) -> WorldTypes {
        WorldTypes {
            dimension_types: self.dimension_types.iter().cloned().map(completed_type).collect(),
            biomes: self.biomes.iter().cloned().map(completed_biome).collect(),
            timelines: self.timelines.clone(),
        }
    }
}

/// A dimension type of the game with the three gameplay rules of the Nether: the caches written
/// before they were retained do not hold them.
fn completed_type(mut t: DimensionType) -> DimensionType {
    if t.name == "minecraft:the_nether" {
        for (attr, value) in
            [("gameplay/fast_lava", 1.0), ("gameplay/water_evaporates", 1.0), ("gameplay/piglins_zombify", 0.0)]
        {
            if !t.attributes.iter().any(|e| e.attr == attr) {
                t.attributes.push(EnvEntry { attr: attr.into(), op: EnvOp::Override, arg: [value, 0.0, 0.0, 0.0] });
            }
        }
    }
    t
}

/// A biome of the game with its ambient particles, which the data cache does not hold.
fn completed_biome(mut b: Biome) -> Biome {
    let own = match b.name.as_str() {
        "minecraft:soul_sand_valley" => Some(("minecraft:ash", 0.00625)),
        "minecraft:basalt_deltas" => Some(("minecraft:white_ash", 0.118_093_334)),
        "minecraft:crimson_forest" => Some(("minecraft:crimson_spore", 0.025)),
        "minecraft:warped_forest" => Some(("minecraft:warped_spore", 0.01428)),
        _ => None,
    };
    if let (None, Some((kind, probability))) = (&b.ambient_particles, own) {
        let list = vec![AirParticle { particle: json!({ "type": kind }), probability }];
        b.ambient_particles = Some(AirParticles { append: true, list });
    }
    b
}

/// Tag of the timelines a dimension type of the game applies.
fn own_timeline_tag(dimension_type: &str) -> Option<&'static str> {
    Some(match dimension_type {
        "minecraft:overworld" | "minecraft:overworld_caves" => "minecraft:in_overworld",
        "minecraft:the_nether" => "minecraft:in_nether",
        "minecraft:the_end" => "minecraft:in_end",
        _ => return None,
    })
}

impl WorldEntries {
    /// Names of the timelines of tag `tag` (`None`: no such tag received).
    fn tagged(&self, tag: &str) -> Option<Vec<String>> {
        let (_, ids) = self.timeline_tags.iter().find(|(n, _)| n == tag)?;
        Some(ids.iter().filter_map(|&i| Some(self.timelines.get(usize::try_from(i).ok()?)?.0.clone())).collect())
    }

    /// The types these registries describe, the entries without contents taken from the game's
    /// own (`base`). An unreadable timeline refuses the whole registry, like the game.
    pub fn resolve(&self, base: &VersionData) -> Result<WorldTypes> {
        let dimension_types = self
            .dimension_types
            .iter()
            .map(|(name, contents)| match contents {
                Some(v) => dimension_type_from_json(name, v, &mut |tag, out| out.extend(self.tagged(tag).unwrap_or_default())),
                None => {
                    let own = base.dimension_types.iter().find(|t| &t.name == name).cloned();
                    let mut own = completed_type(own.unwrap_or_else(|| DimensionType {
                        name: name.clone(),
                        min_y: -64,
                        height: 384,
                        skybox: 1,
                        has_skylight: true,
                        ..DimensionType::default()
                    }));
                    // A data pack may have added a timeline to the tag of the game's own type.
                    if let Some(timelines) = own_timeline_tag(name).and_then(|tag| self.tagged(tag)) {
                        own.timelines = timelines;
                    }
                    Ok(own)
                }
            })
            .collect::<Result<_>>()?;
        let biomes = self
            .biomes
            .iter()
            .map(|(name, contents)| match contents {
                Some(v) => biome_from_json(name, v),
                None => completed_biome(
                    base.biomes
                        .iter()
                        .find(|b| &b.name == name)
                        .cloned()
                        .unwrap_or_else(|| Biome { name: name.clone(), ..Biome::unknown() }),
                ),
            })
            .collect();
        Ok(WorldTypes { dimension_types, biomes, timelines: resolve_timelines(&self.timelines, base)? })
    }
}

/// The timelines of a registry: the received contents read, the others taken from `base`. What only
/// an open world refuses is left to [`check_world_timelines`].
pub fn resolve_timelines(entries: &Entries, base: &VersionData) -> Result<Vec<Timeline>> {
    let mut out = Vec::with_capacity(entries.len());
    for (name, contents) in entries {
        match contents {
            Some(v) => out.push(timeline_from_json(name, v)?),
            None => out.extend(base.timelines.iter().find(|t| &t.name == name).cloned()),
        }
    }
    Ok(out)
}

/// The rules on the timelines of an open world, the game's own included: each one is valid, and one
/// marker is not given two times of the same clock. That second rule is the world's alone: the
/// game enters a server whose timelines break it.
pub fn check_world_timelines(timelines: &[(String, Value)]) -> Result<()> {
    let mut markers: Vec<(String, String)> = Vec::new();
    for (name, v) in timelines {
        timeline_from_json(name, v)?;
        let clock = full_id(v["clock"].as_str().unwrap_or_default());
        for marker in v["time_markers"].as_object().into_iter().flat_map(|m| m.keys()) {
            let marker = (clock.clone(), full_id(marker));
            if markers.contains(&marker) {
                return Err(Error::Format(format!("{name}: {} was defined multiple times in {clock}", marker.1)));
            }
            markers.push(marker);
        }
    }
    Ok(())
}

/// Identifier with its namespace (`minecraft` when it has none).
pub(crate) fn full_id(id: &str) -> String {
    if id.contains(':') { id.to_owned() } else { format!("minecraft:{id}") }
}
