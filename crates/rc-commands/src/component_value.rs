//! Reading of the values `component_schema` describes: canonical form, and the message of the
//! game's decoder when something is wrong.
//!
//! An error does not always lose the value: what could be read is kept beside the message. A
//! command refuses on the message; a stack read from disk takes what is left, like the game (one
//! bad component goes alone, an enchantment table keeps its good entries). Messages follow the
//! game's order: the last field or element read comes first.
//!
//! The registries are those of `Data`; without it (`None`, a value read from disk), every name
//! is accepted.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use rc_proto::nbt::Nbt;

use crate::component_schema::{
    BLOCK, BLOCK_PREDICATE, COMPONENT, CONTAINER_SLOT, Def, EFFECT_DETAILS, ENCHANTMENT, Field, ITEM, Kinds,
    MAX_PROPERTIES, NO_MAX, Need, POTION, POTION_FIELDS, PREDICATE, PROFILE_LOOK, PROFILE_PROPERTIES, PROPERTY_RANGE,
    SIGN_FIELDS, Say, Shape, TEMPLATE_COUNT, predicate_shape_of, shape_of,
};
use crate::components::is_transient;
use crate::data::Data;
use crate::javafmt::{jd, jf};
use crate::reader::Reader;
use crate::snbt::{Num, Value};
use crate::{CmdError, text_schema};

pub(crate) type Fields = Vec<(String, Nbt)>;
pub(crate) type Known<'a> = Option<&'a Data>;

/// A value read: its canonical form as far as it could be read, and what was wrong.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub value: Option<Nbt>,
    pub error: Option<String>,
}

impl Read {
    pub(crate) fn ok(v: Nbt) -> Read {
        Read { value: Some(v), error: None }
    }

    pub(crate) fn err(message: impl Into<String>) -> Read {
        Read { value: None, error: Some(message.into()) }
    }

    /// Refused, but with something kept.
    pub(crate) fn partial(v: Nbt, message: impl Into<String>) -> Read {
        Read { value: Some(v), error: Some(message.into()) }
    }

    pub(crate) fn map(self, f: impl FnOnce(Nbt) -> Nbt) -> Read {
        Read { value: self.value.map(f), error: self.error }
    }

    /// Goes on with what was read, even in part; the messages follow one another.
    pub(crate) fn then(self, f: impl FnOnce(Nbt) -> Read) -> Read {
        let Some(v) = self.value else { return self };
        let next = f(v);
        Read { value: next.value, error: joined(self.error, next.error) }
    }

    /// The first reading that succeeds, else the first that kept something.
    pub(crate) fn or_else(self, second: impl FnOnce() -> Read) -> Read {
        if self.error.is_none() {
            return self;
        }
        let second = second();
        if second.error.is_none() {
            return second;
        }
        if self.value.is_some() {
            return self;
        }
        if second.value.is_some() {
            return second;
        }
        Read::err(neither(self.error.as_deref(), second.error.as_deref()))
    }
}

/// Message of two alternatives that both failed.
pub(crate) fn neither(first: Option<&str>, second: Option<&str>) -> String {
    format!("Failed to parse either. First: {}; Second: {}", first.unwrap_or_default(), second.unwrap_or_default())
}

/// `first; second`, without the absent ones.
pub(crate) fn joined(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(a), Some(b)) => Some(format!("{a}; {b}")),
        (a, b) => a.or(b),
    }
}

/// Messages gathered while reading in order: the game gives the last one first.
#[derive(Default)]
pub(crate) struct Wrong(Option<String>);

impl Wrong {
    pub(crate) fn add(&mut self, message: Option<String>) {
        // Far past what anyone reads: a hostile value with an error at every key must not write it
        // again whole each time.
        if message.is_some() && self.0.as_ref().is_none_or(|m| m.len() < 1 << 16) {
            self.0 = joined(message, self.0.take());
        }
    }

    pub(crate) fn message(self) -> Option<String> {
        self.0
    }
}

// ---------------------------------------------------------------------------------------------
// Tags

/// A string as the game prints its tag: quoted (double quotes unless the text holds one before
/// any single quote), backslashes, that quote and control characters escaped.
fn quoted(s: &str) -> String {
    let first_quote = s.chars().find(|c| matches!(c, '"' | '\''));
    let quote = if first_quote == Some('"') { '\'' } else { '"' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if c < ' ' => out.push_str(&format!("\\x{:02X}", c as u8)),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// A key as the game prints it in a compound: quoted unless it is a plain word.
fn key_text(k: &str) -> String {
    let word = k.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '.' | '_'))
        && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'));
    if word && !k.eq_ignore_ascii_case("true") && !k.eq_ignore_ascii_case("false") { k.to_owned() } else { quoted(k) }
}

/// A tag as the game prints it (numbers by the suffix of their type, compound sorted by key).
pub fn tag_text(v: &Nbt) -> String {
    fn all<T>(items: &[T], f: impl Fn(&T) -> String) -> String {
        items.iter().map(f).collect::<Vec<_>>().join(",")
    }
    match v {
        Nbt::String(s) => quoted(s),
        Nbt::Byte(i) => format!("{i}b"),
        Nbt::Short(i) => format!("{i}s"),
        Nbt::Int(i) => i.to_string(),
        Nbt::Long(i) => format!("{i}L"),
        Nbt::Float(f) => format!("{}f", jf(*f)),
        Nbt::Double(f) => format!("{}d", jd(*f)),
        Nbt::List(items) => format!("[{}]", all(items, tag_text)),
        Nbt::ByteArray(b) => format!("[B;{}]", all(b, |i| format!("{}B", *i as i8))),
        Nbt::IntArray(a) => format!("[I;{}]", all(a, i32::to_string)),
        Nbt::LongArray(a) => format!("[L;{}]", all(a, |i| format!("{i}L"))),
        Nbt::Compound(fields) => {
            let sorted: BTreeMap<&str, &Nbt> = fields.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let fields: Vec<String> = sorted.iter().map(|(k, v)| format!("{}:{}", key_text(k), tag_text(v))).collect();
            format!("{{{}}}", fields.join(","))
        }
    }
}

