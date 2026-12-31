//! Network form of the component values `component_schema` describes, in both directions. The
//! fields of a record are sent in the order of their description, an optional field after a
//! boolean telling its presence, a field with a default always; a component without a network
//! form of its own travels as the NBT of its save form.

use rc_proto::nbt::Nbt;
use rc_proto::varint::{read_varint, write_varint};
use rc_proto::{Decode, Reader};

use crate::component_schema::{
    BLOCK_PREDICATE, COMPONENT, EFFECT_DETAILS, ENCHANTMENT, Field, ITEM, Need, POTION_FIELDS, PREDICATE, PROFILE_LOOK,
    PROFILE_PROPERTIES, SIGN_FIELDS, Shape, predicate_shape_of, shape_of, unsaved_shape_of,
};
use crate::component_value::{Fields, elements, object_of_text, tag_text};

/// Numbers of the registry entries, as both sides of a connection know them.
pub trait RegistryIds {
    fn id(&self, registry: &str, name: &str) -> Option<i32>;
    fn name(&self, registry: &str, id: i32) -> Option<&str>;
}

/// Values nested in one another (stacks, exact components of a block test, hidden effects) past
/// which they are neither sent nor read: as deep as our client reads, and a chain a hostile client
/// must not make endless.
const MAX_NESTING: u32 = 16;

fn short(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

fn sent_shape_of(id: &str) -> Option<&'static Shape> {
    shape_of(short(id)).or_else(|| unsaved_shape_of(short(id)))
}

/// Network value of the component `id` (`minecraft:…`). `None`: unknown component, or a value
/// naming what the registries do not hold.
pub fn encode(id: &str, v: &Nbt, ids: &dyn RegistryIds) -> Option<Vec<u8>> {
    encode_nested(id, v, ids, 0)
}

fn encode_nested(id: &str, v: &Nbt, ids: &dyn RegistryIds, nesting: u32) -> Option<Vec<u8>> {
    let shape = sent_shape_of(id)?;
    let mut w = Vec::new();
    if (Writer { w: &mut w, ids, nesting }).value(shape, v).is_some() {
        return Some(w);
    }
    // Written in another way than the canonical one: brought to it first.
    let v = crate::component_value::read(shape, v, None).value?;
    w.clear();
    Writer { w: &mut w, ids, nesting }.value(shape, &v)?;
    Some(w)
}

/// Canonical value of the component `id` from its network value; `None` when it is not read to
/// its last byte.
pub fn decode(id: &str, bytes: &[u8], ids: &dyn RegistryIds) -> Option<Nbt> {
    decode_form(id, bytes, ids, false)
}

/// [`decode`] of a value written as 26.3 sent it, `ids` giving the names of its numbers.
pub fn decode_26_3(id: &str, bytes: &[u8], ids: &dyn RegistryIds) -> Option<Nbt> {
    decode_form(id, bytes, ids, true)
}

fn decode_form(id: &str, bytes: &[u8], ids: &dyn RegistryIds, form_26_3: bool) -> Option<Nbt> {
    let shape = sent_shape_of(id)?;
    let mut r = Reader::new(bytes);
    let v = ValueReader { r: &mut r, ids, nesting: 0, form_26_3 }.component(id)?;
    if !r.is_empty() {
        return None;
    }
    crate::component_value::read(shape, &v, None).value
}

struct Writer<'a> {
    w: &'a mut Vec<u8>,
    ids: &'a dyn RegistryIds,
    nesting: u32,
}

