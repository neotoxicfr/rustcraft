//! World types, flat presets and biomes the creation screen offers: those of the game, or of the data
//! packs chosen on that screen. Also the check of the dimensions a world type gives (or already
//! chosen on the screen) against the elements of a pack stack.

use std::collections::BTreeMap;
use std::sync::Arc;

use rc_data::VersionData;
use rc_proto::nbt::Nbt;

use crate::packs::id_of;
use crate::registries::Jar;
use crate::{Error, nbtio};

const WORLD_PRESET: &str = "worldgen/world_preset";
const FLAT_PRESET: &str = "worldgen/flat_level_generator_preset";
/// Greatest sum of the heights of a flat world's layers.
const MAX_LAYERS_HEIGHT: i64 = 4064;

/// Visible flat world preset (`flat_level_generator_preset`, tag `visible`).
#[derive(Debug, Clone)]
pub struct FlatPreset {
    pub id: String,
    /// Displayed item (`minecraft:grass_block`).
    pub display: String,
    /// `settings` compound of the flat generator.
    pub settings: Nbt,
}

/// What the creation screens offer.
#[derive(Debug, Clone, Default)]
pub struct CreationData {
    pub biomes: Vec<String>,
    pub flat_presets: Vec<FlatPreset>,
    /// Every world type, with its dimensions.
    pub world_types: Vec<(String, Nbt)>,
    /// Types the button goes through (tag `normal`; empty or absent: all of them).
    pub normal_types: Vec<String>,
    /// Types it goes through with Alt held (tag `extended`; empty or absent: the normal ones).
    pub extended_types: Vec<String>,
}

impl CreationData {
    /// What the pack stack `jar` offers.
    pub(crate) fn of(jar: &Jar) -> CreationData {
        let world_types: Vec<(String, Nbt)> =
            elements(jar, WORLD_PRESET).into_iter().map(|(id, file)| (id, dimensions_of(&file))).collect();
        let types = |tag: &str| Some(tagged(jar, WORLD_PRESET, tag)).filter(|list| !list.is_empty());
        let normal_types =
            types("minecraft:normal").unwrap_or_else(|| world_types.iter().map(|(id, _)| id.clone()).collect());
        let flat: BTreeMap<String, Nbt> = elements(jar, FLAT_PRESET).into_iter().collect();
        let flat_presets = tagged(jar, FLAT_PRESET, "minecraft:visible").into_iter().filter_map(|id| {
            let preset = flat.get(&id)?;
            let display = id_of(preset.get("display").and_then(Nbt::as_str).unwrap_or("minecraft:stone"));
            Some(FlatPreset { display, settings: preset.get("settings")?.clone(), id })
        });
        CreationData {
            biomes: element_ids(jar, "worldgen/biome"),
            flat_presets: flat_presets.collect(),
            extended_types: types("minecraft:extended").unwrap_or_else(|| normal_types.clone()),
            normal_types,
            world_types,
        }
    }

    /// Dimensions of a world type.
    pub fn dimensions(&self, world_type: &str) -> Option<&Nbt> {
        self.world_types.iter().find(|(id, _)| id == world_type).map(|(_, dimensions)| dimensions)
    }
}

/// What the game itself offers (jar reading: to be done off the display thread).
pub fn creation_data(data: &VersionData) -> Result<CreationData, Error> {
    let jar = crate::registries::client_jar(data).ok_or_else(|| Error::Refused("game jar not found".into()))?;
    Ok(CreationData::of(&Jar::read(&jar)?))
}

/// Order of a registry read from files: by path, then by namespace.
fn registry_order(id: &str) -> (&str, &str) {
    id.split_once(':').map_or((id, ""), |(namespace, path)| (path, namespace))
}

fn element_ids(jar: &Jar, folder: &str) -> Vec<String> {
    let mut ids: Vec<String> = jar.resources_in(folder).into_iter().map(|(id, ..)| id).collect();
    ids.sort_by(|a, b| registry_order(a).cmp(&registry_order(b)));
    ids
}

fn elements(jar: &Jar, folder: &str) -> Vec<(String, Nbt)> {
    // An unreadable file refuses the stack elsewhere (`packs::check`).
    let read = |file: &[u8]| rc_worldgen::json::parse(&String::from_utf8_lossy(file)).ok();
    let mut all: Vec<(String, Nbt)> = jar
        .resources_in(folder)
        .into_iter()
        .filter_map(|(id, _, file)| Some((id, crate::newworld::json_to_nbt(&read(file)?))))
        .collect();
    all.sort_by(|(a, _), (b, _)| registry_order(a).cmp(&registry_order(b)));
    all
}