/// Tag of a value read in a command.
pub fn tag_of(v: &Value) -> Nbt {
    match v {
        Value::Str(s) => Nbt::String(s.clone()),
        Value::Bool(b) => Nbt::Byte(i8::from(*b)),
        Value::Number(n) => match *n {
            Num::Byte(i) => Nbt::Byte(i),
            Num::Short(i) => Nbt::Short(i),
            Num::Int(i) => Nbt::Int(i),
            Num::Long(i) => Nbt::Long(i),
            Num::Float(f) => Nbt::Float(f),
            Num::Double(f) => Nbt::Double(f),
        },
        Value::List(items) => Nbt::List(items.iter().map(tag_of).collect()),
        Value::Array('B', items) => Nbt::ByteArray(items.iter().map(|&i| i as u8).collect()),
        Value::Array('L', items) => Nbt::LongArray(items.clone()),
        Value::Array(_, items) => Nbt::IntArray(items.iter().map(|&i| i as i32).collect()),
        // A repeated key keeps its last value.
        Value::Compound(fields) => {
            let mut out: Fields = Vec::with_capacity(fields.len());
            for (k, v) in fields {
                match out.iter_mut().find(|(have, _)| have == k) {
                    Some((_, old)) => *old = tag_of(v),
                    None => out.push((k.clone(), tag_of(v))),
                }
            }
            Nbt::Compound(out)
        }
    }
}

pub(crate) fn get<'a>(fields: &'a [(String, Nbt)], key: &str) -> Option<&'a Nbt> {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn number(v: &Nbt) -> Option<Num> {
    Some(match *v {
        Nbt::Byte(i) => Num::Byte(i),
        Nbt::Short(i) => Num::Short(i),
        Nbt::Int(i) => Num::Int(i),
        Nbt::Long(i) => Num::Long(i),
        Nbt::Float(f) => Num::Float(f),
        Nbt::Double(f) => Num::Double(f),
        _ => return None,
    })
}

fn is_json(d: Known<'_>) -> bool {
    d.is_some_and(|d| d.json)
}

/// [`number`], a boolean of a JSON file not being one.
fn number_in(v: &Nbt, d: Known<'_>) -> Option<Num> {
    if is_json(d) && matches!(v, Nbt::Byte(_)) { None } else { number(v) }
}

/// The elements of a list or of an array.
pub(crate) fn elements(v: &Nbt) -> Option<Cow<'_, [Nbt]>> {
    Some(match v {
        Nbt::List(l) => Cow::Borrowed(l),
        Nbt::ByteArray(b) => Cow::Owned(b.iter().map(|&i| Nbt::Byte(i as i8)).collect()),
        Nbt::IntArray(a) => Cow::Owned(a.iter().map(|&i| Nbt::Int(i)).collect()),
        Nbt::LongArray(a) => Cow::Owned(a.iter().map(|&i| Nbt::Long(i)).collect()),
        _ => return None,
    })
}

pub(crate) fn not_a_map(v: &Nbt) -> Read {
    Read::err(format!("Not a map: {}", tag_text(v)))
}

pub(crate) fn not_a_list(v: &Nbt) -> Read {
    Read::err(format!("Not a list: {}", tag_text(v)))
}

pub(crate) fn no_key(key: &str, whole: &Nbt) -> Read {
    Read::err(format!("No key {key} in MapLike[{}]", tag_text(whole)))
}

pub(crate) const NOT_A_STRING: &str = "Not a string";
const NOT_A_NUMBER: &str = "Not a number";

/// Identifier with its namespace, or the decoder's message.
pub(crate) fn identifier(s: &str) -> Result<String, String> {
    crate::components::identifier(s)?;
    Ok(match s.split_once(':') {
        Some(("", path)) => format!("minecraft:{path}"),
        Some(_) => s.to_owned(),
        None => format!("minecraft:{s}"),
    })
}

fn ident_of(v: &Nbt) -> Result<String, String> {
    identifier(v.as_str().ok_or(NOT_A_STRING)?)
}

fn known(d: Known<'_>, registry: &str, id: &str) -> bool {
    d.is_none_or(|d| !d.has_registry(registry) || d.contains(registry, id))
}

fn tag_known(d: Known<'_>, registry: &str, tag: &str) -> bool {
    d.is_none_or(|d| !d.tags.contains_key(registry) || d.has_tag(registry, tag))
}

/// Entry of a built-in registry.
pub(crate) fn named(registry: &str, v: &Nbt, d: Known<'_>) -> Result<String, String> {
    let id = ident_of(v)?;
    if known(d, registry, &id) {
        Ok(id)
    } else {
        Err(format!("Unknown registry key in ResourceKey[minecraft:root / {registry}]: {id}"))
    }
}

/// Entry of a registry that data packs may fill.
fn held(registry: &str, id: String, d: Known<'_>) -> Result<String, String> {
    if known(d, registry, &id) { Ok(id) } else { Err(format!("Failed to get element {id} from registry {registry}")) }
}

pub(crate) fn text_or(r: Result<String, String>) -> Read {
    match r {
        Ok(s) => Read::ok(Nbt::String(s)),
        Err(e) => Read::err(e),
    }
}

/// What the game's command reader says of a text nested in a value, with its position.
pub(crate) fn told(e: &CmdError, input: &[char], d: Known<'_>) -> String {
    let text = match d.and_then(|d| d.error_text) {
        Some(render) => render(e.key, &e.args),
        None => format!("{}{}", e.key, e.args.iter().map(|a| format!(" {a}")).collect::<String>()),
    };
    match (e.cursor, e.context(input)) {
        (Some(at), Some(context)) => format!("{text} at position {at}: {context}"),
        _ => text,
    }
}

/// Object written as text.
fn object_in(text: &str, d: Known<'_>) -> Result<Nbt, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut r = Reader::new(&chars, 0);
    let read = crate::snbt::value(&mut r).and_then(|v| {
        r.skip_whitespace();
        if r.can_read() { Err(r.err0("argument.nbt.trailing")) } else { Ok(tag_of(&v)) }
    });
    match read {
        Ok(v @ Nbt::Compound(_)) => Ok(v),
        Ok(v) => Err(format!("Expected compound tag, got {}", tag_text(&v))),
        Err(e) => Err(told(&e, &chars, d)),
    }
}

