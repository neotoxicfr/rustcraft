//! Value and height providers, block predicates, rule tests, state providers
//! (`generation-decoration.md` § 3.5, 3.6, 4).

use std::fmt::Display;
use std::ops::RangeInclusive;

use hashbrown::HashMap;

use crate::Error;
use crate::decor_blocks::{BlockId, BlockSet, Blocks, Dir, Prop, State};
use crate::decor_data::DecorData;
use crate::decor_region::{Hm, Region};
use crate::decor_rng::DecoRng;
use crate::decor_rules;
use crate::json::Json;
use crate::noise::{NoiseStack, NormalNoise};
use crate::rng::Rng;

fn bad(w: impl Into<String>) -> Error {
    Error::Format(w.into())
}

fn ty(j: &Json) -> Option<&str> {
    j.get("type").and_then(Json::as_str).map(|t| t.strip_prefix("minecraft:").unwrap_or(t))
}

pub fn get_i32(j: &Json, k: &str) -> Result<i32, Error> {
    j.get(k).and_then(Json::as_i32).ok_or_else(|| bad(format!("integer {k}")))
}

pub fn get_f32(j: &Json, k: &str) -> Result<f32, Error> {
    j.get(k).and_then(Json::as_f32).ok_or_else(|| bad(format!("float {k}")))
}

pub fn get_bool(j: &Json, k: &str) -> Result<bool, Error> {
    j.get(k).and_then(Json::as_bool).ok_or_else(|| bad(format!("boolean {k}")))
}

/// Optional field: its default when it is not written. Written wrong, it is refused, like by the
/// game (never replaced by the default).
pub(crate) fn optional<T>(j: &Json, k: &str, default: T, read: impl Fn(&Json) -> Option<T>) -> Result<T, Error> {
    match j.get(k) {
        None | Some(Json::Null) => Ok(default),
        Some(v) => read(v).ok_or_else(|| bad(format!("value of {k}"))),
    }
}

pub fn opt_f32(j: &Json, k: &str, d: f32) -> Result<f32, Error> {
    optional(j, k, d, Json::as_f32)
}

pub fn opt_f64(j: &Json, k: &str, d: f64) -> Result<f64, Error> {
    optional(j, k, d, Json::as_f64)
}

pub fn opt_i32(j: &Json, k: &str, d: i32) -> Result<i32, Error> {
    optional(j, k, d, Json::as_i32)
}

pub fn opt_bool(j: &Json, k: &str, d: bool) -> Result<bool, Error> {
    optional(j, k, d, Json::as_bool)
}

/// The value read for the field `k`, refused outside the bounds the game gives that field.
pub fn within<T: PartialOrd + Display>(k: &str, v: Result<T, Error>, bounds: RangeInclusive<T>) -> Result<T, Error> {
    let v = v?;
    if bounds.contains(&v) {
        Ok(v)
    } else {
        Err(bad(format!("{k}: {v} out of {}..={}", bounds.start(), bounds.end())))
    }
}

pub fn i32_in(j: &Json, k: &str, lo: i32, hi: i32) -> Result<i32, Error> {
    within(k, get_i32(j, k), lo..=hi)
}

/// Probability, from 0 to 1.
pub fn chance(j: &Json, k: &str) -> Result<f32, Error> {
    within(k, get_f32(j, k), 0.0..=1.0)
}

pub fn opt_chance(j: &Json, k: &str, d: f32) -> Result<f32, Error> {
    within(k, opt_f32(j, k, d), 0.0..=1.0)
}

/// Weight of an entry of a weighted list.
pub fn weight(entry: &Json) -> Result<i32, Error> {
    i32_in(entry, "weight", 0, i32::MAX)
}

pub fn vec3(j: Option<&Json>) -> Result<[i32; 3], Error> {
    match j {
        None => Ok([0; 3]),
        Some(a) => {
            let a = a.as_array().ok_or_else(|| bad("vector"))?;
            if a.len() != 3 {
                return Err(bad("3-component vector"));
            }
            Ok([
                a[0].as_i32().ok_or_else(|| bad("vector"))?,
                a[1].as_i32().ok_or_else(|| bad("vector"))?,
                a[2].as_i32().ok_or_else(|| bad("vector"))?,
            ])
        }
    }
}

// ---------------------------------------------------------------- Weighted list

/// Weighted choice: `next_int(total)` then first cumulative sum that exceeds it.
#[derive(Debug, Clone)]
pub struct Weighted<T> {
    pub items: Vec<(T, i32)>,
    pub total: i32,
}

impl<T> Weighted<T> {
    pub fn new(items: Vec<(T, i32)>) -> Self {
        let total = items.iter().map(|i| i.1).sum();
        Weighted { items, total }
    }

    /// The entries of a definition: their total weight must stay an integer.
    pub fn read(items: Vec<(T, i32)>) -> Result<Self, Error> {
        let total: i64 = items.iter().map(|i| i64::from(i.1)).sum();
        if total > i64::from(i32::MAX) {
            return Err(bad("weights too large"));
        }
        Ok(Self::new(items))
    }

    /// Same, where the game refuses a list nothing can be drawn from.
    pub fn read_drawable(items: Vec<(T, i32)>) -> Result<Self, Error> {
        let list = Self::read(items)?;
        if list.total == 0 { Err(bad("weighted list without any entry to draw")) } else { Ok(list) }
    }

    pub fn pick(&self, r: &mut DecoRng) -> Option<&T> {
        if self.total <= 0 {
            return None;
        }
        let mut t = r.next_int_bounded(self.total);
        for (v, w) in &self.items {
            t -= *w;
            if t < 0 {
                return Some(v);
            }
        }
        None
    }
}

// ---------------------------------------------------------------- Integers

#[derive(Debug, Clone)]
pub enum IntP {
    Const(i32),
    Uniform(i32, i32),
    Biased(i32, i32),
    VeryBiased(i32, i32),
    Clamped(Box<IntP>, i32, i32),
    ClampedNormal { mean: f32, dev: f32, min: i32, max: i32 },
    Weighted(Weighted<IntP>),
    Trapezoid { min: i32, max: i32, plateau: i32 },
}

