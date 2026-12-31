//! Value of an environment attribute on the server, whatever the attribute, for the loot tables
//! and the predicates (`environment_attribute`, `environment_attribute_check`): the default value,
//! then the layers of the dimension type, of the biome cell, of the timelines of the dimension in
//! their order and of the weather. Each layer replaces the value below it or modifies it.
//! The rules of the world itself (hatching eggs, burning monsters…) keep their own readers.

use rc_data::EnvOp;
use rc_env::{Kind, V};
use serde_json::{Value, json};

use crate::resource_id::full_id;
use crate::server::Server;

/// Attributes with one value for the whole dimension; the others are read at a place.
pub(crate) const NOT_POSITIONAL: [&str; 2] = ["gameplay/fast_lava", "gameplay/sky_light_level"];

/// Booleans the client does not follow: name, default value.
const BOOLEANS: [(&str, bool); 12] = [
    ("gameplay/can_start_raid", true),
    ("gameplay/water_evaporates", false),
    ("gameplay/respawn_anchor_works", false),
    ("gameplay/nether_portal_spawns_piglin", false),
    ("gameplay/fast_lava", false),
    ("gameplay/increased_fire_burnout", false),
    ("gameplay/piglins_zombify", true),
    ("gameplay/snow_golem_melts", false),
    ("gameplay/creaking_active", false),
    (BEES_STAY_IN_HIVE, false),
    ("gameplay/monsters_burn", false),
    ("gameplay/can_pillager_patrol_spawn", true),
];
/// The one boolean the weather sets, in the rain and in a thunderstorm alike.
const BEES_STAY_IN_HIVE: &str = "gameplay/bees_stay_in_hive";

/// Numbers the client does not follow: name, default value, upper bound (the lower one is 0).
const CHANCES: [(&str, f32, f32); 4] = [
    ("gameplay/turtle_egg_hatch_chance", 0.002, 1.0),
    ("gameplay/surface_slime_spawn_chance", 0.0, 1.0),
    ("gameplay/cat_waking_up_gift_chance", 0.0, 1.0),
    ("gameplay/creature_world_gen_spawn_probability", 0.1, 0.999_999_9),
];

/// An attribute held as numbers (boolean 0/1, colour, moon phase by its rank).
struct Numeric {
    kind: Kind,
    default: V,
    bounds: (f32, f32),
    /// Rain, then thunder.
    weather: Option<[(EnvOp, V); 2]>,
}

fn numeric(name: &str) -> Option<Numeric> {
    const NO_BOUND: (f32, f32) = (f32::MIN, f32::MAX);
    let one = |v: f32| [v, 0.0, 0.0, 0.0];
    if let Some(d) = rc_env::definition(name) {
        return Some(Numeric { kind: d.kind, default: d.default, bounds: d.bounds, weather: d.weather });
    }
    if let Some((_, default)) = BOOLEANS.iter().find(|(n, _)| *n == name) {
        let stays_in = (EnvOp::Override, one(1.0));
        return Some(Numeric {
            kind: Kind::Step,
            default: one(f32::from(u8::from(*default))),
            bounds: NO_BOUND,
            weather: (name == BEES_STAY_IN_HIVE).then_some([stays_in, stays_in]),
        });
    }
    let (_, default, max) = CHANCES.iter().find(|(n, ..)| *n == name)?;
    Some(Numeric { kind: Kind::Float, default: one(*default), bounds: (0.0, *max), weather: None })
}

/// Default of an attribute held as data, which its layers replace whole.
fn data_default(name: &str) -> Option<Value> {
    let no_sleep = || json!({"translate": "block.minecraft.bed.no_sleep"});
    Some(match name {
        "gameplay/eyeblossom_open" => json!("default"),
        "gameplay/villager_activity" | "gameplay/baby_villager_activity" => json!("minecraft:idle"),
        "gameplay/bed_rule" => {
            json!({"can_sleep": "when_dark", "can_set_spawn": "always", "error_message": no_sleep()})
        }
        "gameplay/straw_bed_rule" => {
            json!({"can_sleep": "when_dark", "can_set_spawn": "never", "destroy_on_leave": true, "error_message": no_sleep()})
        }
        "visual/default_dripstone_particle" => json!({"type": "minecraft:dripping_dripstone_water"}),
        "visual/ambient_particles" => json!([]),
        "audio/background_music" | "audio/ambient_sounds" => json!({}),
        // `gameplay/natural_mob_spawns`: whole spawn lists, never compared by a pack.
        _ => return None,
    })
}