impl Writer<'_> {
    fn int(&mut self, v: i32) {
        write_varint(self.w, v);
    }

    fn bool(&mut self, v: bool) {
        self.w.push(u8::from(v));
    }

    fn nbt(&mut self, v: &Nbt) {
        rc_proto::nbt::write(self.w, Some(v));
    }

    fn string(&mut self, v: &Nbt) -> Option<()> {
        rc_proto::write_str(self.w, v.as_str()?);
        Some(())
    }

    fn entry(&mut self, registry: &str, v: &Nbt) -> Option<()> {
        let id = self.ids.id(registry, v.as_str()?)?;
        self.int(id);
        Some(())
    }

    fn list(&mut self, shape: &Shape, v: &Nbt) -> Option<()> {
        let Nbt::List(l) = v else { return None };
        self.int(l.len() as i32);
        l.iter().try_for_each(|e| self.value(shape, e))
    }

    /// The canonical value `v` of format `shape`.
    fn value(&mut self, shape: &Shape, v: &Nbt) -> Option<()> {
        match shape {
            Shape::Unit => matches!(v, Nbt::Compound(_)).then_some(())?,
            Shape::Bool => {
                let Nbt::Byte(b) = v else { return None };
                self.bool(*b != 0);
            }
            Shape::Int(..) | Shape::AnyInt => {
                let Nbt::Int(i) = v else { return None };
                self.int(*i);
            }
            Shape::WideInt | Shape::Color => {
                let Nbt::Int(i) = v else { return None };
                self.w.extend_from_slice(&i.to_be_bytes());
            }
            Shape::Long => {
                let Nbt::Long(i) = v else { return None };
                self.w.extend_from_slice(&i.to_be_bytes());
            }
            Shape::Float(..) | Shape::AnyFloat => {
                let Nbt::Float(f) = v else { return None };
                self.w.extend_from_slice(&f.to_be_bytes());
            }
            Shape::Double => {
                let Nbt::Double(f) = v else { return None };
                self.w.extend_from_slice(&f.to_be_bytes());
            }
            Shape::UnsignedByte => {
                let Nbt::Byte(b) = v else { return None };
                self.int(i32::from(*b as u8));
            }
            Shape::Str(_) | Shape::PlayerName | Shape::Ident => self.string(v)?,
            Shape::Enum(names) => {
                let s = v.as_str()?;
                self.int(names.iter().find(|(n, _)| *n == s)?.1);
            }
            Shape::Named(registry) | Shape::Held(registry) => self.entry(registry, v)?,
            Shape::HeldOr(registry, direct) => match (v, direct) {
                (Nbt::String(name), _) => {
                    let id = self.ids.id(registry, name)?;
                    self.int(id + 1);
                }
                (v, Some(direct)) => {
                    self.int(0);
                    self.value(direct, v)?;
                }
                _ => return None,
            },
            Shape::Set(registry) => match v {
                Nbt::String(s) if s.starts_with('#') => {
                    self.int(0);
                    rc_proto::write_str(self.w, &s[1..]);
                }
                Nbt::String(_) => {
                    self.int(2);
                    self.entry(registry, v)?;
                }
                Nbt::List(l) => {
                    self.int(l.len() as i32 + 1);
                    l.iter().try_for_each(|e| self.entry(registry, e))?;
                }
                _ => return None,
            },
            Shape::Text | Shape::PageText => match v {
                Nbt::String(_) | Nbt::Compound(_) => self.nbt(v),
                _ => return None,
            },
            Shape::Record(fields) => self.record(fields, v)?,
            Shape::Sub(shape) => self.value(shape, v)?,
            Shape::List(shape, ..) | Shape::Distinct(shape) => self.list(shape, v)?,
            Shape::Four(shape) => {
                let Nbt::List(l) = v else { return None };
                (l.len() == 4).then_some(())?;
                l.iter().try_for_each(|e| self.value(shape, e))?;
            }
            Shape::OneOrMore(shape) => match v {
                Nbt::List(_) => self.list(shape, v)?,
                v => {
                    self.int(1);
                    self.value(shape, v)?;
                }
            },
            Shape::Map(shape) => {
                let Nbt::Compound(f) = v else { return None };
                self.int(f.len() as i32);
                for (k, v) in f {
                    rc_proto::write_str(self.w, k);
                    self.value(shape, v)?;
                }
            }
            Shape::Levels => {
                let Nbt::Compound(f) = v else { return None };
                // An enchantment the registries no longer hold goes alone.
                let known: Vec<(i32, &Nbt)> =
                    f.iter().filter_map(|(k, v)| Some((self.ids.id(ENCHANTMENT, k)?, v))).collect();
                self.int(known.len() as i32);
                for (id, level) in known {
                    let Nbt::Int(level) = level else { return None };
                    self.int(id);
                    self.int(*level);
                }
            }
            Shape::Filterable(shape) => {
                self.value(shape, v.get("raw")?)?;
                self.optional(shape, v.get("filtered"))?;
            }
            Shape::Provided(shape) => {
                let constant = !matches!(v, Nbt::String(_));
                self.bool(constant);
                if constant { self.value(shape, v)? } else { self.string(v)? }
            }
            Shape::Template => self.template(v)?,
            Shape::Slots => {
                let Nbt::List(l) = v else { return None };
                let slot = |e: &Nbt| e.get("slot").and_then(Nbt::as_i64).and_then(|s| u8::try_from(s).ok());
                let last = match l.last() {
                    Some(e) => i32::from(slot(e)?) + 1,
                    None => 0,
                };
                self.int(last);
                let mut next = 0;
                for e in l {
                    let at = i32::from(slot(e)?);
                    // Slots in order, each once.
                    (at >= next).then_some(())?;
                    self.w.resize(self.w.len() + (at - next) as usize, 0);
                    self.bool(true);
                    self.template(e.get("item")?)?;
                    next = at + 1;
                }
            }
            Shape::Potion => {
                if v.get("custom_effects")
                    .is_some_and(|l| elements(l).unwrap_or_default().iter().any(|e| e.get("hidden_effect").is_some()))
                {
                    return None;
                }
                self.record(POTION_FIELDS, v)?;
            }
            Shape::HiddenEffect => self.record(EFFECT_DETAILS, v)?,
            Shape::Sign => self.record(SIGN_FIELDS, v)?,
            Shape::Profile => self.profile(v)?,
            Shape::FreeData => matches!(v, Nbt::Compound(_)).then(|| self.nbt(v))?,
            Shape::Saved(shape) => {
                // Sent as it is saved: only its canonical form is.
                let r = crate::component_value::read(shape, v, None).value?;
                self.nbt(&r);
            }
            Shape::TypedData(registry) => {
                let Nbt::Compound(f) = v else { return None };
                self.entry(registry, v.get("id")?)?;
                self.nbt(&Nbt::Compound(f.iter().filter(|(k, _)| k != "id").cloned().collect()));
            }
            Shape::Kinds(kinds) => {
                let name = v.get("type")?.as_str()?;
                let (_, id, fields) = kinds.cases.iter().find(|(n, ..)| *n == name)?;
                self.int(*id);
                self.record(fields, v)?;
            }
            Shape::BlockPos => {
                let Nbt::IntArray(p) = v else { return None };
                let &[x, y, z] = &p[..] else { return None };
                let packed =
                    (i64::from(x) & 0x3FF_FFFF) << 38 | (i64::from(z) & 0x3FF_FFFF) << 12 | (i64::from(y) & 0xFFF);
                self.w.extend_from_slice(&packed.to_be_bytes());
            }
            Shape::PropertyMatch => {
                let exact = matches!(v, Nbt::String(_));
                self.bool(exact);
                if exact {
                    self.string(v)?;
                } else {
                    for bound in ["min", "max"] {
                        self.optional(&Shape::Str(usize::MAX), v.get(bound))?;
                    }
                }
            }
            Shape::ObjectText => {
                let data = object_of_text(v.as_str()?)?;
                self.nbt(&data);
            }
            Shape::ExactComponents => {
                let Nbt::Compound(f) = v else { return None };
                self.int(f.len() as i32);
                if self.nesting >= MAX_NESTING {
                    return None;
                }
                for (k, v) in f {
                    let bytes = encode_nested(k, v, self.ids, self.nesting + 1)?;
                    let id = self.ids.id(COMPONENT, k)?;
                    self.int(id);
                    self.w.extend_from_slice(&bytes);
                }
            }
            Shape::Predicates => {
                let Nbt::Compound(f) = v else { return None };
                self.int(f.len() as i32);
                for (k, v) in f {
                    let own = predicate_shape_of(short(k)).is_some();
                    self.bool(own);
                    let id = self.ids.id(if own { PREDICATE } else { COMPONENT }, k)?;
                    self.int(id);
                    let v = crate::component_value::predicate(short(k), v, None).value?;
                    self.nbt(&v);
                }
            }
            Shape::Block => self.record(BLOCK_PREDICATE, v)?,
            // Never sent apart from the NBT of the value that holds them.
            Shape::NamedMap(..)
            | Shape::BlockProperties
            | Shape::Bounds(_)
            | Shape::Collection(_)
            | Shape::FloatProvider(_)
            | Shape::Reals(_) => return None,
        }
        Some(())
    }

    fn optional(&mut self, shape: &Shape, v: Option<&Nbt>) -> Option<()> {
        self.bool(v.is_some());
        v.map_or(Some(()), |v| self.value(shape, v))
    }

    fn record(&mut self, fields: &[Field], v: &Nbt) -> Option<()> {
        if !matches!(v, Nbt::Compound(_)) {
            return None;
        }
        for f in fields {
            let given = v.get(f.name);
            match f.need {
                Need::Required => self.value(&f.shape, given?)?,
                Need::Optional | Need::Lenient => self.optional(&f.shape, given)?,
                Need::Or(def) | Need::LenientOr(def) | Need::Always(def) => match given {
                    Some(v) => self.value(&f.shape, v)?,
                    None => self.value(&f.shape, &def.nbt())?,
                },
                Need::Like(other) => match given.or_else(|| v.get(other)) {
                    Some(v) => self.value(&f.shape, v)?,
                    None => self.bool(true),
                },
            }
        }
        Some(())
    }

    /// Stack template: item, quantity, components added then removed.
    fn template(&mut self, v: &Nbt) -> Option<()> {
        if self.nesting >= MAX_NESTING {
            return None;
        }
        self.entry(ITEM, v.get("id")?)?;
        let count = match v.get("count") {
            Some(Nbt::Int(n)) => *n,
            Some(_) => return None,
            None => 1,
        };
        self.int(count);
        let (added, removed) = encode_patch_nested(v.get("components"), self.ids, self.nesting + 1);
        self.int(added.len() as i32);
        self.int(removed.len() as i32);
        for (id, bytes) in added {
            self.int(id);
            self.w.extend_from_slice(&bytes);
        }
        removed.into_iter().for_each(|id| self.int(id));
        Some(())
    }

    fn profile(&mut self, v: &Nbt) -> Option<()> {
        if !matches!(v, Nbt::Compound(_)) {
            return None;
        }
        let uuid = |w: &mut Vec<u8>, id: &Nbt| {
            let Nbt::IntArray(ints) = id else { return None };
            (ints.len() == 4).then(|| ints.iter().for_each(|i| w.extend_from_slice(&i.to_be_bytes())))
        };
        let (id, name) = (v.get("id"), v.get("name"));
        self.bool(id.is_some() && name.is_some());
        if let (Some(id), Some(name)) = (id, name) {
            uuid(self.w, id)?;
            self.string(name)?;
        } else {
            self.optional(&Shape::PlayerName, name)?;
            self.bool(id.is_some());
            if let Some(id) = id {
                uuid(self.w, id)?;
            }
        }
        match v.get("properties") {
            Some(l) => self.value(&PROFILE_PROPERTIES, l)?,
            None => self.int(0),
        }
        self.record(PROFILE_LOOK, v)
    }
}

