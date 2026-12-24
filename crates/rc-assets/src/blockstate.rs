//! Blockstate files (`blockstates/<block>.json`): what draws each state of a block, read and
//! applied like the game.

use rc_data::ordered_json::Entries;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::Value;

use crate::source::{read_id, read_int as int};

/// A variant: model (normalised identifier), quarter turns in degrees, texture lock.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Variant {
    pub model: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub uvlock: bool,
}

/// Weighted variants (weight, variant), never empty.
pub(crate) type Variants = Vec<(u32, Variant)>;

/// A conforming file.
pub(crate) struct Definition {
    /// By key (`facing=north,half=top`), in the order of the file.
    variants: Vec<(String, Variants)>,
    /// `multipart` cases.
    cases: Vec<(Option<When>, Variants)>,
}

/// Condition of a case.
enum When {
    Any(Vec<When>),
    All(Vec<When>),
    /// Every property (name) has one of its terms (negated, value).
    Each(Vec<(String, Vec<(bool, String)>)>),
}

/// The two members of the file that count; one written twice keeps its last value.
#[derive(Default)]
struct File {
    variants: Option<Entries>,
    multipart: Option<Value>,
}

impl<'de> Deserialize<'de> for File {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<File, D::Error> {
        struct Members;
        impl<'de> Visitor<'de> for Members {
            type Value = File;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a blockstate definition")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<File, A::Error> {
                let mut file = File::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "variants" => file.variants = map.next_value()?,
                        "multipart" => file.multipart = map.next_value()?,
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(file)
            }
        }
        d.deserialize_map(Members)
    }
}

/// Optional member of an object: `null` counts as absent.
fn member<'a>(o: &'a Value, key: &str) -> Option<&'a Value> {
    o.get(key).filter(|v| !v.is_null())
}

fn variant(o: &Value) -> Option<Variant> {
    let model = read_id(o.get("model"))?;
    let quarter = |key: &str| {
        let degrees = member(o, key).map_or(Some(0), int)?.rem_euclid(360);
        (degrees % 90 == 0).then_some(degrees)
    };
    let (x, y, z) = (quarter("x")?, quarter("y")?, quarter("z")?);
    let uvlock = member(o, "uvlock").map_or(Some(false), Value::as_bool)?;
    Some(Variant { model, x, y, z, uvlock })
}

/// Every item, if there is at least one and all are conforming.
fn filled<T>(items: impl Iterator<Item = Option<T>>) -> Option<Vec<T>> {
    items.collect::<Option<Vec<T>>>().filter(|v| !v.is_empty())
}

/// A variant (its `weight` is not read), or a list of them with positive weights.
fn variants(v: &Value) -> Option<Variants> {
    let Value::Array(list) = v else { return Some(vec![(1, variant(v)?)]) };
    let weighted = |o: &Value| {
        let weight = member(o, "weight").map_or(Some(1), int)?;
        Some((u32::try_from(weight).ok().filter(|&w| w > 0)?, variant(o)?))
    };
    let all = filled(list.iter().map(weighted))?;
    let total: u64 = all.iter().map(|e| u64::from(e.0)).sum();
    (total <= i32::MAX as u64).then_some(all)
}

fn when(v: &Value) -> Option<When> {
    let o = v.as_object()?;
    if o.len() == 1
        && let Some((key @ ("OR" | "AND"), Value::Array(list))) = o.iter().next().map(|(k, v)| (k.as_str(), v))
    {
        let list = list.iter().map(when).collect::<Option<_>>()?;
        return Some(if key == "OR" { When::Any(list) } else { When::All(list) });
    }
    filled(o.iter().map(|(k, v)| Some((k.clone(), terms(v)?)))).map(When::Each)
}

/// Terms separated by `|`, each negated by its own `!`: "!a|b" = (not a) or (b).
fn terms(v: &Value) -> Option<Vec<(bool, String)>> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        number => int(number)?.to_string(),
    };
    let term = |t: &str| {
        let (negated, value) = t.strip_prefix('!').map_or((false, t), |value| (true, value));
        (!value.is_empty()).then(|| (negated, value.to_owned()))
    };
    text.split('|').map(term).collect()
}

fn case(c: &Value) -> Option<(Option<When>, Variants)> {
    let condition = match member(c, "when") {
        Some(w) => Some(when(w)?),
        None => None,
    };
    Some((condition, variants(c.get("apply")?)?))
}

impl Definition {
    /// `None`: the game refuses the whole file (the lower packs then serve): neither `variants`
    /// nor `multipart`, one of them empty, or any variant or condition that is not conforming,
    /// be it for a single state.
    pub(crate) fn read(bytes: &[u8]) -> Option<Definition> {
        let file: File = serde_json::from_slice(bytes).ok()?;
        if file.variants.is_none() && file.multipart.is_none() {
            return None;
        }
        let by_key = match file.variants {
            Some(v) => filled(v.into_unique().iter().map(|(key, v)| Some((key.clone(), variants(v)?))))?,
            None => Vec::new(),
        };
        let cases = match file.multipart {
            Some(v) => filled(v.as_array()?.iter().map(case))?,
            None => Vec::new(),
        };
        Some(Definition { variants: by_key, cases })
    }
}

/// Properties of a block and values of its states.
pub(crate) struct Block<'a> {
    /// (name, possible values).
    pub properties: Vec<(&'a str, &'a [String])>,
    /// Rank of the value of each property, for each state.
    pub states: Vec<&'a [u8]>,
}