/// Free object, given as is or as its text.
fn free_data(v: &Nbt, d: Known<'_>) -> Read {
    if matches!(v, Nbt::Compound(_)) {
        return Read::ok(v.clone());
    }
    let as_text = match v.as_str() {
        Some(s) => match object_in(s, d) {
            Ok(v) => return Read::ok(v),
            Err(e) => e,
        },
        None => NOT_A_STRING.to_owned(),
    };
    Read::err(neither(Some(&format!("Not a compound tag: {}", tag_text(v))), Some(&as_text)))
}

/// Same, kept as its text: what a predicate compares with.
fn object_text(v: &Nbt, d: Known<'_>) -> Read {
    let as_text = match v {
        Nbt::Compound(_) => return Read::ok(Nbt::String(tag_text(v))),
        Nbt::String(s) => match object_in(s, d) {
            Ok(v) => return Read::ok(Nbt::String(tag_text(&v))),
            Err(e) => e,
        },
        _ => NOT_A_STRING.to_owned(),
    };
    Read::err(neither(Some(&as_text), Some(&format!("Not a compound tag: {}", tag_text(v)))))
}

/// The object a predicate's text stands for (`Shape::ObjectText`).
pub(crate) fn object_of_text(text: &str) -> Option<Nbt> {
    object_in(text, None).ok()
}

// ---------------------------------------------------------------------------------------------
// Values

/// Value of format `shape`.
pub(crate) fn read(shape: &Shape, v: &Nbt, d: Known<'_>) -> Read {
    match shape {
        Shape::Unit => match v {
            Nbt::Compound(_) => Read::ok(Nbt::Compound(Vec::new())),
            v => not_a_map(v),
        },
        Shape::Bool if is_json(d) => match v {
            Nbt::Byte(_) => Read::ok(v.clone()),
            _ => Read::err("Not a boolean"),
        },
        Shape::Bool
        | Shape::Int(..)
        | Shape::AnyInt
        | Shape::WideInt
        | Shape::Long
        | Shape::Float(..)
        | Shape::AnyFloat
        | Shape::Double
        | Shape::UnsignedByte => match number_in(v, d) {
            Some(n) => read_number(shape, n),
            None => Read::err(NOT_A_NUMBER),
        },
        Shape::Color => reals_or_int(v, 3, d, |c| color(1.0, c[0], c[1], c[2])),
        Shape::Str(max) => match v {
            Nbt::String(s) => bounded(s, *max),
            _ => Read::err(NOT_A_STRING),
        },
        Shape::PlayerName => player_name(v),
        Shape::Ident => text_or(ident_of(v)),
        Shape::Enum(names) => match v.as_str() {
            Some(s) if names.iter().any(|(n, _)| *n == s) => Read::ok(v.clone()),
            Some(s) => Read::err(format!("Unknown element name: {s}")),
            None => Read::err(NOT_A_STRING),
        },
        Shape::Named(registry) => text_or(named(registry, v, d)),
        Shape::Held(registry) | Shape::HeldOr(registry, None) => {
            text_or(ident_of(v).and_then(|id| held(registry, id, d)))
        }
        // A name that is no identifier is read as a definition, like any other value.
        Shape::HeldOr(registry, Some(direct)) => match ident_of(v) {
            Ok(id) => text_or(held(registry, id, d)),
            Err(_) => read(direct, v, d),
        },
        Shape::Set(registry) => read_set(registry, v, d),
        Shape::Text => text_schema::read(v, d),
        Shape::PageText => text_schema::read(v, d).then(|v| {
            if text_schema::json_len(&v) > MAX_PAGE {
                Read::err(format!("Component was too large: greater than max size {MAX_PAGE}"))
            } else {
                Read::ok(v)
            }
        }),
        Shape::Record(fields) => record(fields, v, d),
        Shape::Sub(shape) | Shape::Saved(shape) => read(shape, v, d),
        Shape::List(shape, min, max) => list(v, *min, *max, |e| read(shape, e, d)),
        Shape::Distinct(shape) => list(v, 0, NO_MAX, |e| read(shape, e, d)).map(|v| match v {
            Nbt::List(l) => {
                let mut once: Vec<Nbt> = Vec::with_capacity(l.len());
                for e in l {
                    if !once.contains(&e) {
                        once.push(e);
                    }
                }
                Nbt::List(once)
            }
            v => v,
        }),
        Shape::Four(shape) => list(v, 4, 4, |e| read(shape, e, d)),
        Shape::OneOrMore(shape) => {
            let several = || non_empty(list(v, 0, NO_MAX, |e| read(shape, e, d)));
            let one = match elements(v) {
                Some(_) => several().or_else(|| read(shape, v, d)),
                // The usual case: the message of the list is only worth building on a failure.
                None => match read(shape, v, d) {
                    Read { value: None, .. } => several().or_else(|| read(shape, v, d)),
                    r => r,
                },
            };
            one.map(|v| match v {
                Nbt::List(mut l) if l.len() == 1 => l.remove(0),
                v => v,
            })
        }
        Shape::Map(shape) => {
            entries(v, |k, v| (Read::ok(Nbt::String(k.to_owned())), read(shape, v, d)), |k| format!("'{k}'"))
        }
        Shape::NamedMap(registry, shape) => entries(
            v,
            |k, v| (text_or(named(registry, &Nbt::String(k.to_owned()), d)), read(shape, v, d)),
            |k| format!("'{k}'"),
        ),
        Shape::Levels => entries(
            v,
            |k, v| {
                let name = identifier(k).and_then(|id| held(ENCHANTMENT, id, d));
                (text_or(name), read(&Shape::Int(1, 255, Say::Outside), v, d))
            },
            |k| format!("'Reference{{ResourceKey[{ENCHANTMENT} / {k}]}}'"),
        ),
        Shape::Filterable(shape) => filterable(shape, v, d),
        Shape::Provided(shape) => read(shape, v, d).or_else(|| text_or(ident_of(v))),
        Shape::Template => template(v, d),
        Shape::Slots => list(v, 0, 256, |e| read(&CONTAINER_SLOT, e, d)).map(slots),
        Shape::Potion => potion(v, d),
        Shape::Profile => profile(v, d),
        Shape::Sign => record(SIGN_FIELDS, v, d).map(sign),
        Shape::FreeData => free_data(v, d),
        Shape::TypedData(registry) => free_data(v, d).then(|data| typed_data(registry, v, data, d)),
        Shape::Kinds(kinds) => kind(kinds, v, d),
        Shape::HiddenEffect => record(EFFECT_DETAILS, v, d),
        Shape::FloatProvider(kinds) => match number_in(v, d) {
            Some(n) => Read::ok(Nbt::Float(n.as_f32())),
            None => Read::err(NOT_A_NUMBER).or_else(|| kind(kinds, v, d).then(float_provider)),
        },
        Shape::Reals(n) => reals(v, *n, d),
        Shape::BlockPos => ints(v, 3, d),
        Shape::BlockProperties => entries(v, |k, v| block_property(k, v, d), |k| format!("'{k}'")),
        Shape::Bounds(reals) => bounds(v, *reals, d),
        Shape::ObjectText => object_text(v, d),
        Shape::PropertyMatch => {
            if matches!(v, Nbt::String(_)) {
                return Read::ok(v.clone());
            }
            Read::err(NOT_A_STRING).or_else(|| record(PROPERTY_RANGE, v, d))
        }
        Shape::ExactComponents => entries(v, |k, v| exact(k, v, d), |k| format!("'{k}'")),
        Shape::Predicates => entries(v, |k, v| predicate_entry(k, v, d), |k| format!("'{k}'")),
        Shape::Collection(shape) => collection(shape, v, d),
        Shape::Block => record(BLOCK_PREDICATE, v, d),
    }
}