/// Components added (number, network value) and removed (number) by a stack's patch; those the
/// registries do not hold are left out.
#[allow(clippy::type_complexity)]
pub fn encode_patch(patch: Option<&Nbt>, ids: &dyn RegistryIds) -> (Vec<(i32, Vec<u8>)>, Vec<i32>) {
    encode_patch_nested(patch, ids, 0)
}

#[allow(clippy::type_complexity)]
fn encode_patch_nested(patch: Option<&Nbt>, ids: &dyn RegistryIds, nesting: u32) -> (Vec<(i32, Vec<u8>)>, Vec<i32>) {
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    if let Some(Nbt::Compound(f)) = patch {
        for (k, v) in f {
            if let Some(name) = k.strip_prefix('!') {
                removed.extend(ids.id(COMPONENT, name));
            } else if let Some(id) = ids.id(COMPONENT, k)
                && let Some(bytes) = encode_nested(k, v, ids, nesting)
            {
                added.push((id, bytes));
            }
        }
    }
    (added, removed)
}

struct ValueReader<'a, 'r> {
    r: &'a mut Reader<'r>,
    ids: &'a dyn RegistryIds,
    nesting: u32,
    /// Three components were sent otherwise in 26.3 ([`Self::record_26_3`]).
    form_26_3: bool,
}

