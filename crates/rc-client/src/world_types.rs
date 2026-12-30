//! Registries the look of a world comes from (dimension types, biomes, timelines), kept as the
//! server sends them until a world is entered.

use rc_data::WorldEntries;
use rc_proto::nbt::Nbt;
use rc_packets::play::Tags;
use serde_json::Value;

use crate::RegistryEntries;

/// NBT of a registry entry as JSON; the booleans, written as bytes, stay numbers.
pub fn nbt_json(n: &Nbt) -> Value {
    match n {
        Nbt::Byte(v) => Value::from(*v),
        Nbt::Short(v) => Value::from(*v),
        Nbt::Int(v) => Value::from(*v),
        Nbt::Long(v) => Value::from(*v),
        Nbt::Float(v) => Value::from(*v),
        Nbt::Double(v) => Value::from(*v),
        Nbt::String(s) => Value::from(s.as_str()),
        Nbt::List(l) => Value::Array(l.iter().map(nbt_json).collect()),
        Nbt::Compound(c) => Value::Object(c.iter().map(|(k, v)| (k.clone(), nbt_json(v))).collect()),
        Nbt::ByteArray(a) => Value::Array(a.iter().map(|&b| Value::from(b as i8)).collect()),
        Nbt::IntArray(a) => Value::Array(a.iter().map(|&b| Value::from(b)).collect()),
        Nbt::LongArray(a) => Value::Array(a.iter().map(|&b| Value::from(b)).collect()),
    }
}

/// The block sound sets of a registry as JSON. A volume or a pitch that is no finite number, which
/// JSON cannot say, is made one no set may have: it was not left out.
pub fn block_sounds(entries: &RegistryEntries) -> rc_data::Entries {
    let json = |set: &Nbt| {
        let mut set = nbt_json(set);
        for key in ["volume", "pitch"] {
            if let Some(v) = set.get_mut(key).filter(|v| v.is_null()) {
                *v = Value::from(f64::MAX);
            }
        }
        set
    };
    entries.iter().map(|(name, set)| (name.clone(), set.as_ref().map(json))).collect()
}

/// Keeps registry `name` when the look of the world depends on it.
pub fn keep_registry(kept: &mut WorldEntries, name: &str, entries: &RegistryEntries) {
    let list = match name {
        "minecraft:dimension_type" => &mut kept.dimension_types,
        "minecraft:worldgen/biome" => &mut kept.biomes,
        "minecraft:timeline" => &mut kept.timelines,
        "minecraft:world_clock" => {
            kept.clocks = entries.iter().map(|(id, _)| id.clone()).collect();
            return;
        }
        _ => return,
    };
    *list = entries.iter().map(|(id, contents)| (id.clone(), contents.as_ref().map(nbt_json))).collect();
}

/// Keeps the timeline tags: a dimension type names its timelines through them.
pub fn keep_tags(kept: &mut WorldEntries, tags: &Tags) {
    if let Some((_, timelines)) = tags.iter().find(|(registry, _)| registry == "minecraft:timeline") {
        kept.timeline_tags.clone_from(timelines);
    }
}