/// Characters a written page may take once written in JSON.
const MAX_PAGE: usize = 32767;

fn read_number(shape: &Shape, n: Num) -> Read {
    let refused = |say: Say, value: String, min: String, max: String| {
        Read::err(match say {
            Say::Within => format!("Value must be within range [{min};{max}]: {value}"),
            Say::NonNegative => format!("Value must be non-negative: {value}"),
            Say::Positive => format!("Value must be positive: {value}"),
            Say::Outside => format!("Value {value} outside of range [{min}:{max}]"),
        })
    };
    Read::ok(match *shape {
        // Any number but zero is true, 0.5 and 256 too.
        Shape::Bool => Nbt::Byte(i8::from(n.as_f64() != 0.0)),
        Shape::Int(min, max, say) => {
            let i = n.as_i32();
            if !(min..=max).contains(&i) {
                return refused(say, i.to_string(), min.to_string(), max.to_string());
            }
            Nbt::Int(i)
        }
        Shape::Long => Nbt::Long(n.as_i64()),
        Shape::Float(min, max, say) => {
            let f = n.as_f32();
            if !(min..=max).contains(&f) {
                return refused(say, jf(f), jf(min), jf(max));
            }
            Nbt::Float(f)
        }
        Shape::AnyFloat => Nbt::Float(n.as_f32()),
        Shape::Double => Nbt::Double(n.as_f64()),
        Shape::UnsignedByte => Nbt::Byte(n.as_i32() as i8),
        _ => Nbt::Int(n.as_i32()),
    })
}

fn color(a: f32, r: f32, g: f32, b: f32) -> i32 {
    let channel = |f: f32| (f * 255.0).floor() as i32 & 0xFF;
    channel(a) << 24 | channel(r) << 16 | channel(g) << 8 | channel(b)
}

/// Colour with its opacity last: an integer, or four reals.
pub(crate) fn shadow_color(v: &Nbt, d: Known<'_>) -> Read {
    reals_or_int(v, 4, d, |c| color(c[3], c[0], c[1], c[2]))
}

/// An integer, or `n` reals that `of` gathers in one.
fn reals_or_int(v: &Nbt, n: usize, d: Known<'_>, of: impl Fn(&[f32]) -> i32) -> Read {
    if let Some(i) = number_in(v, d) {
        return Read::ok(Nbt::Int(i.as_i32()));
    }
    Read::err(NOT_A_NUMBER).or_else(|| {
        list(v, 0, NO_MAX, |e| read(&Shape::AnyFloat, e, d)).then(|l| {
            let reals: Vec<f32> =
                elements(&l).unwrap_or_default().iter().filter_map(|e| number(e).map(Num::as_f32)).collect();
            let wrong = format!("Input is not a list of {n} elements");
            match reals.len() {
                len if len == n => Read::ok(Nbt::Int(of(&reals))),
                len if len > n => Read::partial(Nbt::Int(of(&reals[..n])), wrong),
                _ => Read::err(wrong),
            }
        })
    })
}

fn bounded(s: &str, max: usize) -> Read {
    let length = if s.len() <= max { 0 } else { s.encode_utf16().count() };
    if length > max {
        return Read::err(format!("String \"{s}\" is too long: {length}, expected range [0-{max}]"));
    }
    Read::ok(Nbt::String(s.to_owned()))
}

fn player_name(v: &Nbt) -> Read {
    let Some(s) = v.as_str() else { return Read::err(NOT_A_STRING) };
    bounded(s, 16).then(|v| {
        if s.chars().all(|c| ('!'..='~').contains(&c)) {
            Read::ok(v)
        } else {
            Read::err(format!("Player name contained disallowed characters: '{s}'"))
        }
    })
}

fn item(v: &Nbt, d: Known<'_>) -> Read {
    text_or(
        named(ITEM, v, d).and_then(|id| {
            if id == "minecraft:air" { Err("Item must not be minecraft:air".to_owned()) } else { Ok(id) }
        }),
    )
}

/// `n` integers.
pub(crate) fn ints(v: &Nbt, n: usize, d: Known<'_>) -> Read {
    let Some(items) = elements(v) else { return Read::err("Not a list") };
    let Some(ints) = items.iter().map(|e| number_in(e, d).map(Num::as_i32)).collect::<Option<Vec<i32>>>() else {
        return Read::err(format!("Some elements are not ints: {}", tag_text(v)));
    };
    let wrong = format!("Input is not a list of {n} ints");
    match ints.len() {
        len if len == n => Read::ok(Nbt::IntArray(ints)),
        len if len > n => Read::partial(Nbt::IntArray(ints[..n].to_vec()), wrong),
        _ => Read::err(wrong),
    }
}