impl ValueReader<'_, '_> {
    fn int(&mut self) -> Option<i32> {
        read_varint(self.r).ok()
    }

    fn bool(&mut self) -> Option<bool> {
        bool::decode(self.r).ok()
    }

    fn nbt(&mut self) -> Option<Nbt> {
        rc_proto::nbt::read(self.r).ok()?
    }

    fn compound(&mut self) -> Option<Nbt> {
        self.nbt().filter(|v| matches!(v, Nbt::Compound(_)))
    }

    fn string(&mut self) -> Option<Nbt> {
        Some(Nbt::String(rc_proto::read_str(self.r, 32767).ok()?.to_owned()))
    }

    fn entry_name(&mut self, registry: &str) -> Option<String> {
        let id = self.int()?;
        self.ids.name(registry, id).map(str::to_owned)
    }

    fn entry(&mut self, registry: &str) -> Option<Nbt> {
        self.entry_name(registry).map(Nbt::String)
    }

    /// Number of elements announced, at most `max`.
    fn count(&mut self, max: usize) -> Option<usize> {
        usize::try_from(self.int()?).ok().filter(|&n| n <= max)
    }

    fn list(&mut self, shape: &Shape, max: usize) -> Option<Nbt> {
        let n = self.count(max)?;
        let mut out = Vec::new();
        for _ in 0..n {
            out.push(self.value(shape)?);
        }
        Some(Nbt::List(out))
    }

