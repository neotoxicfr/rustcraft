//! Full-screen effects (`post_effect/<id>.json`): reading, with the refusals of the game. An effect with one
//! wrong field does not exist at all.

use std::collections::BTreeMap;

use rc_assets::source::{read_id, read_int};
use serde_json::{Map, Value};

use crate::{Program, Stage};

#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// Images that belong to the effect; the other images its passes name come from the game.
    pub targets: BTreeMap<String, Target>,
    pub passes: Vec<Pass>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// `None`: size of the screen.
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// Keeps its content from one frame to the next.
    pub persistent: bool,
    /// ARGB.
    pub clear_color: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    /// Identifiers of the two programs.
    pub vertex: String,
    pub fragment: String,
    pub inputs: Vec<Input>,
    /// Image the pass draws into.
    pub output: String,
    /// Values of each uniform block, in order. Their own names have no effect.
    pub uniforms: BTreeMap<String, Vec<Uniform>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    /// Name in the program, without its `Sampler` ending; never twice in a pass.
    pub sampler: String,
    pub source: InputSource,
    pub bilinear: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputSource {
    /// File `textures/effect/<path>.png`.
    Texture {
        location: String,
        width: i32,
        height: i32,
    },
    Target {
        id: String,
        depth: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Uniform {
    Int(i32),
    IVec3([i32; 3]),
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    /// Row after row.
    Mat4([f32; 16]),
}

type Object = Map<String, Value>;

impl Chain {
    pub(crate) fn parse(text: &str) -> Option<Chain> {
        let json: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()?;
        let o = json.as_object()?;
        let mut targets = BTreeMap::new();
        if let Some(list) = field(o, "targets") {
            for (id, target) in list.as_object()? {
                // The same image written with and without its namespace: refused.
                if targets.insert(rc_assets::source::parse_id(id)?, Target::read(target)?).is_some() {
                    return None;
                }
            }
        }
        Some(Chain { targets, passes: optional(o, "passes", Vec::new(), |v| list(v, Pass::read))? })
    }
}

impl Target {
    fn read(v: &Value) -> Option<Target> {
        let o = v.as_object()?;
        Some(Target {
            width: optional(o, "width", None, |v| size(v).map(Some))?,
            height: optional(o, "height", None, |v| size(v).map(Some))?,
            persistent: optional(o, "persistent", false, Value::as_bool)?,
            clear_color: optional(o, "clear_color", 0, color)?,
        })
    }
}

impl Pass {
    pub fn programs(&self) -> [Program; 2] {
        [(&self.vertex, Stage::Vertex), (&self.fragment, Stage::Fragment)]
            .map(|(id, stage)| Program { id: id.clone(), stage })
    }

    fn read(v: &Value) -> Option<Pass> {
        let o = v.as_object()?;
        let inputs = optional(o, "inputs", Vec::new(), |v| list(v, Input::read))?;
        let mut samplers: Vec<&str> = inputs.iter().map(|i| i.sampler.as_str()).collect();
        samplers.sort_unstable();
        if samplers.windows(2).any(|w| w[0] == w[1]) {
            return None;
        }
        Some(Pass {
            vertex: read_id(field(o, "vertex_shader"))?,
            fragment: read_id(field(o, "fragment_shader"))?,
            inputs,
            output: read_id(field(o, "output"))?,
            uniforms: optional(o, "uniforms", BTreeMap::new(), |v| {
                v.as_object()?.iter().map(|(name, values)| Some((name.clone(), list(values, Uniform::read)?))).collect()
            })?,
        })
    }
}

impl Input {
    /// Read both ways, as a texture and as an image; refused if neither or both fit.
    fn read(v: &Value) -> Option<Input> {
        let o = v.as_object()?;
        let sampler = field(o, "sampler_name")?.as_str()?.to_owned();
        let bilinear = optional(o, "bilinear", false, Value::as_bool)?;
        let texture = || {
            Some(InputSource::Texture {
                location: read_id(field(o, "location"))?,
                width: size(field(o, "width")?)?,
                height: size(field(o, "height")?)?,
            })
        };
        let target = || {
            Some(InputSource::Target {
                id: read_id(field(o, "target"))?,
                depth: optional(o, "use_depth_buffer", false, Value::as_bool)?,
            })
        };
        let source = match (texture(), target()) {
            (Some(one), None) | (None, Some(one)) => one,
            _ => return None,
        };
        Some(Input { sampler, source, bilinear })
    }
}

impl Uniform {
    fn read(v: &Value) -> Option<Uniform> {
        let o = v.as_object()?;
        let value = field(o, "value")?;
        Some(match field(o, "type")?.as_str()? {
            "int" => Uniform::Int(read_int(value)?),
            "ivec3" => Uniform::IVec3(array(value, read_int)?),
            "float" => Uniform::Float(float(value)?),
            "vec2" => Uniform::Vec2(array(value, float)?),
            "vec3" => Uniform::Vec3(array(value, float)?),
            "vec4" => Uniform::Vec4(array(value, float)?),
            "matrix4x4" => Uniform::Mat4(array(value, float)?),
            _ => return None,
        })
    }
}

/// A `null` counts as absent.
fn field<'a>(o: &'a Object, name: &str) -> Option<&'a Value> {
    o.get(name).filter(|v| !v.is_null())
}

/// Absent: `default`; present but wrong: `None`, the effect is refused.
fn optional<'a, T>(o: &'a Object, name: &str, default: T, read: impl FnOnce(&'a Value) -> Option<T>) -> Option<T> {
    field(o, name).map_or(Some(default), read)
}

fn list<T>(v: &Value, read: impl Fn(&Value) -> Option<T>) -> Option<Vec<T>> {
    v.as_array()?.iter().map(read).collect()
}

fn array<T, const N: usize>(v: &Value, read: impl Fn(&Value) -> Option<T>) -> Option<[T; N]> {
    list(v, read)?.try_into().ok()
}

fn float(v: &Value) -> Option<f32> {
    v.as_f64().map(|x| x as f32)
}

fn size(v: &Value) -> Option<i32> {
    read_int(v).filter(|&n| n > 0)
}

/// Whole ARGB number, or red, green, blue, alpha from 0 to 1.
fn color(v: &Value) -> Option<i32> {
    read_int(v).or_else(|| {
        let [r, g, b, a] = array(v, float)?.map(|c: f32| (c * 255.0).floor() as i32 & 0xff);
        Some(a << 24 | r << 16 | g << 8 | b)
    })
}