/// Elements of a tag, in its order; none when it does not exist.
fn tagged(jar: &Jar, folder: &str, tag: &str) -> Vec<String> {
    let raw = crate::packs::raw_tags(jar, folder);
    let raw = raw.iter().map(|(name, v)| (name.clone(), v.as_array().map_or(&[][..], Vec::as_slice))).collect();
    let known = element_ids(jar, folder);
    let exists = |id: &str| known.iter().find(|k| *k == id).cloned();
    crate::packs::resolve_tags(&raw, &exists).remove(tag).unwrap_or_default()
}

/// `dimensions` of a world type, their names in full.
pub(crate) fn dimensions_of(preset: &Nbt) -> Nbt {
    let Some(Nbt::Compound(dimensions)) = preset.get("dimensions") else { return Nbt::Compound(Vec::new()) };
    Nbt::Compound(
        dimensions
            .iter()
            .map(|(name, dimension)| (id_of(name), crate::dims::with_full_names(dimension.clone())))
            .collect(),
    )
}

/// Refuses a pack stack one of whose world types the game cannot read: it then loads none of the
/// packs, whether a world is created or opened.
pub(crate) fn check(jar: &Jar, data: &VersionData) -> Result<(), Error> {
    for (id, preset) in elements(jar, WORLD_PRESET) {
        check_dimensions(jar, data, &dimensions_of(&preset))
            .map_err(|why| Error::Refused(format!("world type {id}: {why}")))?;
    }
    Ok(())
}

/// Can `dimensions` be read under the pack stack `jar`? Like the game, they need an overworld, known
/// generators and biome sources, and every element they name; an element written in place is not
/// looked into.
pub(crate) fn check_dimensions(jar: &Jar, data: &VersionData, dimensions: &Nbt) -> Result<(), String> {
    let Some((Nbt::Compound(list), _)) = Some(dimensions).zip(dimensions.get("minecraft:overworld")) else {
        return Err("no overworld".into());
    };
    let stack = Stack { jar, data };
    for (name, dimension) in list {
        stack.check_dimension(dimension).map_err(|why| format!("dimension {name}: {why}"))?;
    }
    Ok(())
}

/// [`check_dimensions`] of the generation settings of a world about to open; the error is of the kind
/// [`crate::saved_data::world_gen_settings`] says.
pub(crate) fn check_settings(jar: &Jar, data: &VersionData, settings: &Nbt) -> Result<(), Error> {
    let Some(dimensions) = settings.get("dimensions") else { return Ok(()) };
    check_dimensions(jar, data, dimensions).map_err(|why| {
        let stack = Stack { jar, data };
        let kept = |d: &Nbt| stack.check_dimension(d).is_ok() || stack.read_in_part(d);
        if dimensions.get(crate::dims::OVERWORLD).is_some_and(kept) { Error::Format(why) } else { Error::Refused(why) }
    })
}

struct Stack<'a> {
    jar: &'a Jar,
    data: &'a VersionData,
}