/// A list: the good elements stay, the ones past the maximum are dropped.
pub(crate) fn list(v: &Nbt, min: usize, max: usize, element: impl Fn(&Nbt) -> Read) -> Read {
    let Some(items) = elements(v) else { return not_a_list(v) };
    let mut out = Vec::with_capacity(items.len().min(max));
    let mut wrong = Wrong::default();
    for e in items.iter() {
        if out.len() >= max {
            break;
        }
        let r = element(e);
        wrong.add(r.error);
        out.extend(r.value);
    }
    if out.len() < min {
        return Read::err(format!("List is too short: {}, expected range [{min}-{max}]", out.len()));
    }
    let error = if items.len() > max {
        Some(format!("List is too long: {}, expected range [{min}-{max}]", items.len()))
    } else {
        wrong.message()
    };
    Read { value: Some(Nbt::List(out)), error }
}

/// The list read must hold something.
pub(crate) fn non_empty(list: Read) -> Read {
    list.then(|v| {
        if matches!(&v, Nbt::List(l) if l.is_empty()) { Read::err("List must have contents") } else { Read::ok(v) }
    })
}

/// A map: the good entries stay, the others are listed at the end of the message.
fn entries(v: &Nbt, entry: impl Fn(&str, &Nbt) -> (Read, Read), name: impl Fn(&str) -> String) -> Read {
    let Nbt::Compound(fields) = v else { return not_a_map(v) };
    let mut out: Fields = Vec::with_capacity(fields.len());
    let mut wrong = Wrong::default();
    let mut missed: Fields = Vec::new();
    // Keys met, once there are too many to look through at each one.
    let mut met = (fields.len() > 32).then(BTreeSet::new);
    for (k, v) in fields {
        let (key, value) = entry(k, v);
        let error = joined(value.error, key.error);
        if error.is_some() {
            missed.push((k.clone(), v.clone()));
        }
        if let (Some(Nbt::String(key)), Some(value)) = (key.value, value.value) {
            let twice = match &mut met {
                Some(met) => !met.insert(key.clone()),
                None => get(&out, &key).is_some(),
            };
            if twice {
                wrong.add(Some(format!("Duplicate entry for key: {}", name(&key))));
                missed.push((k.clone(), v.clone()));
                continue;
            }
            out.push((key, value));
        }
        wrong.add(error);
    }
    let error = wrong.message().map(|e| format!("{e} missed input: {}", tag_text(&Nbt::Compound(missed))));
    Read { value: Some(Nbt::Compound(out)), error }
}

pub(crate) fn record(fields: &[Field], v: &Nbt, d: Known<'_>) -> Read {
    let Nbt::Compound(map) = v else { return not_a_map(v) };
    let mut out = Vec::with_capacity(map.len());
    let mut wrong = Wrong::default();
    let whole = record_into(fields, map, v, d, &mut out, &mut wrong);
    Read { value: whole.then_some(Nbt::Compound(out)), error: wrong.message() }
}

/// The fields of a record, added to those already read; `false`: one it cannot do without is
/// missing, so nothing is kept.
pub(crate) fn record_into(
    fields: &[Field],
    map: &[(String, Nbt)],
    whole: &Nbt,
    d: Known<'_>,
    out: &mut Fields,
    wrong: &mut Wrong,
) -> bool {
    let mut complete = true;
    for f in fields {
        let given = get(map, f.name).map(|v| read(&f.shape, v, d));
        let value = match (f.need, given) {
            (Need::Required, None) => {
                wrong.add(no_key(f.name, whole).error);
                complete = false;
                None
            }
            (Need::Required, Some(r)) => {
                wrong.add(r.error);
                complete &= r.value.is_some();
                r.value
            }
            (Need::Lenient, given) => given.filter(|r| r.error.is_none()).and_then(|r| r.value),
            (Need::LenientOr(def), given) => {
                given.filter(|r| r.error.is_none()).and_then(|r| r.value).filter(|v| !def.is(v))
            }
            (need, given) => {
                let value = given.and_then(|r| {
                    wrong.add(r.error);
                    r.value
                });
                match need {
                    Need::Or(def) => value.filter(|v| !def.is(v)),
                    Need::Always(def) => Some(value.unwrap_or_else(|| def.nbt())),
                    Need::Like(other) => {
                        Some(value.unwrap_or_else(|| get(out, other).cloned().unwrap_or_else(|| Def::B(true).nbt())))
                    }
                    _ => value,
                }
            }
        };
        out.extend(value.map(|v| (f.name.to_owned(), v)));
    }
    complete
}

/// Entries of a registry: `#tag`, one, or several (one alone is written without its list).
fn read_set(registry: &str, v: &Nbt, d: Known<'_>) -> Read {
    let as_tag = match v.as_str() {
        None => NOT_A_STRING.to_owned(),
        Some(s) => match s.strip_prefix('#').map(identifier) {
            None => "Not a tag id".to_owned(),
            Some(Err(e)) => e,
            Some(Ok(tag)) if tag_known(d, registry, &tag) => return Read::ok(Nbt::String(format!("#{tag}"))),
            Some(Ok(tag)) => return Read::err(format!("Missing tag: '{tag}' in '{registry}'")),
        },
    };
    let one = |v: &Nbt| text_or(ident_of(v).and_then(|id| held(registry, id, d)));
    if elements(v).is_some() {
        return list(v, 0, NO_MAX, one).map(|v| match v {
            Nbt::List(mut l) if l.len() == 1 => l.remove(0),
            v => v,
        });
    }
    let alone = one(v);
    if alone.error.is_none() {
        return alone;
    }
    let either = neither(not_a_list(v).error.as_deref(), alone.error.as_deref());
    Read::err(neither(Some(&as_tag), Some(&either)))
}