    fn optional(&mut self, shape: &Shape) -> Option<Option<Nbt>> {
        if self.bool()? { self.value(shape).map(Some) } else { Some(None) }
    }

    fn uuid(&mut self) -> Option<Nbt> {
        let ints: Option<Vec<i32>> = (0..4).map(|_| i32::decode(self.r).ok()).collect();
        Some(Nbt::IntArray(ints?))
    }

    /// A value of format `shape`, in a form its disk reading takes.
    fn value(&mut self, shape: &Shape) -> Option<Nbt> {
        Some(match shape {
            Shape::Unit => Nbt::Compound(Vec::new()),
            Shape::Bool => Nbt::Byte(i8::from(self.bool()?)),
            Shape::Int(..) | Shape::AnyInt => Nbt::Int(self.int()?),
            Shape::WideInt | Shape::Color => Nbt::Int(i32::decode(self.r).ok()?),
            Shape::Long => Nbt::Long(i64::decode(self.r).ok()?),
            Shape::Float(..) | Shape::AnyFloat => Nbt::Float(f32::decode(self.r).ok()?),
            Shape::Double => Nbt::Double(f64::decode(self.r).ok()?),
            Shape::UnsignedByte => Nbt::Byte(self.int()?.clamp(0, 255) as u8 as i8),
            Shape::Str(_) | Shape::PlayerName | Shape::Ident => self.string()?,
            Shape::Enum(names) => {
                let id = self.int()?;
                let named = names.iter().find(|(_, i)| *i == id).or_else(|| names.first())?;
                Nbt::String(named.0.to_owned())
            }
            Shape::Named(registry) | Shape::Held(registry) => self.entry(registry)?,
            Shape::HeldOr(registry, direct) => match self.int()? {
                0 => self.value((*direct)?)?,
                id => Nbt::String(self.ids.name(registry, id.checked_sub(1)?)?.to_owned()),
            },
            Shape::Set(registry) => match self.int()? {
                0 => {
                    let Nbt::String(tag) = self.string()? else { return None };
                    Nbt::String(format!("#{tag}"))
                }
                n => {
                    let mut out = Vec::new();
                    for _ in 1..n {
                        out.push(self.entry(registry)?);
                    }
                    (n > 0).then_some(Nbt::List(out))?
                }
            },
            Shape::Text | Shape::PageText => self.nbt()?,
            Shape::Record(fields) => self.record(fields, Vec::new())?,
            Shape::Sub(shape) => self.value(shape)?,
            Shape::List(shape, _, max) => self.list(shape, *max)?,
            Shape::Distinct(shape) | Shape::OneOrMore(shape) => self.list(shape, usize::MAX)?,
            Shape::Four(shape) => {
                let four: Option<Vec<Nbt>> = (0..4).map(|_| self.value(shape)).collect();
                Nbt::List(four?)
            }
            Shape::Map(shape) => {
                let n = self.count(usize::MAX)?;
                let mut out: Fields = Vec::new();
                for _ in 0..n {
                    let key = rc_proto::read_str(self.r, 32767).ok()?.to_owned();
                    out.push((key, self.value(shape)?));
                }
                Nbt::Compound(out)
            }
            Shape::Levels => {
                let n = self.count(usize::MAX)?;
                let mut out: Fields = Vec::new();
                for _ in 0..n {
                    let name = self.entry_name(ENCHANTMENT)?;
                    out.push((name, Nbt::Int(self.int()?)));
                }
                Nbt::Compound(out)
            }
            Shape::Filterable(shape) => {
                let mut out = vec![("raw".to_owned(), self.value(shape)?)];
                out.extend(self.optional(shape)?.map(|v| ("filtered".to_owned(), v)));
                Nbt::Compound(out)
            }
            Shape::Provided(shape) => {
                if self.bool()? {
                    self.value(shape)?
                } else {
                    self.string()?
                }
            }
            Shape::Template => self.template()?,
            Shape::Slots => {
                let n = self.count(256)?;
                let mut out = Vec::new();
                for slot in 0..n {
                    if self.bool()? {
                        let item = self.template()?;
                        out.push(Nbt::Compound(vec![
                            ("slot".to_owned(), Nbt::Int(slot as i32)),
                            ("item".to_owned(), item),
                        ]));
                    }
                }
                Nbt::List(out)
            }
            Shape::Potion => self.record(POTION_FIELDS, Vec::new())?,
            Shape::HiddenEffect => self.hidden_effect()?,
            Shape::Sign => self.record(SIGN_FIELDS, Vec::new())?,
            Shape::Profile => self.profile()?,
            Shape::FreeData => self.compound()?,
            Shape::Saved(_) => self.nbt()?,
            Shape::TypedData(registry) => {
                let id = self.entry(registry)?;
                let Nbt::Compound(mut f) = self.compound()? else { return None };
                f.retain(|(k, _)| k != "id");
                f.insert(0, ("id".to_owned(), id));
                Nbt::Compound(f)
            }
            Shape::Kinds(kinds) => {
                let id = self.int()?;
                let case = kinds.cases.iter().find(|(_, i, _)| *i == id);
                // Out of a built-in registry nothing is known; a name of the format has a first one.
                let first = if kinds.registry.is_none() { kinds.cases.first() } else { None };
                let (name, _, fields) = case.or(first)?;
                self.record(fields, vec![("type".to_owned(), Nbt::String((*name).to_owned()))])?
            }
            Shape::BlockPos => {
                let v = i64::decode(self.r).ok()?;
                Nbt::IntArray(vec![(v >> 38) as i32, (v << 52 >> 52) as i32, (v << 26 >> 38) as i32])
            }
            Shape::PropertyMatch => {
                if self.bool()? {
                    self.string()?
                } else {
                    let mut out: Fields = Vec::new();
                    for bound in ["min", "max"] {
                        out.extend(self.optional(&Shape::Str(usize::MAX))?.map(|v| (bound.to_owned(), v)));
                    }
                    Nbt::Compound(out)
                }
            }
            Shape::ObjectText => Nbt::String(tag_text(&self.compound()?)),
            Shape::ExactComponents => self.nested(|r| {
                let n = r.count(usize::MAX)?;
                let mut out: Fields = Vec::new();
                for _ in 0..n {
                    let name = r.entry_name(COMPONENT)?;
                    let v = r.component(&name)?;
                    out.push((name, v));
                }
                Some(Nbt::Compound(out))
            })?,
            Shape::Predicates => {
                let n = self.count(64)?;
                let mut out: Fields = Vec::new();
                for _ in 0..n {
                    let own = self.bool()?;
                    let name = self.entry_name(if own { PREDICATE } else { COMPONENT })?;
                    out.push((name, self.nbt()?));
                }
                Nbt::Compound(out)
            }
            Shape::Block => self.record(BLOCK_PREDICATE, Vec::new())?,
            Shape::NamedMap(..)
            | Shape::BlockProperties
            | Shape::Bounds(_)
            | Shape::Collection(_)
            | Shape::FloatProvider(_)
            | Shape::Reals(_) => return None,
        })
    }

