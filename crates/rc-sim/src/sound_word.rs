//! Sounds named by data (components, block transformers, enchantment effects, dispenser
//! behaviours): an entry of the sound registry, or a sound described in place, `sound_id` and
//! the distance it carries (`range`), whatever its volume.
//!
//! Both travel through the server as one word: the identifier alone for an entry of the registry,
//! `identifier@range` for a sound described in place (`identifier@` without a range). No
//! identifier holds a `@`.

use std::borrow::Cow;

use rc_packets::play::SoundRef;
use rc_proto::nbt::Nbt;
use serde_json::Value;

use crate::resource_id::full_id;
use crate::server::Server;

fn in_place(id: &str, range: Option<f32>) -> String {
    let id = full_id(id);
    range.map_or_else(|| format!("{id}@"), |r| format!("{id}@{r}"))
}

/// Word of the sound `v`; `None`: no sound.
pub(crate) fn sound_word(v: &Value) -> Option<Cow<'_, str>> {
    match v {
        Value::String(id) => Some(full_id(id)),
        o => Some(Cow::Owned(in_place(o["sound_id"].as_str()?, o["range"].as_f64().map(|r| r as f32)))),
    }
}

/// [`sound_word`] of a component still in its saved form.
pub(crate) fn sound_word_nbt(v: &Nbt) -> Option<String> {
    match v {
        Nbt::String(id) => Some(full_id(id).into_owned()),
        o => Some(in_place(o.get("sound_id")?.as_str()?, crate::nbtio::float(o, "range"))),
    }
}

/// Identifier a word names, without its range (what a client plays by itself).
pub(crate) fn sound_name(word: &str) -> &str {
    word.split_once('@').map_or(word, |(id, _)| id)
}

/// Distance within which a sound played at this volume is sent: its own range, otherwise 16
/// blocks, more above volume 1.
pub(crate) fn reach(word: &str, volume: f32) -> f64 {
    let own = word.split_once('@').and_then(|(_, range)| range.parse::<f32>().ok());
    f64::from(own.unwrap_or(if volume > 1.0 { 16.0 * volume } else { 16.0 }))
}

impl Server {
    /// The sound of a word as the packets carry it; `None`: not in the registry.
    pub(crate) fn sound_ref(&self, word: &str) -> Option<SoundRef> {
        match word.split_once('@') {
            Some((id, range)) => Some(SoundRef::Named(id.to_owned(), range.parse().ok())),
            None => self.sound_id(word).map(SoundRef::Id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry of the registry keeps its identifier; a sound described in place carries its
    /// range along, and is heard that far whatever its volume.
    #[test]
    fn words_keep_the_range_of_a_sound_described_in_place() {
        let of = |json: &str| {
            let v: Value = serde_json::from_str(json).expect("json");
            sound_word(&v).map(Cow::into_owned)
        };
        assert_eq!(of(r#""entity.pig.eat""#).as_deref(), Some("minecraft:entity.pig.eat"));
        assert_eq!(of(r#"{"sound_id":"a:b"}"#).as_deref(), Some("a:b@"));
        let near = of(r#"{"sound_id":"a:b","range":4.5}"#).expect("word");
        assert_eq!(near, "a:b@4.5");
        assert_eq!((reach(&near, 3.0), sound_name(&near)), (4.5, "a:b"));
        assert_eq!((reach("a:b@", 3.0), reach("minecraft:x", 0.5)), (48.0, 16.0));
        assert_eq!(of("{}"), None);
    }
}
