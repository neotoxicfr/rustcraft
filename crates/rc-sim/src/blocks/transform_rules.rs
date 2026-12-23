//! Block transformers (axe, hoe, shovel): what a tool makes of a clicked block, read from the
//! `block_transformer` entry its component names. One source for the server and for the client's
//! prediction, through [`BlockReader`].

use rc_data::PropKey;
use serde_json::Value;

use super::rules::*;
use super::{Dir, P, rel};

/// The transformation `data` applies to a click on `face`.
pub(super) fn allows_face(data: &Value, face: Dir) -> bool {
    !data["disallowed_faces"].as_array().is_some_and(|a| a.iter().any(|f| f.as_str() == Some(face.name())))
}

pub(crate) trait TransformRules: BlockReader {
    /// First transformation of `transformer` that allows the clicked `face` and whose rule gives a
    /// state for the block at `p`, with this state.
    fn transformation<'v>(&self, transformer: &'v Value, p: P, face: Dir) -> Option<(&'v Value, u32)> {
        transformer.as_array()?.iter().filter(|data| allows_face(data, face)).find_map(|data| {
            Some((data, self.eval_state_provider(&data["block_state_provider"], p)?))
        })
    }

    /// Neighbour of a double chest (left side: clockwise of the gaze, right: counter-clockwise).
    fn connected_chest(&self, p: P, s: u32) -> P {
        let v = self.view();
        let facing = v.facing(s);
        let d = if v.get(s, PropKey::Type) == Some("left") { facing.clockwise() } else { facing.counter_clockwise() };
        rel(p, d)
    }

    /// State of block `name` with these properties (unknown ones ignored, absent ones default).
    fn named_state(&self, name: &str, props: &[(String, String)]) -> Option<u32> {
        let block = self.table().block_id(name);
        let v = self.view();
        (block != u16::MAX).then(|| props.iter().fold(v.default_state(block), |s, (k, x)| v.set_named(s, k, x)))
    }

    /// State provider of the transformers: `rule_based` (rules then fallback), simple state
    /// `{id, properties}` or `copy_properties` (properties of the old state copied).
    fn eval_state_provider(&self, v: &Value, p: P) -> Option<u32> {
        match v["type"].as_str() {
            Some("minecraft:rule_based") => {
                for r in v["rules"].as_array()? {
                    if self.eval_block_predicate(&r["if_true"], p) {
                        return self.eval_state_provider(&r["then"], p);
                    }
                }
                let fb = &v["fallback"];
                if fb.is_null() { None } else { self.eval_state_provider(fb, p) }
            }
            Some("minecraft:copy_properties") => {
                let src = &v["source"];
                let name = src["id"].as_str()?;
                let mut props: Vec<(String, String)> = src["properties"]
                    .as_object()
                    .map(|m| m.iter().filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_owned()))).collect())
                    .unwrap_or_default();
                for (k, x) in self.data().state_properties(self.get(p)) {
                    let (k, x) = (k.to_owned(), x.to_owned());
                    match props.iter_mut().find(|(n, _)| *n == k) {
                        Some(e) => e.1 = x,
                        None => props.push((k, x)),
                    }
                }
                self.named_state(name, &props)
            }
            Some("minecraft:simple_state_provider") => self.eval_state_provider(&v["state"], p),
            _ => {
                let name = v["id"].as_str().or_else(|| v["Name"].as_str())?;
                let props: Vec<(String, String)> = v["properties"]
                    .as_object()
                    .or_else(|| v["Properties"].as_object())
                    .map(|m| m.iter().filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_owned()))).collect())
                    .unwrap_or_default();
                self.named_state(name, &props)
            }
        }
    }

    /// Block predicates of the transformers (`all_of`, `any_of`, `not`, `matching_blocks`,
    /// `matching_block_tag`, `offset` shift).
    fn eval_block_predicate(&self, v: &Value, p: P) -> bool {
        let off = v["offset"]
            .as_array()
            .map_or([0, 0, 0], |a| [0, 1, 2].map(|i| a.get(i).and_then(Value::as_i64).unwrap_or(0) as i32));
        let q = [p[0] + off[0], p[1] + off[1], p[2] + off[2]];
        match v["type"].as_str() {
            Some("minecraft:all_of") => {
                v["predicates"].as_array().is_some_and(|a| a.iter().all(|x| self.eval_block_predicate(x, p)))
            }
            Some("minecraft:any_of") => {
                v["predicates"].as_array().is_some_and(|a| a.iter().any(|x| self.eval_block_predicate(x, p)))
            }
            Some("minecraft:not") => !self.eval_block_predicate(&v["predicate"], p),
            Some("minecraft:true") => true,
            Some("minecraft:matching_blocks") => {
                let name = self.state_name(self.get(q)).to_owned();
                match &v["blocks"] {
                    Value::String(b) if b.starts_with('#') => self.tag(&b[1..], self.view().block(self.get(q))),
                    Value::String(b) => *b == name,
                    Value::Array(a) => a.iter().any(|x| x.as_str() == Some(name.as_str())),
                    _ => false,
                }
            }
            Some("minecraft:matching_block_tag") => {
                v["tag"].as_str().is_some_and(|t| self.tag(t, self.view().block(self.get(q))))
            }
            _ => false,
        }
    }
}

impl<R: BlockReader + ?Sized> TransformRules for R {}
