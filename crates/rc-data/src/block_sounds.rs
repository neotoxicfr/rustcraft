//! Block sound sets a data pack puts in the place of the game's.

use serde_json::Value;

use crate::{Entries, Error, Result, SoundType, VersionData};

/// Name of a sound with its namespace.
fn sound_name(n: &str) -> String {
    crate::world_types::full_id(n.strip_prefix(':').unwrap_or(n))
}

/// Refuses the registry `entries` on a set the game cannot read, as it does when a world opens and
/// when a server sends it: a volume out of 1e-5 to 10, a pitch out of 1e-5 to 2, a sound that is
/// neither a name of the game nor described in place by a well-formed `sound_id` (which may be
/// unknown, and whose range may be wrong).
pub fn check_block_sounds(entries: &Entries, data: &VersionData) -> Result<()> {
    let known = |name: &str| data.sound_events().is_some_and(|r| r.entries.contains(&sound_name(name)));
    let id = |id: &str| {
        let part = |s: &str, more: &str| s.chars().all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.') || more.contains(c));
        id.split_once(':').map_or_else(|| part(id, "/"), |(space, path)| part(space, "") && part(path, "/"))
    };
    for (name, set) in entries {
        let Some(set) = set else { continue };
        let refused = |why: String| Err(Error::Format(format!("block sound set {name}: {why}")));
        let Some(set) = set.as_object() else { return refused("not an object".into()) };
        // A field left null is a field left out.
        let field = |key: &str| set.get(key).filter(|v| !v.is_null());
        for (key, most) in [("volume", 10.0f32), ("pitch", 2.0)] {
            if let Some(v) = field(key)
                && !v.as_f64().is_some_and(|v| (1.0e-5..=most).contains(&(v as f32)))
            {
                return refused(format!("{key} {v}"));
            }
        }
        for key in ["break_sound", "step_sound", "place_sound", "hit_sound", "fall_sound"] {
            let Some(v) = field(key) else { continue };
            let found = match v.as_str() {
                Some(name) => known(name),
                None => v.get("sound_id").and_then(Value::as_str).is_some_and(id),
            };
            if !found {
                return refused(format!("{key} {v}"));
            }
        }
    }
    Ok(())
}

/// A set as its file gives it: volume and pitch 1 by default, a sound left out is silent.
fn sound_set(set: &Value) -> SoundType {
    let number = |key: &str| set.get(key).and_then(Value::as_f64).map_or(1.0, |v| v as f32);
    let sound = |key: &str| {
        // A sound by its name, or described in place.
        let named = set.get(key).and_then(|s| s.as_str().or_else(|| s.get("sound_id")?.as_str()));
        named.map_or_else(String::new, sound_name)
    };
    SoundType {
        volume: number("volume"),
        pitch: number("pitch"),
        break_sound: sound("break_sound"),
        step: sound("step_sound"),
        place: sound("place_sound"),
        hit: sound("hit_sound"),
        fall: sound("fall_sound"),
    }
}

/// The game's sets with those of the registry `entries` (contents present) in their place; `None`
/// when they all sound like the game's. The states know their set by its rank in
/// `data.sound_types`: the game's own file of the set, read in its jar whatever the packs in force,
/// has its values there (no two sets of the game are alike).
pub fn replaced_block_sounds(data: &VersionData, entries: &Entries) -> Option<Vec<SoundType>> {
    let types = &data.sound_types;
    let jar = std::cell::LazyCell::new(|| crate::jar::index(&crate::locate(&data.version).ok()?.client_jar).ok());
    let mut out = None;
    for (name, set) in entries {
        let Some(set) = set.as_ref().map(sound_set) else { continue };
        let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
        let own = jar.as_ref().and_then(|jar| jar.get(&format!("data/{ns}/block_sound_set/{path}.json")));
        let Some(own) = own.and_then(|b| serde_json::from_slice(b.as_bytes()).ok()).map(|v| sound_set(&v)) else { continue };
        if set != own
            && let Some(rank) = types.iter().position(|t| *t == own)
        {
            out.get_or_insert_with(|| types.clone())[rank] = set;
        }
    }
    out
}