fn filterable(shape: &Shape, v: &Nbt, d: Known<'_>) -> Read {
    let raw = |v: Nbt| Nbt::Compound(vec![("raw".to_owned(), v)]);
    let full = match v {
        Nbt::Compound(map) => {
            let given = get(map, "raw").map_or_else(|| no_key("raw", v), |v| read(shape, v, d));
            let filtered = get(map, "filtered").map(|v| read(shape, v, d));
            let (filtered, wrong) = filtered.map_or((None, None), |r| (r.value, r.error));
            let value = given.value.map(|v| {
                let mut fields = vec![("raw".to_owned(), v)];
                fields.extend(filtered.map(|v| ("filtered".to_owned(), v)));
                Nbt::Compound(fields)
            });
            Read { value, error: joined(wrong, given.error) }
        }
        v => not_a_map(v),
    };
    full.or_else(|| read(shape, v, d).map(raw))
}

fn template(v: &Nbt, d: Known<'_>) -> Read {
    let full = match v {
        Nbt::Compound(map) => {
            let mut out = Vec::with_capacity(3);
            let mut wrong = Wrong::default();
            let complete = template_into(map, v, d, &mut out, &mut wrong);
            Read { value: complete.then_some(Nbt::Compound(out)), error: wrong.message() }
        }
        v => not_a_map(v),
    };
    full.or_else(|| item(v, d).map(|id| Nbt::Compound(vec![("id".to_owned(), id)])))
}

/// The three fields of a stack template (`false`: no item, nothing is kept).
pub(crate) fn template_into(
    map: &[(String, Nbt)],
    whole: &Nbt,
    d: Known<'_>,
    out: &mut Fields,
    wrong: &mut Wrong,
) -> bool {
    let id = get(map, "id").map_or_else(|| no_key("id", whole), |v| item(v, d));
    wrong.add(id.error);
    let complete = id.value.is_some();
    out.extend(id.value.map(|v| ("id".to_owned(), v)));
    if let Some(v) = get(map, "count") {
        let r = read(&TEMPLATE_COUNT, v, d);
        wrong.add(r.error);
        out.extend(r.value.filter(|v| *v != Nbt::Int(1)).map(|v| ("count".to_owned(), v)));
    }
    if let Some(v) = get(map, "components") {
        let r = patch(v, d);
        wrong.add(r.error);
        out.extend(
            r.value.filter(|v| !matches!(v, Nbt::Compound(f) if f.is_empty())).map(|v| ("components".to_owned(), v)),
        );
    }
    complete
}

/// Components a stack adds (`name`) or removes (`!name`).
pub fn patch(v: &Nbt, d: Known<'_>) -> Read {
    let entry = |k: &str, v: &Nbt| {
        let (removed, name) = k.strip_prefix('!').map_or((false, k), |name| (true, name));
        let id = identifier(name).ok();
        let short = id.as_deref().map(|id| id.strip_prefix("minecraft:").unwrap_or(id));
        let refused = match (&id, short.and_then(shape_of)) {
            (Some(id), Some(shape)) => {
                let key = Nbt::String(if removed { format!("!{id}") } else { id.clone() });
                let shape = if removed { &Shape::Unit } else { shape };
                return (Read::ok(key), read(shape, v, d));
            }
            (Some(id), None) if is_transient(id) => format!("'{id}' is not a persistent component"),
            (id, _) => format!("No component with type: '{}'", id.as_deref().unwrap_or("null")),
        };
        (Read::err(refused.clone()), Read::err(refused))
    };
    entries(v, entry, |k| {
        let (removed, name) = k.strip_prefix('!').map_or((false, k), |name| (true, name));
        format!("'PatchKey[type={name}, removed={removed}]'")
    })
}

/// Component to find as it is.
fn exact(k: &str, v: &Nbt, d: Known<'_>) -> (Read, Read) {
    let refused = match identifier(k) {
        Ok(id) => match shape_of(id.strip_prefix("minecraft:").unwrap_or(&id)) {
            Some(shape) => return (Read::ok(Nbt::String(id)), read(shape, v, d)),
            None if is_transient(&id) => format!("Encountered transient component {id}"),
            None => format!("Unknown registry key in ResourceKey[minecraft:root / {COMPONENT}]: {id}"),
        },
        Err(e) => e,
    };
    (Read::err(refused.clone()), Read::err(refused))
}

/// Partial predicate and its value.
fn predicate_entry(k: &str, v: &Nbt, d: Known<'_>) -> (Read, Read) {
    let refused = match identifier(k) {
        Ok(id) => {
            let short = id.strip_prefix("minecraft:").unwrap_or(&id);
            if predicate_shape_of(short).is_some() || shape_of(short).is_some() || is_transient(&id) {
                let value = predicate(short, v, d);
                return (Read::ok(Nbt::String(id)), value);
            }
            let unknown =
                |registry: &str| format!("Unknown registry key in ResourceKey[minecraft:root / {registry}]: {id}");
            neither(Some(&unknown(PREDICATE)), Some(&unknown(COMPONENT)))
        }
        Err(e) => neither(Some(&e), Some(&e)),
    };
    (Read::err(refused.clone()), Read::err(refused))
}

/// Value of the partial predicate `id` (without `minecraft:`).
pub fn predicate(id: &str, v: &Nbt, d: Known<'_>) -> Read {
    read(predicate_shape_of(id).unwrap_or(&Shape::Unit), v, d)
}

/// Slots in order; a slot given twice keeps its last stack.
fn slots(v: Nbt) -> Nbt {
    let Nbt::List(l) = v else { return v };
    let sorted: BTreeMap<i64, Nbt> = l.into_iter().filter_map(|e| Some((e.get("slot")?.as_i64()?, e))).collect();
    Nbt::List(sorted.into_values().collect())
}

fn potion(v: &Nbt, d: Known<'_>) -> Read {
    // The effects of a potion lose the one hidden under them, whatever is done with the potion.
    let without_hidden = |v: Nbt| {
        let Nbt::Compound(mut fields) = v else { return v };
        if let Some((_, Nbt::List(effects))) = fields.iter_mut().find(|(k, _)| k == "custom_effects") {
            for e in effects {
                if let Nbt::Compound(f) = e {
                    f.retain(|(k, _)| k != "hidden_effect");
                }
            }
        }
        Nbt::Compound(fields)
    };
    record(POTION_FIELDS, v, d)
        .map(without_hidden)
        .or_else(|| text_or(named(POTION, v, d)).map(|id| Nbt::Compound(vec![("potion".to_owned(), id)])))
}