impl IntP {
    pub fn parse(j: &Json) -> Result<IntP, Error> {
        if let Some(v) = j.as_i32() {
            return Ok(IntP::Const(v));
        }
        let t = ty(j).ok_or_else(|| bad("integer provider"))?;
        // Bounds in the wrong order would leave no value to draw: refused.
        let span = |lo: &str, hi: &str| -> Result<(i32, i32), Error> {
            let (min, max) = (get_i32(j, lo)?, get_i32(j, hi)?);
            if max < min { Err(bad(format!("{hi} {max} below {lo} {min}"))) } else { Ok((min, max)) }
        };
        let bounds = || span("min_inclusive", "max_inclusive");
        Ok(match t {
            "constant" => IntP::Const(get_i32(j, "value")?),
            "uniform" => bounds().map(|(min, max)| IntP::Uniform(min, max))?,
            "biased_to_bottom" => bounds().map(|(min, max)| IntP::Biased(min, max))?,
            "very_biased_to_bottom" => bounds().map(|(min, max)| IntP::VeryBiased(min, max))?,
            "clamped" => {
                let (min, max) = bounds()?;
                IntP::Clamped(Box::new(IntP::parse(j.get("source").ok_or_else(|| bad("source"))?)?), min, max)
            }
            "clamped_normal" => {
                let (min, max) = bounds()?;
                IntP::ClampedNormal { mean: get_f32(j, "mean")?, dev: get_f32(j, "deviation")?, min, max }
            }
            "weighted_list" => {
                let mut items = Vec::new();
                for e in j.get("distribution").and_then(Json::as_array).ok_or_else(|| bad("distribution"))? {
                    items.push((IntP::parse(e.get("data").ok_or_else(|| bad("data"))?)?, weight(e)?));
                }
                IntP::Weighted(Weighted::read_drawable(items)?)
            }
            "trapezoid" => {
                let ((min, max), plateau) = (span("min", "max")?, get_i32(j, "plateau")?);
                if plateau > max.wrapping_sub(min) {
                    return Err(bad("plateau wider than the span"));
                }
                IntP::Trapezoid { min, max, plateau }
            }
            t => return Err(bad(format!("integer provider {t}"))),
        })
    }

    /// Field `k`, whose values must all stay in `min..=max`: the game refuses the others at load.
    pub fn field(j: &Json, k: &str, min: i32, max: i32) -> Result<IntP, Error> {
        let p = IntP::parse(j.get(k).ok_or_else(|| bad(k.to_owned()))?)?;
        if p.min_value() < min || p.max_value() > max {
            return Err(bad(format!("{k} out of {min}..={max}")));
        }
        Ok(p)
    }

    pub fn sample(&self, r: &mut DecoRng) -> i32 {
        match self {
            IntP::Const(v) => *v,
            IntP::Uniform(a, b) => r.between(*a, *b),
            IntP::Biased(a, b) => {
                let k = r.next_int_bounded(b - a + 1) + 1;
                a + r.next_int_bounded(k)
            }
            IntP::VeryBiased(a, b) => {
                let k = r.next_int_bounded(b - a + 1) + 1;
                let k = r.next_int_bounded(k) + 1;
                a + r.next_int_bounded(k)
            }
            IntP::Clamped(s, a, b) => s.sample(r).clamp(*a, *b),
            IntP::ClampedNormal { mean, dev, min, max } => {
                let v = mean + r.next_gaussian() as f32 * dev;
                jclamp_f(v, *min as f32, *max as f32) as i32
            }
            IntP::Weighted(w) => match w.pick(r) {
                Some(p) => p.clone_sample(r),
                None => 0,
            },
            IntP::Trapezoid { min, max, plateau } => {
                if *plateau == 0 && *max == -*min {
                    let a = r.next_int_bounded(max + 1);
                    return a - r.next_int_bounded(max + 1);
                }
                let range = max - min;
                if *plateau == range {
                    return r.between(*min, *max);
                }
                let ps = (range - plateau) / 2;
                let pe = range - ps;
                let a = r.between(0, pe);
                min + a + r.between(0, ps)
            }
        }
    }

    fn clone_sample(&self, r: &mut DecoRng) -> i32 {
        self.sample(r)
    }

    pub fn min_value(&self) -> i32 {
        match self {
            IntP::Const(v) => *v,
            IntP::Uniform(a, _) | IntP::Biased(a, _) | IntP::VeryBiased(a, _) => *a,
            IntP::Clamped(s, a, _) => (*a).max(s.min_value()),
            IntP::ClampedNormal { min, .. } => *min,
            IntP::Weighted(w) => w.items.iter().map(|i| i.0.min_value()).min().unwrap_or(0),
            IntP::Trapezoid { min, .. } => *min,
        }
    }

    pub fn max_value(&self) -> i32 {
        match self {
            IntP::Const(v) => *v,
            IntP::Uniform(_, b) | IntP::Biased(_, b) | IntP::VeryBiased(_, b) => *b,
            IntP::Clamped(s, _, b) => (*b).min(s.max_value()),
            IntP::ClampedNormal { max, .. } => *max,
            IntP::Weighted(w) => w.items.iter().map(|i| i.0.max_value()).max().unwrap_or(0),
            IntP::Trapezoid { max, .. } => *max,
        }
    }
}

