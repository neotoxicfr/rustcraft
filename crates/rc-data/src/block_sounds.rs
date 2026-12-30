//! Block sound sets a data pack puts in the place of the game's.

use serde_json::Value;

use crate::{Entries, SoundType};

/// A set as its file gives it: volume and pitch 1 by default, a sound left out is silent.
fn sound_set(set: &Value) -> SoundType {
    let number = |key: &str| set.get(key).and_then(Value::as_f64).map_or(1.0, |v| v as f32);
    let sound = |key: &str| {
        // A sound by its name, or described in place.
        let named = set.get(key).and_then(|s| s.as_str().or_else(|| s.get("sound_id")?.as_str()));
        named.map_or_else(String::new, |n| if n.contains(':') { n.to_owned() } else { format!("minecraft:{n}") })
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

/// The game's sets `types` with those of the registry `entries` a pack placed (contents present) in
/// their place; `None` when no pack placed one the blocks use. The states know their set by its rank
/// in `types`: `game_file` reads the game's own file of the set, whose values are found there (no two
/// sets of the game are alike).
pub fn replaced_block_sounds(
    types: &[SoundType],
    entries: &Entries,
    game_file: impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<Vec<SoundType>> {
    let mut out = None;
    for (name, set) in entries {
        let Some(set) = set else { continue };
        let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
        let own = game_file(&format!("data/{ns}/block_sound_set/{path}.json"));
        let Some(own) = own.and_then(|b| serde_json::from_slice(&b).ok()).map(|v| sound_set(&v)) else { continue };
        if let Some(rank) = types.iter().position(|t| *t == own) {
            out.get_or_insert_with(|| types.to_vec())[rank] = sound_set(set);
        }
    }
    out
}