/// A layer as written: the operation and its argument (a bare value replaces what is below).
fn operation(entry: &Value) -> (&str, &Value) {
    match entry.get("modifier").and_then(Value::as_str) {
        Some(op) => (op, &entry["argument"]),
        None => ("override", entry),
    }
}

/// Entry of attribute `name` in an `attributes` or `tracks` object.
fn entry_of<'v>(map: &'v Value, name: &str) -> Option<&'v Value> {
    map.as_object()?.iter().find(|(k, _)| k.strip_prefix("minecraft:").unwrap_or(k) == name).map(|(_, v)| v)
}

/// Same data: identifiers with or without their namespace, `true` or `"true"`, an absent flag as
/// `false`.
fn same_data(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(a), Value::String(b)) => full_id(a) == full_id(b),
        (Value::Bool(x), Value::String(s)) | (Value::String(s), Value::Bool(x)) => *s == x.to_string(),
        // A boolean written in a command is a byte.
        (Value::Bool(x), Value::Number(n)) | (Value::Number(n), Value::Bool(x)) => n.as_i64() == Some(i64::from(*x)),
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_data(a, b)),
        (Value::Object(a), Value::Object(b)) => {
            let no = Value::Bool(false);
            let in_both = |k: &String| same_data(a.get(k).unwrap_or(&no), b.get(k).unwrap_or(&no));
            a.keys().chain(b.keys()).all(in_both)
        }
        _ => a == b,
    }
}

impl Server {
    /// Value of the number or angle attribute `key` for a loot context at `origin` (`None`: another
    /// kind of attribute, which the game refuses to read as a number).
    pub(crate) fn env_float(&self, key: &str, origin: Option<[f64; 3]>) -> Option<f32> {
        let name = key.strip_prefix("minecraft:").unwrap_or(key);
        let n = numeric(name).filter(|n| matches!(n.kind, Kind::Float | Kind::Angle))?;
        Some(self.env_numbers(name, &n, origin)[0])
    }

    /// Attribute `key` is worth `want` for a loot context at `origin`.
    pub(crate) fn env_attribute_is(&self, key: &str, want: &Value, origin: Option<[f64; 3]>) -> bool {
        let name = key.strip_prefix("minecraft:").unwrap_or(key);
        if let Some(n) = numeric(name) {
            let Some(want) = rc_data::env_arg(name, EnvOp::Override, want) else { return false };
            let parts = match n.kind {
                Kind::Argb => 4,
                Kind::Rgb => 3,
                Kind::Float | Kind::Angle | Kind::Step => 1,
            };
            let have = self.env_numbers(name, &n, origin);
            return have[..parts].iter().zip(&want).all(|(a, b)| a.to_bits() == b.to_bits());
        }
        self.env_data(name, origin).is_some_and(|have| same_data(&have, want))
    }