/// A version of the texts identical to the original is not kept.
fn sign(v: Nbt) -> Nbt {
    let same = v.get("filtered_messages").is_some_and(|f| Some(f) == v.get("messages"));
    match v {
        Nbt::Compound(mut fields) if same => {
            fields.retain(|(k, _)| k != "filtered_messages");
            Nbt::Compound(fields)
        }
        v => v,
    }
}

fn typed_data(registry: &str, given: &Nbt, data: Nbt, d: Known<'_>) -> Read {
    let Nbt::Compound(mut fields) = data else { return Read::ok(data) };
    let Some(i) = fields.iter().position(|(k, _)| k == "id") else {
        return Read::err(format!("Expected 'id' field in {}", tag_text(given)));
    };
    let (_, id) = fields.remove(i);
    text_or(named(registry, &id, d)).map(|id| {
        fields.insert(0, ("id".to_owned(), id));
        Nbt::Compound(fields)
    })
}

fn kind(kinds: &Kinds, v: &Nbt, d: Known<'_>) -> Read {
    let Nbt::Compound(map) = v else { return not_a_map(v) };
    let Some(given) = get(map, "type") else { return no_key("type", v) };
    let name = match kinds.registry {
        // Without the registry, the names of the format are the only ones known all the same.
        Some(registry) => named(registry, given, d).and_then(|id| {
            let known = kinds.cases.iter().any(|(n, ..)| *n == id);
            known
                .then(|| id.clone())
                .ok_or_else(|| format!("Unknown registry key in ResourceKey[minecraft:root / {registry}]: {id}"))
        }),
        None => match given.as_str() {
            Some(s) if kinds.cases.iter().any(|(n, ..)| *n == s) => Ok(s.to_owned()),
            Some(s) => Err(format!("Unknown element name: {s}")),
            None => Err(NOT_A_STRING.to_owned()),
        },
    };
    let name = match name {
        Ok(name) => name,
        Err(e) => return Read::err(e),
    };
    let fields = kinds.cases.iter().find(|(n, ..)| *n == name).map_or(&[][..], |(_, _, f)| f);
    let mut out = vec![("type".to_owned(), Nbt::String(name))];
    let mut wrong = Wrong::default();
    let complete = record_into(fields, map, v, d, &mut out, &mut wrong);
    Read { value: complete.then_some(Nbt::Compound(out)), error: wrong.message() }
}

/// A provider of reals once its fields are read: its bounds in order; a constant is written as
/// its number.
fn float_provider(v: Nbt) -> Read {
    let of = |key: &str| v.get(key).and_then(number).map(Num::as_f32);
    match (v.get("type").and_then(Nbt::as_str).unwrap_or_default(), of("min"), of("max")) {
        ("minecraft:constant", ..) => match of("value") {
            Some(f) => Read::ok(Nbt::Float(f)),
            None => Read::ok(v),
        },
        ("minecraft:uniform", ..) => match (of("min_inclusive"), of("max_exclusive")) {
            (Some(min), Some(max)) if max <= min => {
                Read::err(format!("Max must be larger than min, min: {}, max: {}", jf(min), jf(max)))
            }
            _ => Read::ok(v),
        },
        (_, Some(min), Some(max)) if max < min => {
            Read::err(format!("Max must be larger than min: [{}, {}]", jf(min), jf(max)))
        }
        ("minecraft:trapezoid", Some(min), Some(max)) if of("plateau").is_some_and(|p| p > max - min) => {
            Read::err(format!("Plateau can at most be the full span: [{}, {}]", jf(min), jf(max)))
        }
        _ => Read::ok(v),
    }
}

/// `n` reals in double precision.
fn reals(v: &Nbt, n: usize, d: Known<'_>) -> Read {
    list(v, 0, NO_MAX, |e| read(&Shape::Double, e, d)).then(|l| {
        let Nbt::List(mut l) = l else { return Read::ok(l) };
        let wrong = format!("Input is not a list of {n} elements");
        match l.len() {
            len if len == n => Read::ok(Nbt::List(l)),
            len if len > n => {
                l.truncate(n);
                Read::partial(Nbt::List(l), wrong)
            }
            _ => Read::err(wrong),
        }
    })
}

/// A property of a block, by their names.
fn block_property(k: &str, v: &Nbt, d: Known<'_>) -> (Read, Read) {
    let block = match named(BLOCK, &Nbt::String(k.to_owned()), d) {
        Ok(id) => id,
        Err(e) => return (Read::err(e.clone()), Read::err(e)),
    };
    let value = match v.as_str() {
        None => Read::err(NOT_A_STRING),
        Some(name) => match d.and_then(|d| d.blocks.get(&block)) {
            Some(b) if !b.props.iter().any(|(p, _)| p == name) => {
                Read::err(format!("No property on {block} with name: {name}"))
            }
            _ => Read::ok(v.clone()),
        },
    };
    (Read::ok(Nbt::String(block)), value)
}

/// Quantity: a number, or an object whose `min` and `max` are optional, `min` not above `max`.
/// Two equal bounds are written as the number.
pub(crate) fn bounds(v: &Nbt, reals: bool, d: Known<'_>) -> Read {
    let one = |v: &Nbt| match number_in(v, d) {
        Some(n) if reals => Read::ok(Nbt::Double(n.as_f64())),
        Some(n) => Read::ok(Nbt::Int(n.as_i32())),
        None => Read::err(NOT_A_NUMBER),
    };
    let Nbt::Compound(map) = v else { return not_a_map(v).or_else(|| one(v)) };
    let mut wrong = Wrong::default();
    let mut bound = |key: &str| {
        let r = get(map, key).map(one)?;
        wrong.add(r.error);
        r.value
    };
    let (min, max) = (bound("min"), bound("max"));
    let error = wrong.message();
    let real = |v: &Nbt| number(v).map_or(0.0, Num::as_f64);
    let shown = |v: &Nbt| if reals { jd(real(v)) } else { (real(v) as i32).to_string() };
    let value = match (min, max) {
        (Some(a), Some(b)) if real(&a) > real(&b) => {
            let swapped =
                format!("Swapped bounds in range: Optional[{}] is higher than Optional[{}]", shown(&a), shown(&b));
            return Read { value: None, error: joined(error, Some(swapped)) };
        }
        (Some(a), Some(b)) if a == b => a,
        (min, max) => {
            let fields = min.map(|v| ("min".to_owned(), v)).into_iter();
            Nbt::Compound(fields.chain(max.map(|v| ("max".to_owned(), v))).collect())
        }
    };
    Read { value: Some(value), error }
}

