//! Block states and block conditions described by the data of a pack: the state providers and the
//! block predicates of the block transformers (axe, hoe, shovel) and of the enchantment effects that
//! change blocks. The providers drawn from a noise are those of world generation: not read here.

use serde_json::Value;

use super::shape::ShapeRules;
use super::{Dir, P};
use crate::commands::args;
use crate::randsrc::Rand;
use crate::server::Server;

/// Integer of a number provider (constant, uniform, weighted…) drawn on `rng`.
fn drawn_int(v: &Value, rng: &mut dyn Rand) -> i32 {
    if let Some(n) = v.as_i64() {
        return n as i32;
    }
    let int = |k: &str| v[k].as_i64().unwrap_or(0) as i32;
    let (min, max) = (int("min_inclusive"), int("max_inclusive"));
    match kind_of(v) {
        "constant" => int("value"),
        "uniform" => rng.between(min, max),
        "biased_to_bottom" => {
            let above = rng.next_int_bound((max - min + 1).max(1)) + 1;
            min + rng.next_int_bound(above)
        }
        "very_biased_to_bottom" => {
            let above = rng.next_int_bound((max - min + 1).max(1)) + 1;
            let above = rng.next_int_bound(above) + 1;
            min + rng.next_int_bound(above)
        }
        "clamped" => drawn_int(&v["source"], rng).max(min).min(max),
        "clamped_normal" => {
            let float = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
            let drawn = float("mean") + rng.next_gaussian() as f32 * float("deviation");
            drawn.max(min as f32).min(max as f32) as i32
        }
        "trapezoid" => {
            let (min, max, plateau) = (int("min"), int("max"), int("plateau"));
            let range = max - min;
            if plateau == 0 && max == -min {
                return rng.next_int_bound(max + 1) - rng.next_int_bound(max + 1);
            }
            if plateau == range {
                return rng.between(min, max);
            }
            let start = (range - plateau) / 2;
            min + rng.between(0, range - start) + rng.between(0, start)
        }
        "weighted_list" => weighted(&v["distribution"], rng).map_or(0, |x| drawn_int(x, rng)),
        _ => 0,
    }
}

/// Element of a weighted list (`[{data, weight}]`) drawn on `rng`.
fn weighted<'a>(list: &'a Value, rng: &mut dyn Rand) -> Option<&'a Value> {
    let list = list.as_array()?;
    let weight = |e: &Value| e["weight"].as_i64().unwrap_or(0) as i32;
    let total: i32 = list.iter().map(weight).sum();
    if total <= 0 {
        return None;
    }
    let mut left = rng.next_int_bound(total);
    list.iter().find_map(|e| {
        left -= weight(e);
        (left < 0).then_some(&e["data"])
    })
}

/// Type of a typed element, without the game's namespace.
fn kind_of(v: &Value) -> &str {
    v["type"].as_str().unwrap_or("").trim_start_matches("minecraft:")
}

impl Server {
    /// State `s` with the property `name` at `value`; unchanged if its block has no such property or
    /// refuses the value.
    pub(crate) fn state_with_property(&self, s: u32, name: &str, value: &str) -> u32 {
        let mut props = self.props_of(s);
        let Some(p) = props.iter_mut().find(|(k, _)| k == name) else { return s };
        if p.1 == value {
            return s;
        }
        value.clone_into(&mut p.1);
        let held = |s: &u32| self.props_of(*s).iter().any(|(k, v)| k == name && v == value);
        self.state_with(self.state_name(s), &props).filter(held).unwrap_or(s)
    }