/// The bound of a float value (NaN kept as in Java: comparison false → value).
#[inline]
pub fn jclamp_f(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

#[inline]
pub fn jclamp_d(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

// ---------------------------------------------------------------- Floats

#[derive(Debug, Clone)]
pub enum FloatP {
    Const(f32),
    Uniform(f32, f32),
    ClampedNormal { mean: f32, dev: f32, min: f32, max: f32 },
    Trapezoid { min: f32, max: f32, plateau: f32 },
}

impl FloatP {
    pub fn parse(j: &Json) -> Result<FloatP, Error> {
        if let Some(v) = j.as_f32() {
            return Ok(FloatP::Const(v));
        }
        let t = ty(j).ok_or_else(|| bad("float provider"))?;
        let span = || -> Result<(f32, f32), Error> {
            let (min, max) = (get_f32(j, "min")?, get_f32(j, "max")?);
            if max < min { Err(bad(format!("max {max} below min {min}"))) } else { Ok((min, max)) }
        };
        Ok(match t {
            "constant" => FloatP::Const(get_f32(j, "value")?),
            "uniform" => {
                let (min, max) = (get_f32(j, "min_inclusive")?, get_f32(j, "max_exclusive")?);
                if max <= min {
                    return Err(bad(format!("max_exclusive {max} not above min_inclusive {min}")));
                }
                FloatP::Uniform(min, max)
            }
            "clamped_normal" => {
                let (min, max) = span()?;
                FloatP::ClampedNormal { mean: get_f32(j, "mean")?, dev: get_f32(j, "deviation")?, min, max }
            }
            "trapezoid" => {
                let ((min, max), plateau) = (span()?, get_f32(j, "plateau")?);
                if plateau > max - min {
                    return Err(bad("plateau wider than the span"));
                }
                FloatP::Trapezoid { min, max, plateau }
            }
            t => return Err(bad(format!("float provider {t}"))),
        })
    }

    /// Field `k`, whose values must all stay in `min..=max`: the game refuses the others at load.
    pub fn field(j: &Json, k: &str, min: f32, max: f32) -> Result<FloatP, Error> {
        let p = FloatP::parse(j.get(k).ok_or_else(|| bad(k.to_owned()))?)?;
        if p.min_value() < min || p.max_value() > max {
            return Err(bad(format!("{k} out of {min}..={max}")));
        }
        Ok(p)
    }

    pub fn sample(&self, r: &mut DecoRng) -> f32 {
        match self {
            FloatP::Const(v) => *v,
            FloatP::Uniform(a, b) => r.next_float() * (b - a) + a,
            FloatP::ClampedNormal { mean, dev, min, max } => {
                jclamp_f(mean + r.next_gaussian() as f32 * dev, *min, *max)
            }
            FloatP::Trapezoid { min, max, plateau } => {
                let range = max - min;
                let ps = (range - plateau) / 2.0;
                let pe = range - ps;
                let a = r.next_float() * pe;
                min + a + r.next_float() * ps
            }
        }
    }

    pub fn min_value(&self) -> f32 {
        match self {
            FloatP::Const(v) => *v,
            FloatP::Uniform(a, _) => *a,
            FloatP::ClampedNormal { min, .. } => *min,
            FloatP::Trapezoid { min, .. } => *min,
        }
    }

    pub fn max_value(&self) -> f32 {
        match self {
            FloatP::Const(v) => *v,
            FloatP::Uniform(_, b) => *b,
            FloatP::ClampedNormal { max, .. } | FloatP::Trapezoid { max, .. } => *max,
        }
    }
}

// ---------------------------------------------------------------- Heights

#[derive(Debug, Clone, Copy)]
pub enum Anchor {
    Absolute(i32),
    AboveBottom(i32),
    BelowTop(i32),
    SeaLevel(i32),
}

/// Generation context (min y and generation depth, sea level).
#[derive(Debug, Clone, Copy)]
pub struct GenCtx {
    pub min_y: i32,
    pub depth: i32,
    pub sea_level: i32,
}

impl Anchor {
    pub fn parse(j: &Json) -> Result<Anchor, Error> {
        // Heights a dimension can have.
        let at = |k: &str| j.get(k).and_then(Json::as_i32).filter(|v| (-2032..=2031).contains(v));
        if let Some(v) = at("absolute") {
            Ok(Anchor::Absolute(v))
        } else if let Some(v) = at("above_bottom") {
            Ok(Anchor::AboveBottom(v))
        } else if let Some(v) = at("below_top") {
            Ok(Anchor::BelowTop(v))
        } else if let Some(v) = at("relative_to_sea_level") {
            Ok(Anchor::SeaLevel(v))
        } else {
            Err(bad("vertical anchor"))
        }
    }

    pub fn resolve(self, c: GenCtx) -> i32 {
        match self {
            Anchor::Absolute(v) => v,
            Anchor::AboveBottom(o) => c.min_y + o,
            Anchor::BelowTop(o) => c.min_y + c.depth - 1 - o,
            Anchor::SeaLevel(o) => c.sea_level + o,
        }
    }
}

#[derive(Debug, Clone)]
pub enum HeightP {
    Const(Anchor),
    Uniform(Anchor, Anchor),
    Biased(Anchor, Anchor, i32),
    VeryBiased(Anchor, Anchor, i32),
    Trapezoid(Anchor, Anchor, i32),
    Weighted(Weighted<HeightP>),
}

impl HeightP {
    pub fn parse(j: &Json) -> Result<HeightP, Error> {
        let Some(t) = ty(j) else { return Ok(HeightP::Const(Anchor::parse(j)?)) };
        let a = |k: &str| Anchor::parse(j.get(k).ok_or_else(|| bad(k.to_owned()))?);
        let inner = || within("inner", opt_i32(j, "inner", 1), 1..=i32::MAX);
        Ok(match t {
            "constant" => HeightP::Const(a("value")?),
            "uniform" => HeightP::Uniform(a("min_inclusive")?, a("max_inclusive")?),
            "biased_to_bottom" => HeightP::Biased(a("min_inclusive")?, a("max_inclusive")?, inner()?),
            "very_biased_to_bottom" => HeightP::VeryBiased(a("min_inclusive")?, a("max_inclusive")?, inner()?),
            "trapezoid" => HeightP::Trapezoid(a("min_inclusive")?, a("max_inclusive")?, opt_i32(j, "plateau", 0)?),
            "weighted_list" => {
                let mut items = Vec::new();
                for e in j.get("distribution").and_then(Json::as_array).ok_or_else(|| bad("distribution"))? {
                    items.push((HeightP::parse(e.get("data").ok_or_else(|| bad("data"))?)?, weight(e)?));
                }
                HeightP::Weighted(Weighted::read_drawable(items)?)
            }
            t => return Err(bad(format!("height provider {t}"))),
        })
    }

    pub fn sample(&self, r: &mut DecoRng, c: GenCtx) -> i32 {
        match self {
            HeightP::Const(a) => a.resolve(c),
            HeightP::Uniform(a, b) => {
                let (lo, hi) = (a.resolve(c), b.resolve(c));
                if lo > hi { lo } else { r.between(lo, hi) }
            }
            HeightP::Biased(a, b, inner) => {
                let (lo, hi) = (a.resolve(c), b.resolve(c));
                if hi - lo - inner < 0 {
                    return lo;
                }
                let k = r.next_int_bounded(hi - lo - inner + 1);
                r.next_int_bounded(k + inner) + lo
            }
            HeightP::VeryBiased(a, b, inner) => {
                let (lo, hi) = (a.resolve(c), b.resolve(c));
                if hi - lo - inner < 0 {
                    return lo;
                }
                let between =
                    |r: &mut DecoRng, u: i32, v: i32| if u >= v { u } else { u + r.next_int_bounded(v - u + 1) };
                let x = between(r, lo + inner, hi);
                let y = between(r, lo, x - 1);
                between(r, lo, y - 1 + inner)
            }
            HeightP::Trapezoid(a, b, plateau) => {
                let (lo, hi) = (a.resolve(c), b.resolve(c));
                if lo > hi {
                    return lo;
                }
                let range = hi - lo;
                if *plateau >= range {
                    return r.between(lo, hi);
                }
                let ps = (range - plateau) / 2;
                let pe = range - ps;
                let x = r.between(0, pe);
                lo + x + r.between(0, ps)
            }
            HeightP::Weighted(w) => match w.pick(r) {
                Some(h) => h.sample(r, c),
                None => c.min_y,
            },
        }
    }
}

// ---------------------------------------------------------------- Block sets

/// Ordered set of blocks (list or tag resolved in order).
#[derive(Debug, Clone, Default)]
pub struct Blockset {
    pub set: BlockSet,
    pub list: Vec<BlockId>,
}

impl Blockset {
    #[inline]
    pub fn contains(&self, b: BlockId) -> bool {
        self.set.contains(b)
    }

    pub fn parse(j: &Json, b: &Blocks) -> Result<Blockset, Error> {
        let mut out = Blockset::default();
        let add = |name: &str, out: &mut Blockset| -> Result<(), Error> {
            if let Some(t) = name.strip_prefix('#') {
                for &x in b.tag_list(t).ok_or_else(|| Error::Missing(format!("tag {t}")))? {
                    if !out.set.contains(x) {
                        out.set.insert(x);
                        out.list.push(x);
                    }
                }
            } else {
                let x = b.block_id(name).ok_or_else(|| Error::Missing(format!("block {name}")))?;
                if !out.set.contains(x) {
                    out.set.insert(x);
                    out.list.push(x);
                }
            }
            Ok(())
        };
        match j {
            Json::Str(s) => add(s, &mut out)?,
            Json::Arr(a) => {
                for e in a {
                    // Blocks only: a tag stands alone, never in a list.
                    let name = e.as_str().filter(|n| !n.starts_with('#')).ok_or_else(|| bad("block list"))?;
                    add(name, &mut out)?;
                }
            }
            _ => return Err(bad("block set")),
        }
        Ok(out)
    }
}

/// Bits of [`fluid_bits`] of a source.
pub const SOURCES: u8 = 1 | 4;

/// Fluids: bits 1 source water, 2 flowing water, 4 source lava, 8 flowing lava, 16 none.
pub fn fluid_bits(b: &Blocks, s: State) -> u8 {
    match (b.fluid(s), b.is_source(s)) {
        (1, true) => 1,
        (1, false) => 2,
        (2, true) => 4,
        (2, false) => 8,
        _ => 16,
    }
}

pub fn parse_fluids(j: &Json, b: &Blocks) -> Result<u8, Error> {
    let one = |n: &str| -> Result<u8, Error> {
        if let Some(t) = n.strip_prefix('#') {
            return b.fluid_tag(t).ok_or_else(|| Error::Missing(format!("fluid tag {t}")));
        }
        Ok(match n.strip_prefix("minecraft:").unwrap_or(n) {
            "water" => 1 | 2,
            "lava" => 4 | 8,
            "empty" => 16,
            x => return Err(bad(format!("fluid {x}"))),
        })
    };
    match j {
        Json::Str(s) => one(s),
        Json::Arr(a) => {
            let mut m = 0;
            for e in a {
                m |= one(e.as_str().ok_or_else(|| bad("fluid"))?)?;
            }
            Ok(m)
        }
        _ => Err(bad("fluids")),
    }
}

/// Fluids of a predicate: those of its set whose state has the properties asked.
fn fluids_asked(j: &Json, b: &Blocks) -> Result<u8, Error> {
    let mut asked = parse_fluids(j.get("fluids").ok_or_else(|| bad("fluids"))?, b)?;
    if let Some(state) = j.get("state") {
        // Only the property the game's own data asks for.
        let Json::Obj(asks) = state else { return Err(bad("state")) };
        for (name, value) in asks.iter() {
            asked &= match (name, value.as_str()) {
                ("source", Some("true")) => SOURCES,
                ("source", Some("false")) => 2 | 8,
                _ => return Err(bad(format!("fluid property {name}"))),
            };
        }
    }
    Ok(asked)
}

// ---------------------------------------------------------------- Block predicates

#[derive(Debug, Clone)]
pub enum Pred {
    True,
    Blocks([i32; 3], Blockset),
    Tag([i32; 3], u16),
    Fluids([i32; 3], u8),
    Biomes(Vec<u16>),
    Sturdy([i32; 3], Dir),
    Solid([i32; 3]),
    Replaceable([i32; 3]),
    Survive([i32; 3], State),
    InWorld([i32; 3]),
    Height(Anchor, Anchor),
    Volume([i32; 3], [i32; 3], Box<Pred>),
    /// Under the height map, at the position itself.
    BelowHeightmap(Hm),
    All(Vec<Pred>),
    Any(Vec<Pred>),
    Not(Box<Pred>),
}

pub struct ParseCtx<'a> {
    pub b: &'a Blocks,
    pub data: &'a DecorData,
    pub biome_index: &'a HashMap<String, u16>,
    pub providers: HashMap<String, Provider>,
    /// Named providers being read, outermost first: one that refers back to itself is a cycle.
    pub resolving: Vec<String>,
}

/// Block tag of a field that names it (no `#`). `None`: a tag no pack defines, which the game reads
/// and finds nothing in.
fn tag_field(j: &Json, k: &str, b: &Blocks) -> Result<Option<u16>, Error> {
    let name = j.get(k).and_then(Json::as_str).filter(|n| !n.starts_with('#')).ok_or_else(|| bad(k.to_owned()))?;
    Ok(b.tag(name))
}

/// Offset from the tested position, 16 blocks at most on each axis.
fn offset(j: Option<&Json>) -> Result<[i32; 3], Error> {
    let o = vec3(j)?;
    if o.iter().all(|c| (-16..=16).contains(c)) { Ok(o) } else { Err(bad("offset beyond 16 blocks")) }
}

/// Biomes of a set: one, a list, or a tag. Those the generator does not hold never match.
fn biome_set(j: Option<&Json>, c: &ParseCtx) -> Result<Vec<u16>, Error> {
    let mut names = Vec::new();
    let one = |n: &str| match n.starts_with('#') {
        false if c.data.raw("biome", &crate::data::full_id(n)).is_some() => Ok(crate::data::full_id(n)),
        _ => Err(Error::Missing(format!("biome {n}"))),
    };
    match j {
        Some(Json::Str(s)) if s.starts_with('#') => {
            names = c.data.biomes_tagged(&s[1..]).ok_or_else(|| Error::Missing(format!("biome tag {s}")))?;
        }
        Some(Json::Str(s)) => names.push(one(s)?),
        Some(Json::Arr(a)) => {
            for n in a {
                names.push(one(n.as_str().ok_or_else(|| bad("biomes"))?)?);
            }
        }
        _ => return Err(bad("biomes")),
    }
    Ok(names.iter().filter_map(|n| c.biome_index.get(n.as_str()).copied()).collect())
}

impl Pred {
    pub fn parse(j: &Json, c: &ParseCtx) -> Result<Pred, Error> {
        let b = c.b;
        let t = ty(j).ok_or_else(|| bad("predicate without type"))?;
        let off = || offset(j.get("offset"));
        let list = |k: &str| -> Result<Vec<Pred>, Error> {
            j.get(k)
                .and_then(Json::as_array)
                .ok_or_else(|| bad(k.to_owned()))?
                .iter()
                .map(|p| Pred::parse(p, c))
                .collect()
        };
        Ok(match t {
            // "Unobstructed": the game tests the entities in the cell itself (the offset is read
            // but never applied) and the generation region has no entity: always true.
            "true" => Pred::True,
            "unobstructed" => vec3(j.get("offset")).map(|_| Pred::True)?,
            "matching_blocks" => {
                Pred::Blocks(off()?, Blockset::parse(j.get("blocks").ok_or_else(|| bad("blocks"))?, b)?)
            }
            "matching_block_tag" => match (off()?, tag_field(j, "tag", b)?) {
                (o, Some(tag)) => Pred::Tag(o, tag),
                (_, None) => Pred::Any(Vec::new()),
            },
            "matching_fluids" => Pred::Fluids(off()?, fluids_asked(j, b)?),
            "matching_biomes" => Pred::Biomes(biome_set(j.get("biomes"), c)?),
            "has_sturdy_face" => Pred::Sturdy(
                off()?,
                Dir::from_name(j.get("direction").and_then(Json::as_str).ok_or_else(|| bad("direction"))?)
                    .ok_or_else(|| bad("direction"))?,
            ),
            "solid" => Pred::Solid(off()?),
            "replaceable" => Pred::Replaceable(off()?),
            "would_survive" => Pred::Survive(off()?, b.parse_state(j.get("state").ok_or_else(|| bad("state"))?)?),
            "inside_world_bounds" => Pred::InWorld(off()?),
            "height_range" => Pred::Height(
                Anchor::parse(j.get("min_inclusive").ok_or_else(|| bad("min"))?)?,
                Anchor::parse(j.get("max_inclusive").ok_or_else(|| bad("max"))?)?,
            ),
            "volume_match" => {
                let corner = |k: &str| offset(Some(j.get(k).ok_or_else(|| bad(k.to_owned()))?));
                let (min, max) = (corner("min")?, corner("max")?);
                if (0..3).any(|i| min[i] > max[i]) {
                    return Err(bad("volume_match: min above max"));
                }
                Pred::Volume(min, max, Box::new(Pred::parse(j.get("match").ok_or_else(|| bad("match"))?, c)?))
            }
            "below_heightmap" => Pred::BelowHeightmap(
                j.get("heightmap").and_then(Json::as_str).and_then(Hm::from_name).ok_or_else(|| bad("heightmap"))?,
            ),
            "all_of" => Pred::All(list("predicates")?),
            "any_of" => Pred::Any(list("predicates")?),
            "not" => Pred::Not(Box::new(Pred::parse(j.get("predicate").ok_or_else(|| bad("predicate"))?, c)?)),
            t => return Err(bad(format!("predicate {t}"))),
        })
    }

    pub fn test(&self, r: &Region, p: [i32; 3]) -> bool {
        let b = r.b;
        let at = |o: &[i32; 3]| r.get(p[0] + o[0], p[1] + o[1], p[2] + o[2]);
        match self {
            Pred::True => true,
            Pred::Blocks(o, set) => set.contains(b.block(at(o))),
            Pred::Tag(o, t) => b.in_tag(at(o), *t),
            Pred::Fluids(o, m) => fluid_bits(b, at(o)) & m != 0,
            Pred::Biomes(v) => {
                let bi = r.biome(p[0], p[1], p[2]);
                v.contains(&bi)
            }
            Pred::Sturdy(o, d) => b.sturdy(at(o), *d),
            Pred::Solid(o) => b.legacy_solid(at(o)),
            Pred::Replaceable(o) => b.replaceable(at(o)),
            Pred::Survive(o, s) => decor_rules::can_survive(r, *s, [p[0] + o[0], p[1] + o[1], p[2] + o[2]]),
            Pred::InWorld(o) => !r.outside_height(p[1] + o[1]),
            Pred::BelowHeightmap(h) => p[1] < r.height_at(*h, p[0], p[2]),
            Pred::Height(lo, hi) => {
                let c = r.gen_ctx();
                p[1] >= lo.resolve(c) && p[1] <= hi.resolve(c)
            }
            Pred::Volume(mn, mx, m) => {
                for ox in mn[0]..=mx[0] {
                    for oz in mn[2]..=mx[2] {
                        for oy in mn[1]..=mx[1] {
                            if !m.test(r, [p[0] + ox, p[1] + oy, p[2] + oz]) {
                                return false;
                            }
                        }
                    }
                }
                true
            }
            Pred::All(v) => v.iter().all(|x| x.test(r, p)),
            Pred::Any(v) => v.iter().any(|x| x.test(r, p)),
            Pred::Not(x) => !x.test(r, p),
        }
    }
}

// ---------------------------------------------------------------- Rule tests

#[derive(Debug, Clone)]
pub enum Rule {
    Always,
    Block(BlockId),
    State(State),
    Tag(u16),
    RandomBlock(BlockId, f32),
    RandomState(State, f32),
    Height(i32, i32),
    All(Vec<Rule>),
    Any(Vec<Rule>),
    Not(Box<Rule>),
}

impl Rule {
    pub fn parse(j: &Json, b: &Blocks) -> Result<Rule, Error> {
        let t = j.get("predicate_type").and_then(Json::as_str).ok_or_else(|| bad("rule test"))?;
        let t = t.strip_prefix("minecraft:").unwrap_or(t);
        let block = |k: &str| -> Result<BlockId, Error> {
            let n = j.get(k).and_then(Json::as_str).ok_or_else(|| bad(k.to_owned()))?;
            b.block_id(n).ok_or_else(|| Error::Missing(format!("block {n}")))
        };
        let list = |k: &str| -> Result<Vec<Rule>, Error> {
            j.get(k)
                .and_then(Json::as_array)
                .ok_or_else(|| bad(k.to_owned()))?
                .iter()
                .map(|x| Rule::parse(x, b))
                .collect()
        };
        Ok(match t {
            "always_true" => Rule::Always,
            "block_match" => Rule::Block(block("block")?),
            "blockstate_match" => Rule::State(b.parse_state(j.get("block_state").ok_or_else(|| bad("block_state"))?)?),
            "tag_match" => tag_field(j, "tag", b)?.map_or(Rule::Any(Vec::new()), Rule::Tag),
            "random_block_match" => Rule::RandomBlock(block("block")?, get_f32(j, "probability")?),
            "random_blockstate_match" => Rule::RandomState(
                b.parse_state(j.get("block_state").ok_or_else(|| bad("block_state"))?)?,
                get_f32(j, "probability")?,
            ),
            "height_match" => Rule::Height(get_i32(j, "min_inclusive")?, get_i32(j, "max_inclusive")?),
            "all_of" => Rule::All(list("rules")?),
            "any_of" => Rule::Any(list("rules")?),
            "not" => Rule::Not(Box::new(Rule::parse(j.get("rule").ok_or_else(|| bad("rule"))?, b)?)),
            t => return Err(bad(format!("rule test {t}"))),
        })
    }

    #[inline]
    pub fn test(&self, b: &Blocks, s: State, y: i32, r: &mut DecoRng) -> bool {
        match self {
            Rule::Always => true,
            Rule::Block(x) => b.is(s, *x),
            Rule::State(x) => s == *x,
            Rule::Tag(t) => b.in_tag(s, *t),
            Rule::RandomBlock(x, p) => b.is(s, *x) && r.next_float() < *p,
            Rule::RandomState(x, p) => s == *x && r.next_float() < *p,
            Rule::Height(lo, hi) => y >= *lo && y <= *hi,
            Rule::All(v) => v.iter().all(|x| x.test(b, s, y, r)),
            Rule::Any(v) => v.iter().any(|x| x.test(b, s, y, r)),
            Rule::Not(x) => !x.test(b, s, y, r),
        }
    }
}

// ---------------------------------------------------------------- State providers

#[derive(Debug, Clone)]
pub struct NoiseP {
    pub noise: NoiseStack,
    pub scale: f32,
    pub states: Vec<State>,
}

impl NoiseP {
    fn value(&self, p: [i32; 3], scale: f64) -> f32 {
        self.noise.get(f64::from(p[0]) * scale, f64::from(p[1]) * scale, f64::from(p[2]) * scale)
    }

    fn pick(states: &[State], v: f32) -> State {
        let t = jclamp_f((1.0 + v) / 2.0, 0.0, 0.9999);
        states[(t * states.len() as f32) as usize]
    }
}

#[derive(Debug, Clone)]
pub enum Provider {
    Simple(State),
    Weighted(Weighted<State>),
    RandomBlock(Vec<BlockId>),
    /// `pp`: property resolved at read time (`RUSTCRAFT_OPT_DECOR_IDS`).
    RandomizedInt { source: Box<Provider>, prop: String, pp: Option<Prop>, values: IntP },
    Rotated { source: Box<Provider>, dir: Option<Dir> },
    CopyProps(Box<Provider>),
    RuleBased { rules: Vec<(Pred, Provider)>, fallback: Option<Box<Provider>> },
    Noise(NoiseP),
    NoiseThreshold { n: NoiseP, threshold: f32, high_chance: f32, default: State, low: Vec<State>, high: Vec<State> },
    DualNoise { n: NoiseP, variety: (i32, i32), slow: NoiseStack, slow_scale: f32 },
}

fn states_list(j: &Json, b: &Blocks) -> Result<Vec<State>, Error> {
    j.as_array().ok_or_else(|| bad("state list"))?.iter().map(|s| b.parse_state(s)).collect()
}

/// A list the provider indexes at random: the game's codec refuses it empty.
fn non_empty(v: Vec<State>, what: &str) -> Result<Vec<State>, Error> {
    if v.is_empty() { Err(bad(format!("empty {what}"))) } else { Ok(v) }
}

fn positive(j: &Json, k: &str) -> Result<f32, Error> {
    let v = get_f32(j, k)?;
    if v > 0.0 { Ok(v) } else { Err(bad(format!("{k} must be positive"))) }
}

/// Noise settings; `states` is the list the noise picks from (required by `noise` and
/// `dual_noise`, absent from `noise_threshold`).
fn noise_p(j: &Json, b: &Blocks, picks_states: bool) -> Result<NoiseP, Error> {
    let seed = j.get("seed").and_then(Json::as_i64).ok_or_else(|| bad("seed"))?;
    let params = NormalNoise::from_json(j.get("noise").ok_or_else(|| bad("noise"))?)?;
    let noise = params.create(&mut Rng::legacy(seed));
    Ok(NoiseP {
        noise,
        scale: positive(j, "scale")?,
        states: if picks_states {
            non_empty(states_list(j.get("states").ok_or_else(|| bad("states"))?, b)?, "states")?
        } else {
            j.get("states").map(|s| states_list(s, b)).transpose()?.unwrap_or_default()
        },
    })
}

impl Provider {
    pub fn parse(j: &Json, c: &mut ParseCtx) -> Result<Provider, Error> {
        if let Json::Str(s) = j {
            // Always an identifier of the provider registry: a lone block is written `{id: …}`.
            let full = crate::data::full_id(s);
            if let Some(p) = c.providers.get(&full) {
                return Ok(p.clone());
            }
            if c.data.raw("block_state_provider", &full).is_some() {
                if c.resolving.contains(&full) {
                    return Err(bad(format!("circular state provider {full}")));
                }
                let pj = c.data.json("block_state_provider", &full)?;
                c.resolving.push(full.clone());
                let p = Provider::parse(&pj, c);
                c.resolving.pop();
                let p = p?;
                c.providers.insert(full, p.clone());
                return Ok(p);
            }
            return Err(Error::Missing(format!("block state provider {full}")));
        }
        let Some(t) = ty(j) else { return Ok(Provider::Simple(c.b.parse_state(j)?)) };
        let b = c.b;
        Ok(match t {
            "simple" => {
                Provider::Simple(b.parse_state(j.get("state").ok_or_else(|| bad("state"))?)?)
            }
            "weighted" => {
                let mut items = Vec::new();
                for e in j.get("entries").and_then(Json::as_array).ok_or_else(|| bad("entries"))? {
                    items.push((b.parse_state(e.get("data").ok_or_else(|| bad("data"))?)?, weight(e)?));
                }
                Provider::Weighted(Weighted::read_drawable(items)?)
            }
            "random_block" => {
                Provider::RandomBlock(Blockset::parse(j.get("blocks").ok_or_else(|| bad("blocks"))?, b)?.list)
            }
            "randomized_int" => Provider::RandomizedInt {
                source: Box::new(Provider::parse(j.get("source").ok_or_else(|| bad("source"))?, c)?),
                pp: c.b.prop(j.get("property").and_then(Json::as_str).ok_or_else(|| bad("property"))?),
                prop: j.get("property").and_then(Json::as_str).ok_or_else(|| bad("property"))?.to_owned(),
                values: IntP::parse(j.get("values").ok_or_else(|| bad("values"))?)?,
            },
            "rotated" => Provider::Rotated {
                source: Box::new(Provider::parse(j.get("state").ok_or_else(|| bad("state"))?, c)?),
                dir: optional(j, "direction", None, |d| d.as_str().and_then(Dir::from_name).map(Some))?,
            },
            "copy_properties" => {
                Provider::CopyProps(Box::new(Provider::parse(j.get("source").ok_or_else(|| bad("source"))?, c)?))
            }
            "rule_based" => {
                let mut rules = Vec::new();
                for r in j.get("rules").and_then(Json::as_array).ok_or_else(|| bad("rules"))? {
                    let p = Pred::parse(r.get("if_true").ok_or_else(|| bad("if_true"))?, c)?;
                    let t = Provider::parse(r.get("then").ok_or_else(|| bad("then"))?, c)?;
                    rules.push((p, t));
                }
                let fallback = match j.get("fallback") {
                    Some(f) => Some(Box::new(Provider::parse(f, c)?)),
                    None => None,
                };
                Provider::RuleBased { rules, fallback }
            }
            "noise" => Provider::Noise(noise_p(j, b, true)?),
            "noise_threshold" => Provider::NoiseThreshold {
                n: noise_p(j, b, false)?,
                threshold: within("threshold", get_f32(j, "threshold"), -1.0..=1.0)?,
                high_chance: chance(j, "high_chance")?,
                default: b.parse_state(j.get("default_state").ok_or_else(|| bad("default_state"))?)?,
                low: non_empty(states_list(j.get("low_states").ok_or_else(|| bad("low_states"))?, b)?, "low_states")?,
                high: non_empty(states_list(j.get("high_states").ok_or_else(|| bad("high_states"))?, b)?, "high_states")?,
            },
            "dual_noise" => {
                let n = noise_p(j, b, true)?;
                let seed = j.get("seed").and_then(Json::as_i64).ok_or_else(|| bad("seed"))?;
                let slow = NormalNoise::from_json(j.get("slow_noise").ok_or_else(|| bad("slow_noise"))?)?
                    .create(&mut Rng::legacy(seed));
                let v = j.get("variety").ok_or_else(|| bad("variety"))?;
                let variety = match v {
                    Json::Arr(a) if a.len() == 2 => {
                        (a[0].as_i32().ok_or_else(|| bad("variety"))?, a[1].as_i32().ok_or_else(|| bad("variety"))?)
                    }
                    _ if v.as_i32().is_some() => v.as_i32().map(|x| (x, x)).ok_or_else(|| bad("variety"))?,
                    _ => (get_i32(v, "min_inclusive")?, get_i32(v, "max_inclusive")?),
                };
                // The game's range codec: 1 to 64, ordered.
                if variety.0 < 1 || variety.1 > MAX_VARIETY || variety.0 > variety.1 {
                    return Err(bad(format!("variety [{}, {}]", variety.0, variety.1)));
                }
                Provider::DualNoise { n, variety, slow, slow_scale: positive(j, "slow_scale")? }
            }
            t => return Err(bad(format!("state provider {t}"))),
        })
    }

    /// State provided (never empty: otherwise the current state at p).
    pub fn get(&self, r: &Region, rng: &mut DecoRng, p: [i32; 3]) -> State {
        match self.get_opt(r, rng, p) {
            Some(s) => s,
            None => r.get_p(p),
        }
    }

    pub fn get_opt(&self, r: &Region, rng: &mut DecoRng, p: [i32; 3]) -> Option<State> {
        let b = r.b;
        Some(match self {
            Provider::Simple(s) => *s,
            Provider::Weighted(w) => *w.pick(rng)?,
            Provider::RandomBlock(list) => {
                if list.is_empty() {
                    return None;
                }
                b.default_state(list[rng.next_int_bounded(list.len() as i32) as usize])
            }
            Provider::RandomizedInt { source, prop, pp, values } => {
                let s = source.get(r, rng, p);
                match if crate::opt::decor_ids() { *pp } else { b.prop(prop) } {
                    // Nothing is drawn when the property lacks one of the values.
                    Some(pp)
                        if [values.min_value(), values.max_value()]
                            .iter()
                            .all(|v| b.get_int(b.with_int(s, pp, *v), pp) == Some(*v)) =>
                    {
                        let v = values.sample(rng);
                        b.with_int(s, pp, v)
                    }
                    _ => s,
                }
            }
            Provider::Rotated { source, dir } => {
                let d = match dir {
                    Some(d) => *d,
                    None => Dir::ALL[rng.next_int_bounded(6) as usize],
                };
                let mut s = source.get(r, rng, p);
                s = b.with_axis(s, b.p.axis, d.axis());
                s = b.with_dir(s, b.p.facing, d);
                if d.is_horizontal() {
                    s = b.with_dir(s, b.p.horizontal_facing, d);
                }
                s
            }
            Provider::CopyProps(source) => {
                let s = source.get(r, rng, p);
                b.copy_props(r.get_p(p), s)
            }
            Provider::RuleBased { rules, fallback } => {
                for (pred, then) in rules {
                    if pred.test(r, p)
                        && let Some(s) = then.get_opt(r, rng, p)
                    {
                        return Some(s);
                    }
                }
                return fallback.as_ref().and_then(|f| f.get_opt(r, rng, p));
            }
            Provider::Noise(n) => NoiseP::pick(&n.states, n.value(p, f64::from(n.scale))),
            Provider::NoiseThreshold { n, threshold, high_chance, default, low, high } => {
                let v = f64::from(n.value(p, f64::from(n.scale)));
                if v < f64::from(*threshold) {
                    low[rng.next_int_bounded(low.len() as i32) as usize]
                } else if rng.next_float() < *high_chance {
                    high[rng.next_int_bounded(high.len() as i32) as usize]
                } else {
                    *default
                }
            }
            Provider::DualNoise { n, variety, slow, slow_scale } => {
                let ss = f64::from(*slow_scale);
                let sv = |q: [i32; 3]| slow.get(f64::from(q[0]) * ss, f64::from(q[1]) * ss, f64::from(q[2]) * ss);
                dual_pick(&n.states, *variety, p, sv, n.value(p, f64::from(n.scale)))
            }
        })
    }

    /// Can the provider give nothing (rules without fallback, empty random block)?
    pub fn first_state(&self) -> Option<State> {
        match self {
            Provider::Simple(s) => Some(*s),
            Provider::Weighted(w) => w.items.first().map(|i| i.0),
            _ => None,
        }
    }
}

/// Longest `variety` the game's codec accepts.
const MAX_VARIETY: i32 = 64;

/// `dual_noise`: the slow noise sets how many candidates (`variety`) are drawn, each from the slow
/// noise at a shifted position; the fast noise value then picks among them.
fn dual_pick(states: &[State], variety: (i32, i32), p: [i32; 3], slow: impl Fn([i32; 3]) -> f32, fast: f32) -> State {
    let local = clamped_map_d(f64::from(slow(p)), -1.0, 1.0, f64::from(variety.0), f64::from(variety.1 + 1)) as i32;
    // One more than the longest range: the map reaches its upper end when the noise passes 1.
    let mut cand: [State; MAX_VARIETY as usize + 1] = [0; MAX_VARIETY as usize + 1];
    let k = local.clamp(1, MAX_VARIETY + 1) as usize;
    for (i, c) in cand.iter_mut().enumerate().take(k) {
        let ii = i as i32;
        *c = NoiseP::pick(states, slow([p[0] + ii * 54545, p[1], p[2] + ii * 34234]));
    }
    NoiseP::pick(&cand[..k], fast)
}

pub fn clamped_map_d(v: f64, a: f64, b: f64, c: f64, d: f64) -> f64 {
    let t = (v - a) / (b - a);
    if t < 0.0 {
        c
    } else if t > 1.0 {
        d
    } else {
        c + t * (d - c)
    }
}

pub fn clamped_map_f(v: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    let t = (v - a) / (b - a);
    if t < 0.0 {
        c
    } else if t > 1.0 {
        d
    } else {
        c + t * (d - c)
    }
}

/// Property of dynamic name (read).
pub fn prop_of(b: &Blocks, name: &str) -> Option<Prop> {
    b.prop(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks() -> Option<Blocks> {
        let jar = rc_testdata::need(
            rc_data::locate(rc_data::game::VERSION).ok().map(|i| i.client_jar).filter(|p| p.is_file()),
            "client jar",
        )?;
        let v = rc_testdata::version_data()?;
        Blocks::new(&v, &DecorData::from_jar(&jar).expect("decoration data")).ok()
    }

    const NOISE: &str = r#""noise":{"base_octave":0,"base_amplitude":1.0},"scale":0.05,"seed":7"#;

    fn parse(b: &Blocks, data: &DecorData, text: &str) -> Result<Provider, Error> {
        let biomes = HashMap::new();
        let mut c = ParseCtx { b, data, biome_index: &biomes, providers: HashMap::new(), resolving: Vec::new() };
        Provider::parse(&crate::json::parse(text).expect("json"), &mut c)
    }

    /// Candidates beyond sixteen are drawn: with a fast noise at the top of its range the last
    /// candidate answers, so a list cut at sixteen would give another state.
    #[test]
    fn dual_noise_draws_every_candidate() {
        let states: Vec<State> = (1..=64).collect();
        // At the origin the slow noise is 1.0 (every candidate wanted); candidate `i` is read at
        // an offset of `i * 54545` and sits in the middle of the state of index `i`.
        let slow = |q: [i32; 3]| {
            if q == [0, 0, 0] { 1.0 } else { -1.0 + (2.0 * (q[0] / 54545) as f32 + 1.0) / 64.0 }
        };
        // `variety.1 + 1` candidates when the slow noise tops out; the last one is state `k`.
        for variety in [(16, 16), (17, 17), (40, 40), (1, 1)] {
            let k = variety.1 as State + 1;
            assert_eq!(dual_pick(&states, variety, [0, 0, 0], slow, 0.9999), k, "{variety:?}");
        }
    }

    #[test]
    fn dual_noise_variety_is_checked_when_read() {
        let Some(b) = blocks() else { return };
        let d = DecorData::default();
        let make = |variety: &str, states: &str| {
            format!(
                r#"{{"type":"dual_noise","variety":{variety},"slow_noise":{{"base_octave":0,"base_amplitude":1.0}},"slow_scale":1.0,{NOISE},"states":{states}}}"#
            )
        };
        let one = r#"["minecraft:stone"]"#;
        assert!(parse(&b, &d, &make("[1,64]", one)).is_ok());
        assert!(parse(&b, &d, &make("[17,17]", one)).is_ok());
        for bad_range in ["[0,3]", "[1,65]", "[5,4]", "[-2,2]"] {
            assert!(matches!(parse(&b, &d, &make(bad_range, one)), Err(Error::Format(_))), "{bad_range}");
        }
        assert!(matches!(parse(&b, &d, &make("[1,3]", "[]")), Err(Error::Format(_))));
    }

    #[test]
    fn providers_that_index_a_list_refuse_it_empty() {
        let Some(b) = blocks() else { return };
        let d = DecorData::default();
        let noise = format!(r#"{{"type":"noise",{NOISE},"states":[]}}"#);
        assert!(matches!(parse(&b, &d, &noise), Err(Error::Format(_))));
        let threshold = |low: &str, high: &str| {
            format!(
                r#"{{"type":"noise_threshold",{NOISE},"threshold":0.0,"high_chance":0.5,"default_state":"minecraft:stone","low_states":{low},"high_states":{high}}}"#
            )
        };
        let one = r#"["minecraft:dirt"]"#;
        assert!(parse(&b, &d, &threshold(one, one)).is_ok());
        assert!(matches!(parse(&b, &d, &threshold("[]", one)), Err(Error::Format(_))));
        assert!(matches!(parse(&b, &d, &threshold(one, "[]")), Err(Error::Format(_))));
    }

    #[test]
    fn named_providers_that_refer_to_each_other_are_refused() {
        let Some(b) = blocks() else { return };
        let mut d = DecorData::default();
        d.insert("block_state_provider/minecraft:a", r#""minecraft:b""#.to_owned());
        d.insert("block_state_provider/minecraft:b", r#""minecraft:a""#.to_owned());
        d.insert("block_state_provider/minecraft:me", r#""minecraft:me""#.to_owned());
        d.insert("block_state_provider/minecraft:ok", r#"{"type":"simple","state":"minecraft:stone"}"#.to_owned());
        d.insert("block_state_provider/minecraft:via", r#""minecraft:ok""#.to_owned());
        for name in ["minecraft:a", "minecraft:b", "minecraft:me"] {
            let e = parse(&b, &d, &format!("\"{name}\"")).unwrap_err();
            assert!(e.to_string().contains("circular"), "{name}: {e}");
        }
        // A chain that ends is not a cycle, and the same name twice in one provider is not either.
        assert!(matches!(parse(&b, &d, r#""minecraft:via""#), Ok(Provider::Simple(_))));
        let twice = r#"{"type":"rule_based","fallback":"minecraft:ok","rules":[{"if_true":{"type":"true"},"then":"minecraft:ok"}]}"#;
        assert!(parse(&b, &d, twice).is_ok());
    }
}