    /// The value of the component `id`.
    fn component(&mut self, id: &str) -> Option<Nbt> {
        match sent_shape_of(id)? {
            Shape::Record(fields)
                if self.form_26_3 && matches!(short(id), "tooltip_display" | "consumable" | "equippable") =>
            {
                self.record_26_3(fields)
            }
            shape => self.value(shape),
        }
    }

    /// These records in 26.3: their sounds were always there, and the lines of a tooltip always split.
    fn record_26_3(&mut self, fields: &[Field]) -> Option<Nbt> {
        let mut out: Fields = Vec::new();
        for f in fields.iter().filter(|f| f.name != "split_lines") {
            let v = match f.need {
                Need::Optional if !matches!(f.name, "sound" | "equip_sound" | "shearing_sound") => {
                    self.optional(&f.shape)?
                }
                _ => Some(self.value(&f.shape)?),
            };
            out.extend(v.map(|v| (f.name.to_owned(), v)));
        }
        Some(Nbt::Compound(out))
    }

    fn record(&mut self, fields: &[Field], mut out: Fields) -> Option<Nbt> {
        for f in fields {
            let v = match f.need {
                Need::Optional | Need::Lenient => self.optional(&f.shape)?,
                _ => Some(self.value(&f.shape)?),
            };
            out.extend(v.map(|v| (f.name.to_owned(), v)));
        }
        Some(Nbt::Compound(out))
    }