/// Test of a collection: elements it holds, how many pass a test, its size.
fn collection(shape: &Shape, v: &Nbt, d: Known<'_>) -> Read {
    let Nbt::Compound(map) = v else { return not_a_map(v) };
    let mut out: Fields = Vec::with_capacity(3);
    let mut wrong = Wrong::default();
    let mut field = |key: &str, read: &dyn Fn(&Nbt) -> Read| {
        let Some(r) = get(map, key).map(read) else { return };
        wrong.add(r.error);
        out.extend(r.value.map(|v| (key.to_owned(), v)));
    };
    field("contains", &|v| list(v, 0, NO_MAX, |e| read(shape, e, d)));
    let counted = |e: &Nbt| {
        let Nbt::Compound(map) = e else { return not_a_map(e) };
        let test = get(map, "test").map_or_else(|| no_key("test", e), |v| read(shape, v, d));
        let count = get(map, "count").map_or_else(|| no_key("count", e), |v| bounds(v, false, d));
        let value = test.value.zip(count.value);
        Read {
            value: value.map(|(t, c)| Nbt::Compound(vec![("test".to_owned(), t), ("count".to_owned(), c)])),
            error: joined(count.error, test.error),
        }
    };
    field("count", &|v| list(v, 0, NO_MAX, counted));
    field("size", &|v| bounds(v, false, d));
    Read { value: Some(Nbt::Compound(out)), error: wrong.message() }
}

/// Player profile: a name, or an identity (known in full or in part) and an imposed appearance.
pub(crate) fn profile(v: &Nbt, d: Known<'_>) -> Read {
    let full = match v {
        Nbt::Compound(map) => {
            let id = get(map, "id").map(|v| ints(v, 4, d));
            let name = get(map, "name").map(player_name);
            let properties = get(map, "properties").map(|v| profile_properties(v, d));
            let error = |r: &Option<Read>| r.as_ref().and_then(|r| r.error.clone());
            let mut wrong = Wrong::default();
            for r in [&name, &id, &properties] {
                wrong.add(error(r));
            }
            let mut identified = true;
            let mut wrong = wrong.message();
            if wrong.is_some() {
                // Read first as an identity known in full, whose messages come after.
                let mut in_full = Wrong::default();
                for (key, r) in [("id", &id), ("name", &name)] {
                    in_full.add(if r.is_none() { no_key(key, v).error } else { error(r) });
                    identified &= r.as_ref().is_some_and(|r| r.value.is_some());
                }
                in_full.add(error(&properties));
                wrong = joined(wrong, in_full.message());
            }
            let value = |r: Option<Read>| r.and_then(|r| r.value);
            let mut out: Fields = Vec::new();
            out.extend(value(name).map(|v| ("name".to_owned(), v)));
            out.extend(value(id).map(|v| ("id".to_owned(), v)));
            let properties = value(properties).filter(|v| !Def::NoElement.is(v));
            out.extend(properties.map(|v| ("properties".to_owned(), v)));
            let mut look = Wrong::default();
            record_into(PROFILE_LOOK, map, v, d, &mut out, &mut look);
            Read { value: identified.then_some(Nbt::Compound(out)), error: joined(look.message(), wrong) }
        }
        v => not_a_map(v),
    };
    full.or_else(|| player_name(v).map(|name| Nbt::Compound(vec![("name".to_owned(), name)])))
}

/// Properties of a profile: a list, or names to their values; those of a same name follow each
/// other.
fn profile_properties(v: &Nbt, d: Known<'_>) -> Read {
    let by_name = match v {
        Nbt::Compound(_) => {
            let values = |k: &str, v: &Nbt| {
                (Read::ok(Nbt::String(k.to_owned())), list(v, 0, NO_MAX, |e| read(&Shape::Str(NO_MAX), e, d)))
            };
            entries(v, values, |k| format!("'{k}'")).then(|v| {
                let Nbt::Compound(names) = v else { return Read::ok(v) };
                if names.len() > MAX_PROPERTIES {
                    let count = names.len();
                    return Read::err(format!("Cannot have more than {MAX_PROPERTIES} properties, but was {count}"));
                }
                let property = |name: &str, value: &Nbt| {
                    Nbt::Compound(vec![
                        ("name".to_owned(), Nbt::String(name.to_owned())),
                        ("value".to_owned(), value.clone()),
                    ])
                };
                Read::ok(Nbt::List(
                    names
                        .iter()
                        .flat_map(|(name, values)| {
                            let values = elements(values).unwrap_or_default().into_owned();
                            values.into_iter().map(|v| property(name, &v)).collect::<Vec<_>>()
                        })
                        .collect(),
                ))
            })
        }
        v => not_a_map(v),
    };
    by_name.or_else(|| read(&PROFILE_PROPERTIES, v, d)).map(|v| {
        let Nbt::List(l) = v else { return v };
        let mut names: Vec<Option<String>> = Vec::new();
        for p in &l {
            let name = p.get("name").and_then(Nbt::as_str).map(str::to_owned);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let mut l = l;
        l.sort_by_key(|p| names.iter().position(|n| n.as_deref() == p.get("name").and_then(Nbt::as_str)));
        Nbt::List(l)
    })
}

// ---------------------------------------------------------------------------------------------
// Components

/// Value of the component `id` (with or without `minecraft:`), checked against the registries of `d` when given.
/// `None`: this component is never saved.
pub fn component(id: &str, v: &Nbt, d: Known<'_>) -> Option<Read> {
    shape_of(id.strip_prefix("minecraft:").unwrap_or(id)).map(|shape| read(shape, v, d))
}