impl Stack<'_> {
    /// `value` is the name of an element of `folder` (or an element written in place).
    fn element(&self, value: Option<&Nbt>, folder: &str) -> Result<(), String> {
        match value {
            Some(Nbt::Compound(_)) => Ok(()),
            Some(Nbt::String(name)) => {
                let id = id_of(name);
                let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", &id));
                let known = self.jar.files.contains_key(&format!("data/{namespace}/{folder}/{path}.json"));
                if known { Ok(()) } else { Err(format!("unknown {folder} {id}")) }
            }
            _ => Err(format!("no {folder}")),
        }
    }

    fn check_dimension(&self, dimension: &Nbt) -> Result<(), String> {
        self.element(dimension.get("type"), "dimension_type")?;
        let generator = dimension.get("generator").ok_or("no generator")?;
        match generator.get("type").and_then(Nbt::as_str).map(id_of).as_deref() {
            Some("minecraft:noise") => {
                self.element(generator.get("settings"), "worldgen/noise_settings")?;
                self.check_biome_source(generator.get("biome_source").ok_or("no biome source")?)
            }
            Some("minecraft:flat") => self.check_flat(generator.get("settings").ok_or("no flat settings")?),
            Some("minecraft:debug") => Ok(()),
            other => Err(format!("unknown generator {other:?}")),
        }
    }

    /// Does the game keep something of this dimension, which it cannot read whole? Of a list (layers,
    /// biomes) it keeps the entries it can read, and with them the dimension.
    fn read_in_part(&self, dimension: &Nbt) -> bool {
        let Some(generator) = dimension.get("generator") else { return false };
        let kind = |of: &Nbt| of.get("type").and_then(Nbt::as_str).map(id_of);
        let source = generator.get("biome_source");
        let kept = match kind(generator).as_deref() {
            Some("minecraft:flat") => {
                matches!(generator.get("settings").and_then(|s| s.get("layers")), Some(Nbt::List(_)))
            }
            Some("minecraft:noise") if self.element(generator.get("settings"), "worldgen/noise_settings").is_ok() => {
                match (source.and_then(kind).as_deref(), source.and_then(|s| s.get("biomes"))) {
                    (Some("minecraft:checkerboard"), Some(Nbt::List(_))) => true,
                    (Some("minecraft:multi_noise"), Some(Nbt::List(list))) => list
                        .iter()
                        .any(|entry| self.element(nbtio::unwrap_hetero(entry).get("biome"), "worldgen/biome").is_ok()),
                    _ => false,
                }
            }
            _ => false,
        };
        kept && self.element(dimension.get("type"), "dimension_type").is_ok()
    }

    fn check_biome_source(&self, source: &Nbt) -> Result<(), String> {
        let biome = |value: Option<&Nbt>| self.element(value, "worldgen/biome");
        match source.get("type").and_then(Nbt::as_str).map(id_of).as_deref() {
            Some("minecraft:fixed") => biome(source.get("biome")),
            Some("minecraft:the_end") => Ok(()),
            Some("minecraft:multi_noise") => match source.get("biomes") {
                Some(Nbt::List(list)) if !list.is_empty() => {
                    list.iter().try_for_each(|entry| biome(nbtio::unwrap_hetero(entry).get("biome")))
                }
                _ => self.element(source.get("preset"), "worldgen/multi_noise_biome_source_parameter_list"),
            },
            Some("minecraft:checkerboard") => match source.get("biomes") {
                Some(Nbt::List(list)) => list.iter().try_for_each(|b| biome(Some(nbtio::unwrap_hetero(b)))),
                Some(Nbt::String(tag)) if tag.starts_with('#') => {
                    self.element(Some(&Nbt::String(id_of(&tag[1..]))), "tags/worldgen/biome")
                }
                one => biome(one),
            },
            other => Err(format!("unknown biome source {other:?}")),
        }
    }

    /// The biome and the structures are left out when they cannot be read; the layers cannot.
    fn check_flat(&self, settings: &Nbt) -> Result<(), String> {
        let Some(Nbt::List(layers)) = settings.get("layers") else { return Err("no layers".into()) };
        let blocks = self.data.registry("minecraft:block");
        let mut total = 0;
        for layer in layers.iter().map(nbtio::unwrap_hetero) {
            let block = id_of(layer.get("block").and_then(Nbt::as_str).ok_or("layer without block")?);
            if blocks.is_some_and(|known| !known.entries.contains(&block)) {
                return Err(format!("unknown block {block}"));
            }
            let height = nbtio::int(layer, "height").filter(|h| (0..=MAX_LAYERS_HEIGHT).contains(h));
            total += height.ok_or("layer height (integer from 0 to 4064)")?;
        }
        if total > MAX_LAYERS_HEIGHT { Err(format!("layers {total} high, over 4064")) } else { Ok(()) }
    }
}

/// Loads the packs `enabled` of `avail` for the world creation screen ([`crate::packs::check`]) and
/// returns what they offer; `None`: the game's own packs alone. `chosen`: the dimensions of the world
/// as chosen so far, which must still be readable under these packs, like in the game: a world type
/// made of elements of a pack keeps that pack from being removed.
pub fn load_for_creation(
    data: &VersionData,
    avail: &[crate::packs::Pack],
    enabled: &[String],
    new_world: bool,
    chosen: Option<&Nbt>,
) -> Result<Option<Arc<CreationData>>, String> {
    let stack = crate::packs::checked_stack(data, avail, enabled, new_world)?;
    let game = || crate::registries::client_jar(data).and_then(|jar| Jar::read(&jar).ok());
    if let Some(dimensions) = chosen {
        let of_game = if stack.is_none() { game() } else { None };
        if let Some(jar) = stack.as_ref().or(of_game.as_ref()) {
            check_dimensions(jar, data, dimensions).map_err(|why| format!("world settings: {why}"))?;
        }
    }
    Ok(stack.map(|jar| Arc::new(CreationData::of(&jar))))
}