    /// One level deeper, refused past [`MAX_NESTING`].
    fn nested(&mut self, read: impl FnOnce(&mut Self) -> Option<Nbt>) -> Option<Nbt> {
        if self.nesting >= MAX_NESTING {
            return None;
        }
        self.nesting += 1;
        let v = read(self);
        self.nesting -= 1;
        v
    }

    fn hidden_effect(&mut self) -> Option<Nbt> {
        self.nested(|r| r.record(EFFECT_DETAILS, Vec::new()))
    }

    fn template(&mut self) -> Option<Nbt> {
        self.nested(Self::template_fields)
    }

    fn template_fields(&mut self) -> Option<Nbt> {
        let id = self.entry(ITEM)?;
        let count = self.int()?;
        let (added, removed) = (self.count(usize::MAX)?, self.count(usize::MAX)?);
        let mut patch: Fields = Vec::new();
        for _ in 0..added {
            let name = self.entry_name(COMPONENT)?;
            let v = self.component(&name)?;
            patch.push((name, v));
        }
        for _ in 0..removed {
            let name = self.entry_name(COMPONENT)?;
            patch.push((format!("!{name}"), Nbt::Compound(Vec::new())));
        }
        Some(Nbt::Compound(vec![
            ("id".to_owned(), id),
            ("count".to_owned(), Nbt::Int(count)),
            ("components".to_owned(), Nbt::Compound(patch)),
        ]))
    }

    fn profile(&mut self) -> Option<Nbt> {
        let mut out: Fields = Vec::new();
        if self.bool()? {
            out.push(("id".to_owned(), self.uuid()?));
            out.push(("name".to_owned(), self.string()?));
        } else {
            out.extend(self.optional(&Shape::PlayerName)?.map(|v| ("name".to_owned(), v)));
            if self.bool()? {
                out.push(("id".to_owned(), self.uuid()?));
            }
        }
        out.push(("properties".to_owned(), self.value(&PROFILE_PROPERTIES)?));
        self.record(PROFILE_LOOK, out)
    }
}