    /// Block state as the data writes it: a block's identifier (its default state) or
    /// `{id, properties}`.
    fn written_state(&self, v: &Value) -> Option<u32> {
        let name = v.as_str().or_else(|| v["id"].as_str()).or_else(|| v["Name"].as_str())?;
        let props: Vec<(String, String)> = v["properties"]
            .as_object()
            .or_else(|| v["Properties"].as_object())
            .map(|m| m.iter().filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_owned()))).collect())
            .unwrap_or_default();
        self.state_with(&args::id(name), &props)
    }

    /// State a provider gives for the cell `p`, drawn on `rng`; `None` when it has none for this
    /// place (rules without a match nor fallback, empty list of blocks). A text names a provider of
    /// the pack.
    pub(crate) fn eval_state_provider(&self, v: &Value, p: P, rng: &mut dyn Rand) -> Option<u32> {
        if let Some(id) = v.as_str() {
            let provider = self.life.pack.enter("worldgen/block_state_provider", &args::id(id))?;
            return self.eval_state_provider(&provider, p, rng);
        }
        match kind_of(v) {
            "" => self.written_state(v),
            "rule_based" => {
                for r in v["rules"].as_array()? {
                    if self.eval_block_predicate(&r["if_true"], p)
                        && let Some(state) = self.eval_state_provider(&r["then"], p, rng)
                    {
                        return Some(state);
                    }
                }
                let fallback = &v["fallback"];
                if fallback.is_null() { None } else { self.eval_state_provider(fallback, p, rng) }
            }
            "copy_properties" => {
                let state = self.eval_state_provider(&v["source"], p, rng)?;
                let old = self.props_of(self.get(p));
                Some(old.iter().fold(state, |s, (k, x)| self.state_with_property(s, k, x)))
            }
            "simple" => self.written_state(&v["state"]),
            "weighted" => self.written_state(weighted(&v["entries"], rng)?),
            "random_block" => {
                let blocks = self.listed_names("minecraft:block", &v["blocks"]);
                if blocks.is_empty() {
                    return None;
                }
                self.state_with(&blocks[rng.next_int_bound(blocks.len() as i32) as usize], &[])
            }
            "randomized_int" => {
                let state = self.eval_state_provider(&v["source"], p, rng)?;
                let name = v["property"].as_str()?;
                if !self.props_of(state).iter().any(|(k, x)| k == name && x.parse::<i32>().is_ok()) {
                    return Some(state);
                }
                Some(self.state_with_property(state, name, &drawn_int(&v["values"], rng).to_string()))
            }
            "rotated" => {
                let named = v["direction"].as_str().and_then(|d| Dir::ALL.into_iter().find(|x| x.name() == d));
                let d = named.unwrap_or_else(|| Dir::ALL[rng.next_int_bound(6) as usize]);
                let state = self.eval_state_provider(&v["state"], p, rng)?;
                let axis = match d {
                    Dir::Down | Dir::Up => "y",
                    Dir::North | Dir::South => "z",
                    Dir::West | Dir::East => "x",
                };
                // One property is enough: no block has both its facing and an axis.
                let state = self.state_with_property(state, "axis", axis);
                Some(self.state_with_property(state, "facing", d.name()))
            }
            _ => None,
        }
    }

    /// Condition on the blocks around the cell `p`.
    pub(crate) fn eval_block_predicate(&self, v: &Value, p: P) -> bool {
        let vector = |k: &str| -> P { std::array::from_fn(|i| v[k].get(i).and_then(Value::as_i64).unwrap_or(0) as i32) };
        let off = vector("offset");
        let q = [p[0] + off[0], p[1] + off[1], p[2] + off[2]];
        let terms = || v["predicates"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        match kind_of(v) {
            "all_of" => terms().iter().all(|x| self.eval_block_predicate(x, p)),
            "any_of" => terms().iter().any(|x| self.eval_block_predicate(x, p)),
            "not" => !self.eval_block_predicate(&v["predicate"], p),
            "true" => true,
            "matching_blocks" => {
                let name = self.state_name(self.get(q));
                match &v["blocks"] {
                    Value::String(b) if b.starts_with('#') => self.btag(q, &args::id(&b[1..])),
                    set => self.p_set("minecraft:block", set, name),
                }
            }
            "matching_block_tag" => v["tag"].as_str().is_some_and(|t| self.btag(q, &args::id(t))),
            "matching_fluids" => {
                self.p_set("minecraft:fluid", &v["fluids"], self.fluid_name(q))
                    && crate::progress::pred::fluid_has(self.fluid_at(q), v.get("state"))
            }
            // The maps of the generator are those of a complete chunk once it is in the world.
            "below_heightmap" => {
                let map = match v["heightmap"].as_str().map(|m| m.strip_suffix("_WG").unwrap_or(m)) {
                    Some("WORLD_SURFACE") => 1,
                    Some("OCEAN_FLOOR") => 3,
                    Some("MOTION_BLOCKING") => 4,
                    Some("MOTION_BLOCKING_NO_LEAVES") => 5,
                    _ => return false,
                };
                p[1] < self.surface_y(p[0], p[2], map)
            }
            "matching_biomes" => self.p_set("minecraft:worldgen/biome", &v["biomes"], &self.biome_name(p)),
            "has_sturdy_face" => {
                let face = v["direction"].as_str().and_then(|d| Dir::ALL.into_iter().find(|x| x.name() == d));
                face.is_some_and(|d| self.view().sturdy(self.get(q), d))
            }
            "solid" => self.view().legacy_solid(self.get(q)),
            "replaceable" => self.view().replaceable(self.get(q)),
            "would_survive" => self.written_state(&v["state"]).is_some_and(|s| self.can_survive(s, q)),
            "inside_world_bounds" => self.in_build_height(q[1]),
            // The cell itself: the offset of this one is not used by the game.
            "unobstructed" => self.cube_unobstructed(p),
            "height_range" => {
                let low = self.dim.height.min_y;
                let high = low + self.dim.height.sections as i32 * 16;
                let anchor = |a: &Value| {
                    let int = |k: &str| a[k].as_i64().map(|n| n as i32);
                    int("absolute")
                        .or_else(|| int("above_bottom").map(|n| low + n))
                        .or_else(|| int("below_top").map(|n| high - 1 - n))
                        .unwrap_or(0)
                };
                (anchor(&v["min_inclusive"])..=anchor(&v["max_inclusive"])).contains(&p[1])
            }
            "volume_match" => {
                let (min, max) = (vector("min"), vector("max"));
                (min[0]..=max[0]).all(|x| {
                    (min[2]..=max[2]).all(|z| {
                        (min[1]..=max[1])
                            .all(|y| self.eval_block_predicate(&v["match"], [p[0] + x, p[1] + y, p[2] + z]))
                    })
                })
            }
            _ => false,
        }
    }
}