impl<'a> Block<'a> {
    pub(crate) fn of(data: &'a rc_data::VersionData, b: &rc_data::BlockInfo) -> Self {
        let properties: Vec<_> = b
            .properties
            .iter()
            .map(|&p| &data.properties[p as usize])
            .map(|p| (p.name.as_str(), p.values.as_slice()))
            .collect();
        let states = (b.first_state..b.first_state + b.state_count)
            .map(|s| {
                let at = data.states[s as usize].values as usize;
                &data.state_values[at..at + properties.len()]
            })
            .collect();
        Block { properties, states }
    }

    /// (rank of the property, rank of the value); `None`: the block has no such property or value.
    fn value(&self, property: &str, value: &str) -> Option<(usize, u8)> {
        let p = self.properties.iter().position(|e| e.0 == property)?;
        // Numbers are compared as such ("01").
        let same = |v: &String| v == value || v.parse::<i32>().is_ok_and(|n| value.parse() == Ok(n));
        Some((p, self.properties[p].1.iter().position(same)? as u8))
    }
}

/// Condition resolved for a block.
enum Test {
    Any(Vec<Test>),
    All(Vec<Test>),
    /// The property (rank) has one of the terms (negated, rank of the value).
    One(usize, Vec<(bool, u8)>),
}

impl Test {
    /// `None`: a property or a value unknown to the block.
    fn new(w: &When, block: &Block<'_>) -> Option<Test> {
        let list = |l: &[When]| l.iter().map(|w| Test::new(w, block)).collect::<Option<Vec<_>>>();
        Some(match w {
            When::Any(l) => Test::Any(list(l)?),
            When::All(l) => Test::All(list(l)?),
            When::Each(tests) => {
                let one = |(property, terms): &(String, Vec<(bool, String)>)| {
                    let p = block.properties.iter().position(|e| e.0 == property)?;
                    let ranks = terms.iter().map(|(negated, v)| Some((*negated, block.value(property, v)?.1)));
                    Some(Test::One(p, ranks.collect::<Option<_>>()?))
                };
                Test::All(tests.iter().map(one).collect::<Option<_>>()?)
            }
        })
    }

    fn holds(&self, state: &[u8]) -> bool {
        match self {
            Test::Any(l) => l.iter().any(|t| t.holds(state)),
            Test::All(l) => l.iter().all(|t| t.holds(state)),
            Test::One(p, terms) => terms.iter().any(|&(negated, v)| (state[*p] == v) != negated),
        }
    }
}

/// States a variant key names: (property, value) ranks they must have. `None`: a property or a
/// value the block does not have. An empty part (`a=1,`) asks for nothing.
fn key_values(key: &str, block: &Block<'_>) -> Option<Vec<(usize, u8)>> {
    let mut wanted: Vec<(usize, u8)> = Vec::new();
    for part in key.split(',') {
        let (property, value) = part.split_once('=').map_or((part, None), |(p, v)| (p, Some(v)));
        if property.is_empty() {
            continue;
        }
        let (p, v) = block.value(property, value?)?;
        // A property named twice: its last value.
        wanted.retain(|w| w.0 != p);
        wanted.push((p, v));
    }
    Some(wanted)
}

/// What draws a state.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Drawn<'a> {
    Variant(&'a Variants),
    /// `multipart` cases whose condition holds, and the first case of the file (it gives the
    /// particle, whether it holds or not).
    Cases {
        held: Vec<&'a Variants>,
        first: &'a Variants,
    },
}

/// What draws each state of `block`, from its files (top pack first): the first file that covers
/// the state, `None` if none does (missing cube). A variant key that names an unknown property or
/// value only loses its variant; a condition that does makes the game drop the block, whatever
/// the pack: no state is covered.
///
/// Within a file, a variant is laid on its states in order. On a state that already has one, it
/// replaces it and stops there: its next states keep what they had (the game's own way out of an
/// overlap). The cases then cover the states left without a variant.
pub(crate) fn drawn<'a>(files: &'a [Definition], block: &Block<'_>) -> Vec<Option<Drawn<'a>>> {
    let mut all = vec![None; block.states.len()];
    let test = |w: &Option<When>| w.as_ref().map_or(Some(Test::All(Vec::new())), |w| Test::new(w, block));
    let tests: Option<Vec<Vec<Test>>> = files.iter().map(|f| f.cases.iter().map(|c| test(&c.0)).collect()).collect();
    let Some(tests) = tests else { return all };
    for (file, tests) in files.iter().zip(&tests) {
        let mut own: Vec<Option<Drawn<'a>>> = vec![None; block.states.len()];
        for (key, variants) in &file.variants {
            let Some(wanted) = key_values(key, block) else { continue };
            for (slot, state) in own.iter_mut().zip(&block.states) {
                if wanted.iter().all(|&(p, v)| state[p] == v) && slot.replace(Drawn::Variant(variants)).is_some() {
                    break;
                }
            }
        }
        for ((slot, own), state) in all.iter_mut().zip(own).zip(&block.states) {
            if slot.is_some() {
                continue;
            }
            *slot = own.or_else(|| {
                let first = &file.cases.first()?.1;
                let held = file.cases.iter().zip(tests).filter(|(_, t)| t.holds(state));
                Some(Drawn::Cases { held: held.map(|(c, _)| &c.1).collect(), first })
            });
        }
    }
    all
}