    /// Gives `layer` the layers of attribute `name` that the data define, in order: the entry of the
    /// dimension type, that of the biome at `origin`, the track of each timeline that has one. None
    /// for an attribute read at a place when the context has no place: it keeps its default value.
    fn env_layers(&self, name: &str, origin: Option<[f64; 3]>, layer: &mut dyn FnMut(EnvLayer<'_>)) {
        let place = if NOT_POSITIONAL.contains(&name) {
            None
        } else {
            let Some(at) = origin else { return };
            Some(at.map(|c| c.floor() as i32))
        };
        let dimension = self.dim_type_json(&self.dim.name);
        if let Some(e) = dimension.as_ref().and_then(|d| entry_of(&d["attributes"], name)) {
            layer(EnvLayer::Entry(e));
        }
        if let Some(p) = place
            && let Some(biome) = self.life.pack.get("worldgen/biome", self.biome_str(p))
            && let Some(e) = entry_of(&biome["attributes"], name)
        {
            layer(EnvLayer::Entry(e));
        }
        let mut timeline = |id: &str| {
            if let Some(t) = self.life.pack.get("timeline", &full_id(id))
                && let Some(track) = entry_of(&t["tracks"], name)
            {
                let clock = full_id(t["clock"].as_str().unwrap_or("overworld"));
                let period = t["period_ticks"].as_u64().unwrap_or(0) as u32;
                layer(EnvLayer::Track { track, period, ticks: self.clock_total(&clock) });
            }
        };
        match dimension.as_ref().and_then(|d| d.get("timelines")) {
            Some(Value::String(s)) if s.starts_with('#') => {
                self.life.pack.tag("timeline", s).iter().for_each(|id| timeline(id));
            }
            Some(Value::String(id)) => timeline(id),
            Some(Value::Array(l)) => l.iter().filter_map(Value::as_str).for_each(timeline),
            _ => {}
        }
    }

    fn env_numbers(&self, name: &str, n: &Numeric, origin: Option<[f64; 3]>) -> V {
        let mut v = n.default;
        let mut modify = |op: &str, arg: &dyn Fn(EnvOp) -> Option<V>| {
            if let Some(op) = EnvOp::parse(op)
                && let Some(arg) = arg(op)
            {
                v = rc_env::apply(n.kind, op, v, arg);
            }
        };
        self.env_layers(name, origin, &mut |l| match l {
            EnvLayer::Entry(e) => {
                let (op, arg) = operation(e);
                modify(op, &|op| rc_data::env_arg(name, op, arg));
            }
            EnvLayer::Track { track, period, ticks } => {
                let op = track["modifier"].as_str().unwrap_or("override");
                modify(op, &|op| {
                    let key = |k: &Value| Some((k["ticks"].as_u64()? as u32, rc_data::env_arg(name, op, &k["value"])?));
                    let keys: Vec<_> = track["keyframes"].as_array()?.iter().filter_map(key).collect();
                    let ease = rc_data::read_ease(&track["ease"]).unwrap_or(rc_data::Ease::Linear);
                    (!keys.is_empty()).then(|| rc_env::sample_keys(keys, period, n.kind == Kind::Step, ease, ticks))
                });
            }
        });
        if let Some([rain, thunder]) = n.weather
            && (origin.is_some() || NOT_POSITIONAL.contains(&name))
            && self.can_have_weather()
        {
            let thunder_level = self.life.weather.thunder_eff();
            let rain_level = self.life.weather.rain_level - thunder_level;
            for (level, (op, arg)) in [(rain_level, rain), (thunder_level, thunder)] {
                if level > 0.0 {
                    let full = rc_env::apply(n.kind, op, v, arg);
                    // Without intermediate values, the first drop is enough.
                    v = if n.kind == Kind::Step { full } else { rc_env::blend(level, v, full) };
                }
            }
        }
        if n.kind == Kind::Float {
            v[0] = v[0].clamp(n.bounds.0, n.bounds.1);
        }
        v
    }

    /// Value of an attribute held as data; `None` for one that cannot be compared, or that a layer
    /// modifies instead of replacing it.
    fn env_data(&self, name: &str, origin: Option<[f64; 3]>) -> Option<Value> {
        let mut v = data_default(name);
        self.env_layers(name, origin, &mut |l| {
            let (op, arg) = match l {
                EnvLayer::Entry(e) => {
                    let (op, arg) = operation(e);
                    (op, Some(arg))
                }
                EnvLayer::Track { track, period, ticks } => {
                    let frames = track["keyframes"].as_array().map_or(&[][..], Vec::as_slice);
                    // The rank of the frame in force, whose value is then read as written.
                    let rank = |(i, k): (usize, &Value)| Some((k["ticks"].as_u64()? as u32, [i as f32, 0.0, 0.0, 0.0]));
                    let keys: Vec<_> = frames.iter().enumerate().filter_map(rank).collect();
                    let now = (!keys.is_empty())
                        .then(|| rc_env::sample_keys(keys, period, true, rc_data::Ease::Constant, ticks)[0] as usize);
                    (track["modifier"].as_str().unwrap_or("override"), now.map(|i| &frames[i]["value"]))
                }
            };
            match (op, arg, &mut v) {
                (_, None, _) => {}
                ("override", Some(arg), v) => *v = Some(arg.clone()),
                ("append", Some(Value::Array(more)), Some(Value::Array(list))) => list.extend(more.iter().cloned()),
                (_, _, v) => *v = None,
            }
        });
        v
    }
}

/// One layer written in the data.
enum EnvLayer<'v> {
    Entry(&'v Value),
    /// Track of a timeline whose clock is at `ticks`.
    Track {
        track: &'v Value,
        period: u32,
        ticks: i64,
    },
}

/// `key` names an attribute the game can read as a number.
pub(crate) fn is_number(key: &str) -> bool {
    let name = key.strip_prefix("minecraft:").unwrap_or(key);
    numeric(name).is_some_and(|n| matches!(n.kind, Kind::Float | Kind::Angle))
}
