//! Reading of a file's data with the map, and walk over what they hold.
//!
//! Before the rules, [`read`] reads the data the way the game's conversion does: identifiers get
//! their namespace, an item stack's tag gets the identifiers its item implies, an objective's
//! criterion is taken apart, and what does not read as the map says is put aside, out of the
//! rules' sight. It is put aside in place, under a marked key, so that a rule can still find it
//! ([`unread`]) and that it comes back at the end ([`restore`]). A rule may write a value out and
//! have it read again ([`write_out`], [`read_again`]), like the game's.
//!
//! [`visit`] calls back on every piece of data the map knows, innermost first: a rule sees the
//! nested values of its node already converted, and what it creates or moves is not visited again.

use std::borrow::Cow;

use rc_proto::nbt::Nbt;

use crate::chain::Fixed;
use crate::kind::Kind;
use crate::map::{self, Layouts, Node, Schema};
use crate::ranges::v1_21_2::text::free_lone_page;
use crate::ranges::{as_i32, compound, field_mut, remove, set};

/// First char of the keys the conversion adds. A saved key that already starts with it gets one
/// more for the time of the conversion: two marks, never one of the keys below.
const MARK: char = '\u{1}';
/// Prefix of a field put aside: one that did not read, or the copy of one that a later rule
/// moves without its holder being read again ([`map::leaves_a_copy`]).
const HIDDEN: &str = "\u{1}unread:";
/// Entry of a compound the map knew nothing of when it was read (a block entity of unknown
/// identifier): left alone until it is read again, even if a later map knows it.
const LEFT_ALONE: &str = "\u{1}left alone";

/// How much of a value reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Grade {
    Nothing,
    /// Some elements of a list, or entries of a compound, do not read. Only the outermost value
    /// is ever read in part; inside a field, a value that does not read whole is put aside.
    Part,
    Whole,
}

/// A node of the map, in the schema of the kind whose layout it belongs to.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    node: Node,
    schema: Schema,
    layouts: Layouts<'a>,
    /// Entries of compounds are read in the order they are in, not in the one of the game's tables.
    in_order: bool,
}

impl<'a> Place<'a> {
    /// Data of `kind`.
    pub(crate) fn of(kind: Kind, layouts: Layouts<'a>) -> Place<'a> {
        Place { node: Node::Of(kind), schema: layouts.schema(kind), layouts, in_order: true }
    }

    /// Another node of the same layout.
    fn to(self, node: Node) -> Place<'a> {
        Place { node, ..self }
    }

    /// The layout of `kind`, found here.
    fn shape_of(self, kind: Kind) -> Place<'a> {
        let schema = self.layouts.schema(kind);
        Place { node: map::shape(kind, schema), schema, ..self }
    }

    /// What the key of `value` picks in a choice.
    fn case_of(self, value: &Nbt) -> Option<Place<'a>> {
        let Node::Choice { key, namespaced, cases, plain } = self.node else { return None };
        let id = value.get(key)?.as_str()?;
        map::choice(id, namespaced, cases, plain, self.schema).map(|node| self.to(node))
    }

    /// Where the map puts the field `name` of `value`, itself at this place.
    fn field(self, name: &str, value: &Nbt) -> Option<Place<'a>> {
        match self.node {
            Node::Of(kind) => self.shape_of(kind).field(name, value),
            Node::Fields(fields) | Node::Required(fields) => {
                fields.iter().find(|(field, _)| *field == name).map(|(_, node)| self.to(*node))
            }
            Node::All(parts) => parts.iter().find_map(|part| self.to(*part).field(name, value)),
            Node::Either(options) => options.iter().map(|o| self.to(*o)).find(|o| o.reads(value))?.field(name, value),
            Node::Choice { .. } => self.case_of(value)?.field(name, value),
            _ => None,
        }
    }

    /// The part of `holder`, itself at this place, at `path`: names of fields, from the outermost
    /// one. `None` when it is not there, or where the map lists nothing.
    fn part<'v>(self, holder: &'v mut Nbt, path: &[&str]) -> Option<(Place<'a>, &'v mut Nbt)> {
        let (mut place, mut part) = (self, holder);
        for name in path {
            place = place.field(name, part)?;
            part = field_mut(part, name)?;
        }
        Some((place, part))
    }

    /// The whole of `value` reads here.
    pub(crate) fn reads(self, value: &Nbt) -> bool {
        self.grade(value) == Grade::Whole
    }

    /// How much of `value` reads here, before its identifiers are completed. An optional field
    /// never counts: one that does not read is just put aside.
    pub(crate) fn grade(self, value: &Nbt) -> Grade {
        let whole_if = |reads: bool| if reads { Grade::Whole } else { Grade::Nothing };
        match self.node {
            Node::Of(Kind::ItemStack) if matches!(value, Nbt::String(_)) => {
                whole_if(self.layouts.schema(Kind::ItemStack).stacks_have_components())
            }
            Node::Of(kind) => self.shape_of(kind).grade(value),
            Node::List(inner) => {
                let inner = self.to(*inner);
                let whole = match value {
                    Nbt::List(items) => items.iter().all(|item| inner.reads(item)),
                    // Number arrays read as lists of numbers.
                    Nbt::ByteArray(a) => a.is_empty() || inner.reads(&Nbt::Byte(0)),
                    Nbt::IntArray(a) => a.is_empty() || inner.reads(&Nbt::Int(0)),
                    Nbt::LongArray(a) => a.is_empty() || inner.reads(&Nbt::Long(0)),
                    _ => return Grade::Nothing,
                };
                if whole { Grade::Whole } else { Grade::Part }
            }
            Node::Fields(_) => whole_if(matches!(value, Nbt::Compound(_))),
            Node::Required(fields) => fields
                .iter()
                .map(|(name, inner)| value.get(name).map_or(Grade::Nothing, |v| self.to(*inner).grade(v)))
                .min()
                .unwrap_or(Grade::Nothing),
            Node::Values(inner) | Node::KeysOf(_, inner) | Node::NamespacedKeys(inner) => {
                let Nbt::Compound(entries) = value else { return Grade::Nothing };
                let inner = self.to(*inner);
                let mut live = entries.iter().filter(|(key, _)| !key.starts_with(HIDDEN));
                if live.all(|(_, v)| inner.reads(v)) { Grade::Whole } else { Grade::Part }
            }
            Node::Namespaced | Node::Text => whole_if(matches!(value, Nbt::String(_))),
            Node::Number => whole_if(as_i32(value).is_some()),
            Node::Either(options) => options.iter().map(|o| self.to(*o).grade(value)).max().unwrap_or(Grade::Nothing),
            Node::All(parts) => parts.iter().map(|p| self.to(*p).grade(value)).min().unwrap_or(Grade::Whole),
            Node::Choice { .. } => self.case_of(value).map_or(Grade::Nothing, |case| case.grade(value)),
            Node::Plain => Grade::Whole,
        }
    }

    /// Reads `value`, which reads here: whole, or in part when `whole` is false (what does not
    /// read is then lost or put aside, see [`Node::List`] and [`Place::entries`]).
    fn read(self, value: &mut Nbt, whole: bool) {
        match self.node {
            Node::Of(kind) => {
                before_reading(kind, value, self.layouts.schema(kind));
                self.shape_of(kind).read(value, whole);
            }
            Node::List(inner) => {
                array_to_list(value);
                let Nbt::List(items) = value else { return };
                let inner = self.to(*inner);
                if !whole {
                    items.retain(|item| inner.grade(item) > Grade::Nothing);
                }
                items.iter_mut().for_each(|item| inner.read(item, whole));
            }
            Node::Fields(fields) => {
                let Nbt::Compound(entries) = value else { return };
                for (name, inner) in fields {
                    let Some(at) = entries.iter().position(|(key, _)| key == name) else { continue };
                    let inner = self.to(*inner);
                    if !inner.reads(&entries[at].1) {
                        entries[at].0 = hidden(name);
                        continue;
                    }
                    if map::leaves_a_copy(name, self.schema) {
                        let copy = entries[at].1.clone();
                        entries.push((hidden(name), copy));
                    }
                    inner.read(&mut entries[at].1, true);
                }
            }
            Node::Required(fields) => {
                for (name, inner) in fields {
                    if let Some(field) = field_mut(value, name) {
                        self.to(*inner).read(field, whole);
                    }
                }
            }
            Node::Values(inner) => self.to(*inner).entries(value, whole),
            Node::KeysOf(_, inner) | Node::NamespacedKeys(inner) => {
                self.to(*inner).entries(value, whole);
                let Nbt::Compound(entries) = value else { return };
                let mut completed = false;
                for (key, _) in entries.iter_mut().filter(|(key, _)| !key.starts_with(HIDDEN)) {
                    completed |= complete(key);
                }
                if completed {
                    keep_last_of_each_key(entries);
                }
            }
            Node::Namespaced => namespace_in_place(value),
            Node::Number => {
                if let Some(number) = as_i32(value) {
                    *value = Nbt::Int(number);
                }
            }
            Node::Either(options) => {
                let mut chosen = Node::Plain;
                let mut best = Grade::Nothing;
                for option in options {
                    let grade = self.to(*option).grade(value);
                    if grade > best {
                        (chosen, best) = (*option, grade);
                    }
                }
                if chosen == Node::Plain
                    && let Nbt::Compound(entries) = value
                {
                    entries.push((LEFT_ALONE.to_owned(), Nbt::Byte(1)));
                }
                self.to(chosen).read(value, best == Grade::Whole);
            }
            Node::All(parts) => parts.iter().for_each(|part| self.to(*part).read(value, whole)),
            Node::Choice { key, namespaced, .. } => {
                let Some(case) = self.case_of(value) else { return };
                if namespaced && let Some(id) = field_mut(value, key) {
                    namespace_in_place(id);
                }
                case.read(value, whole);
            }
            Node::Text | Node::Plain => {}
        }
    }

    /// Reads every value of a compound, each at this place. Read in part, the game's oddity: an
    /// entry that does not read at all is put aside, and every whole one walked after it is LOST,
    /// while one that reads in part is put aside as well.
    fn entries(self, value: &mut Nbt, whole: bool) {
        let Nbt::Compound(entries) = value else { return };
        if !self.in_order {
            sort_like_the_game(entries, 16);
        }
        let mut broken = false;
        entries.retain_mut(|(key, v)| {
            let grade = if whole { Grade::Whole } else { self.grade(v) };
            match grade {
                Grade::Whole if broken => return false,
                Grade::Part if broken => key.insert_str(0, HIDDEN),
                Grade::Whole | Grade::Part => self.read(v, grade == Grade::Whole),
                Grade::Nothing => {
                    key.insert_str(0, HIDDEN);
                    broken = true;
                }
            }
            true
        });
    }

    /// The game can write `value`, that it has read: its map still knows every identifier that
    /// picks fields (one may have left the map since, with no rule for it).
    fn writes(self, value: &Nbt) -> bool {
        match self.node {
            Node::Of(kind) => self.shape_of(kind).writes(value),
            Node::List(inner) => match value {
                Nbt::List(items) => items.iter().all(|item| self.to(*inner).writes(item)),
                _ => true,
            },
            Node::Fields(fields) | Node::Required(fields) => {
                fields.iter().all(|(name, inner)| value.get(name).is_none_or(|v| self.to(*inner).writes(v)))
            }
            Node::Values(inner) | Node::KeysOf(_, inner) | Node::NamespacedKeys(inner) => match value {
                Nbt::Compound(entries) => {
                    entries.iter().all(|(key, v)| key.starts_with(HIDDEN) || self.to(*inner).writes(v))
                }
                _ => true,
            },
            Node::Either(options) => {
                let known = || options.iter().filter(|o| **o != Node::Plain).map(move |o| self.to(*o));
                // Left alone: written as it was, whatever the map has come to know since.
                left_alone(value)
                    || match known().find(|option| option.reads(value)) {
                        Some(option) => option.writes(value),
                        // It read as one of them once.
                        None => !matches!(value, Nbt::Compound(_)) || known().any(|option| option.writes(value)),
                    }
            }
            Node::All(parts) => parts.iter().all(|part| self.to(*part).writes(value)),
            Node::Choice { key, namespaced, cases, plain } => {
                let Some(id) = value.get(key).and_then(Nbt::as_str) else { return false };
                map::choice(id, namespaced, cases, plain, self.schema).is_some_and(|case| self.to(case).writes(value))
            }
            Node::Namespaced | Node::Number | Node::Text | Node::Plain => true,
        }
    }

    /// Calls `on` with every piece of data of `value` and its kind, innermost first.
    fn visit(self, value: &mut Nbt, on: &mut dyn FnMut(Kind, &mut Nbt) -> Fixed) -> Fixed {
        match self.node {
            Node::Of(kind) => {
                self.shape_of(kind).visit(value, on)?;
                on(kind, value)?;
            }
            Node::List(inner) => {
                if let Nbt::List(items) = value {
                    items.iter_mut().try_for_each(|item| self.to(*inner).visit(item, on))?;
                }
            }
            Node::Fields(fields) | Node::Required(fields) => {
                for (name, inner) in fields {
                    if let Some(field) = field_mut(value, name) {
                        self.to(*inner).visit(field, on)?;
                    }
                }
            }
            Node::Values(inner) | Node::NamespacedKeys(inner) => {
                if let Nbt::Compound(entries) = value {
                    let mut live = entries.iter_mut().filter(|(key, _)| !key.starts_with(HIDDEN));
                    live.try_for_each(|(_, v)| self.to(*inner).visit(v, on))?;
                }
            }
            Node::KeysOf(kind, inner) => {
                // In the order they were walked in when read, whatever their names since.
                let Nbt::Compound(entries) = value else { return Ok(()) };
                let mut renamed = false;
                for (key, v) in entries.iter_mut().filter(|(key, _)| !key.starts_with(HIDDEN)) {
                    self.to(*inner).visit(v, on)?;
                    let mut name = Nbt::String(key.clone());
                    on(kind, &mut name)?;
                    if let Nbt::String(name) = name
                        && name != *key
                    {
                        *key = name;
                        renamed = true;
                    }
                }
                if renamed {
                    keep_last_of_each_key(entries);
                }
            }
            Node::Either(options) => {
                if value.get(LEFT_ALONE).is_none()
                    && let Some(option) = options.iter().map(|o| self.to(*o)).find(|o| o.reads(value))
                {
                    option.visit(value, on)?;
                }
            }
            Node::All(parts) => parts.iter().try_for_each(|part| self.to(*part).visit(value, on))?,
            Node::Choice { .. } => {
                if let Some(case) = self.case_of(value) {
                    case.visit(value, on)?;
                }
            }
            Node::Namespaced | Node::Number | Node::Text | Node::Plain => {}
        }
        Ok(())
    }
}

/// Reads a file's data of `kind` before the rules. `false` when they do not read at all: they are
/// left as they are, and no rule applies.
pub(crate) fn read(kind: Kind, value: &mut Nbt, layouts: Layouts<'_>) -> bool {
    // Statistics and advancements are JSON files, which keep the order of their entries.
    let in_order = matches!(kind, Kind::Stats | Kind::Advancements);
    let place = Place { in_order, ..Place::of(kind, layouts) };
    let grade = place.grade(value);
    if grade > Grade::Nothing {
        escape_marked_keys(value);
        place.read(value, grade == Grade::Whole);
    }
    grade > Grade::Nothing
}

/// Calls `on` with every piece of data of `value` (of `kind`) and its kind, innermost first, and
/// stops at the first error.
pub(crate) fn visit(
    kind: Kind,
    value: &mut Nbt,
    layouts: Layouts<'_>,
    on: &mut dyn FnMut(Kind, &mut Nbt) -> Fixed,
) -> Fixed {
    Place::of(kind, layouts).visit(value, on)
}

/// The game can write the converted data of `kind` (see [`Place::writes`]).
pub(crate) fn writes(kind: Kind, value: &Nbt, layouts: Layouts<'_>) -> bool {
    Place::of(kind, layouts).writes(value)
}

/// Gives every field put aside in the part of `holder` (of `kind`) at `path` its name back, as
/// when the game writes a value before a rule changes it and reads it again. A field of the same
/// name set since wins. The entries given back come first, like in the game. `false` when the game
/// cannot write it; nothing happens when it is not there. `inside`: the map of what it holds.
pub(crate) fn write_out(
    kind: Kind,
    holder: &mut Nbt,
    path: &[&str],
    layouts: Layouts<'_>,
    inside: Layouts<'_>,
) -> bool {
    let Some((place, part)) = Place::of(kind, layouts).part(holder, path) else { return true };
    let only = if let Node::Of(kind) = place.node { Some(kind) } else { None };
    let outermost = only.map_or(place, |kind| place.shape_of(kind));
    let writes = Place { layouts: inside, ..outermost }.writes(part);
    give_back(part, only, false);
    writes
}

/// Reads the part of `holder` (of `kind`) at `path` again, once written out and changed. `false`
/// when it does not read at all; nothing happens when it is not there.
pub(crate) fn read_again(kind: Kind, holder: &mut Nbt, path: &[&str], layouts: Layouts<'_>) -> bool {
    let Some((place, part)) = Place::of(kind, layouts).part(holder, path) else { return true };
    let grade = place.grade(part);
    if grade > Grade::Nothing {
        place.read(part, grade == Grade::Whole);
    }
    grade > Grade::Nothing
}

/// Ends the conversion: every field put aside comes back ([`write_out`]), and the saved keys
/// marked for its time are as they were.
pub(crate) fn restore(value: &mut Nbt) {
    give_back(value, None, true);
}

/// `only`: just the fields of this kind, in a compound that may be data of other kinds as well.
fn give_back(value: &mut Nbt, only: Option<Kind>, last: bool) {
    free_lone_page(value);
    let owned = |name: &str| only.is_none_or(|kind| map::owns(kind, name));
    match value {
        Nbt::List(items) => items.iter_mut().for_each(|item| give_back(item, None, last)),
        Nbt::Compound(entries) => {
            if entries.iter().any(|(key, _)| key.starts_with(MARK)) {
                entries.retain(|(key, _)| key != LEFT_ALONE);
                entries.sort_by_key(|(key, _)| !key.strip_prefix(HIDDEN).is_some_and(owned));
                let mut at = 0;
                while let Some((key, _)) = entries.get(at) {
                    let Some(name) = key.strip_prefix(HIDDEN).filter(|name| owned(name)).map(str::to_owned) else {
                        at += 1;
                        continue;
                    };
                    if entries.iter().any(|(key, _)| *key == name) {
                        entries.remove(at);
                    } else {
                        entries[at].0 = name;
                        at += 1;
                    }
                }
                if last {
                    for (key, _) in entries.iter_mut().filter(|(key, _)| key.starts_with(MARK)) {
                        key.remove(0);
                    }
                }
            }
            entries.iter_mut().filter(|(key, _)| owned(key)).for_each(|(_, v)| give_back(v, None, last));
        }
        _ => {}
    }
}

/// Gives one more [`MARK`] to every key of `value` that starts with it.
fn escape_marked_keys(value: &mut Nbt) {
    match value {
        Nbt::Compound(entries) => {
            for (key, v) in entries {
                if key.starts_with(MARK) {
                    key.insert(0, MARK);
                }
                escape_marked_keys(v);
            }
        }
        Nbt::List(items) => items.iter_mut().for_each(escape_marked_keys),
        _ => {}
    }
}

fn hidden(name: &str) -> String {
    format!("{HIDDEN}{name}")
}

/// The field `name` put aside in `value`: the map lists it, but it did not read.
pub(crate) fn unread<'a>(value: &'a Nbt, name: &str) -> Option<&'a Nbt> {
    value.get(&hidden(name))
}

/// Removes the field `name` put aside in `value`; its value if it was there. Some of the game's
/// rules clear a field even where it did not read.
pub(crate) fn remove_unread(value: &mut Nbt, name: &str) -> Option<Nbt> {
    remove(value, &hidden(name))
}

/// Puts the field `name` of `value` aside: for a field the map lists from this step on, which old
/// data may already hold, when the rule neither writes it nor has its holder read again.
pub(crate) fn set_aside(value: &mut Nbt, name: &str) {
    if let Some(field) = remove(value, name) {
        set(value, &hidden(name), field);
    }
}

/// The component `old` becomes each of `new` among the hidden components of the tooltip, among the
/// removed ones (`!name`) and, with `held`, among those that the map does not list or that did not
/// read; the names of the others are the map's. A name is completed on the way. Of two components
/// that take the same one, the last the game walks stays, and one that did read wins over both.
pub(crate) fn rename_component(components: &mut Nbt, layouts: Layouts<'_>, old: &str, new: &[&str], held: bool) {
    let new_names = |name: &str| -> Vec<String> {
        let name = namespaced_id(name);
        if name == old { new.iter().map(|&new| new.to_owned()).collect() } else { vec![name.into_owned()] }
    };
    if let Some(names) = field_mut(components, "minecraft:tooltip_display")
        && let Some(names) = field_mut(names, "hidden_components")
    {
        array_to_list(names);
        if let Nbt::List(names) = names {
            let texts = |name: &Nbt| match name {
                Nbt::String(name) => new_names(name).into_iter().map(Nbt::String).collect(),
                other => vec![other.clone()],
            };
            *names = names.iter().flat_map(texts).collect();
        }
    }
    let place = Place::of(Kind::DataComponents, layouts);
    let nothing = compound([]);
    let listed = |name: &str| place.field(name, &nothing).is_some();
    let new_keys = |key: &str| match key.strip_prefix('!') {
        Some(name) => new_names(name).into_iter().map(|name| format!("!{name}")).collect(),
        None if held => new_names(key),
        None => vec![key.to_owned()],
    };
    let Nbt::Compound(entries) = components else { return };
    // The name of an entry the rules do not see, without the mark of one that did not read.
    let unseen = |key: &str| match key.strip_prefix(HIDDEN) {
        Some(name) => Some(name.to_owned()),
        None => (!key.starts_with(MARK) && !listed(key)).then(|| key.to_owned()),
    };
    if entries.iter().filter_map(|(key, _)| unseen(key)).all(|key| new_keys(&key) == [key.as_str()]) {
        return;
    }
    let (mut others, seen): (Vec<_>, Vec<_>) =
        std::mem::take(entries).into_iter().partition(|(key, _)| unseen(key).is_some());
    for (key, _) in &mut others {
        *key = unseen(key).unwrap_or_default();
    }
    sort_like_the_game(&mut others, 16);
    *entries = seen;
    for (key, value) in others {
        for name in new_keys(&key) {
            let name = if listed(&name) { hidden(&name) } else { name };
            match entries.iter_mut().find(|(key, _)| *key == name) {
                Some((_, other)) => *other = value.clone(),
                None => entries.push((name, value.clone())),
            }
        }
    }
}

/// `value` did not read when its holder did, and the map had a place for that: no rule sees it.
pub(crate) fn left_alone(value: &Nbt) -> bool {
    value.get(LEFT_ALONE).is_some()
}

/// What the reading of some kinds changes in the data themselves.
fn before_reading(kind: Kind, value: &mut Nbt, schema: Schema) {
    match kind {
        Kind::ItemStack if schema.stacks_have_components() => expand_bare_stack(value),
        Kind::ItemStack => name_what_the_tag_holds(value, schema),
        Kind::Objective if schema.criteria_are_unpacked() => split_criterion(value),
        _ => {}
    }
}

/// An item stack written as its identifier, read as `{id, count: 1}`.
fn expand_bare_stack(stack: &mut Nbt) {
    if let Nbt::String(id) = stack {
        let id = std::mem::take(id);
        *stack = compound([("id", Nbt::String(id)), ("count", Nbt::Int(1))]);
    }
}

/// The block entity and the entity of a stack's `tag` get the identifier the item implies: the
/// block entity always, the entity when it has none.
fn name_what_the_tag_holds(stack: &mut Nbt, schema: Schema) {
    let Some(item) = stack.get("id").and_then(Nbt::as_str).map(|id| namespaced_id(id).into_owned()) else { return };
    let Some(tag) = field_mut(stack, "tag") else { return };
    if let Some(block_entity) = field_mut(tag, "BlockEntityTag")
        && let Some(id) = map::block_entity_of_item(&item, schema)
    {
        set(block_entity, "id", Nbt::String(id));
    }
    if let Some(entity) = field_mut(tag, "EntityTag")
        && entity.get("id").is_none()
        && let Some(id) = map::entity_of_item(&item, schema)
    {
        set(entity, "id", Nbt::String(id));
    }
}

/// The type of a criterion that is no statistic, its `id` being the whole text.
const SPECIAL_CRITERION: &str = "_special";

/// An objective's criterion, a text, as the compound `CriteriaType` the rules see. The text stays,
/// written over by [`join_criterion`].
fn split_criterion(objective: &mut Nbt) {
    let Some(packed) = objective.get("CriteriaName").and_then(Nbt::as_str) else { return };
    let (stat_type, id) = unpack_criterion(packed).unwrap_or_else(|| (SPECIAL_CRITERION.to_owned(), packed.to_owned()));
    set(objective, "CriteriaType", compound([("type", Nbt::String(stat_type)), ("id", Nbt::String(id))]));
}

/// Undoes [`split_criterion`] once the rules have run, for a type the map does not know too.
pub(crate) fn join_criterion(objective: &mut Nbt) {
    let Some(criterion) = objective.get("CriteriaType").or_else(|| unread(objective, "CriteriaType")) else { return };
    let text = |name: &str| criterion.get(name).and_then(Nbt::as_str);
    let (Some(stat_type), Some(id)) = (text("type"), text("id")) else { return };
    let packed = if stat_type == SPECIAL_CRITERION {
        id.to_owned()
    } else {
        format!("{}:{}", other_separator(stat_type, ':', '.'), other_separator(id, ':', '.'))
    };
    remove(objective, "CriteriaType");
    remove_unread(objective, "CriteriaType");
    set(objective, "CriteriaName", Nbt::String(packed));
}

/// A packed criterion `ns.type:ns.id` as two identifiers; `None` for one that is no statistic (no
/// `:`).
fn unpack_criterion(packed: &str) -> Option<(String, String)> {
    let (stat_type, id) = packed.split_once(':')?;
    Some((other_separator(stat_type, '.', ':'), other_separator(id, '.', ':')))
}

/// An identifier with `new` instead of its first `old` between namespace and path; no `old`, or
/// nothing before it, means the `minecraft` namespace.
fn other_separator(id: &str, old: char, new: char) -> String {
    let (namespace, path) = id.split_once(old).unwrap_or(("", id));
    let namespace = if namespace.is_empty() { "minecraft" } else { namespace };
    format!("{namespace}{new}{path}")
}

/// A number array as the list the game reads it as, and writes back; any other value stays.
pub(crate) fn array_to_list(value: &mut Nbt) {
    let items = match value {
        Nbt::ByteArray(a) => a.iter().map(|&b| Nbt::Byte(b as i8)).collect(),
        Nbt::IntArray(a) => a.iter().map(|&i| Nbt::Int(i)).collect(),
        Nbt::LongArray(a) => a.iter().map(|&l| Nbt::Long(l)).collect(),
        _ => return,
    };
    *value = Nbt::List(items);
}

/// Of entries with the same key, keeps the last, which the game writes over the others.
fn keep_last_of_each_key(entries: &mut Vec<(String, Nbt)>) {
    let mut at = 0;
    while at < entries.len() {
        if entries[at + 1..].iter().any(|(key, _)| *key == entries[at].0) {
            entries.remove(at);
        } else {
            at += 1;
        }
    }
}

/// Puts the entries of a compound in the order the game walks them: its tables are Java hash
/// tables, which double past three quarters full. They start with 16 `places` when read from a
/// file or filled one by one, with as few as the entries need (from 1) when copied at once. The
/// entries of one place keep their order.
pub(crate) fn sort_like_the_game(entries: &mut [(String, Nbt)], mut places: usize) {
    while entries.len() * 4 > places * 3 {
        places *= 2;
    }
    entries.sort_by_cached_key(|(key, _)| {
        let hash = key.encode_utf16().fold(0u32, |hash, unit| hash.wrapping_mul(31).wrapping_add(u32::from(unit)));
        (hash ^ (hash >> 16)) as usize & (places - 1)
    });
}

/// `id` with the `minecraft` namespace added when it has none, as the game reads a typed
/// identifier, valid or not. `DUMMY`, the block entity a removed one leaves, stays as it is.
pub(crate) fn namespaced_id(id: &str) -> Cow<'_, str> {
    match id.find(':') {
        Some(1..) => Cow::Borrowed(id),
        Some(_) => Cow::Owned(format!("minecraft{id}")),
        None if id == "DUMMY" => Cow::Borrowed(id),
        None => Cow::Owned(format!("minecraft:{id}")),
    }
}

/// [`namespaced_id`] in place; whether it changed.
fn complete(id: &mut String) -> bool {
    let Cow::Owned(full) = namespaced_id(id) else { return false };
    *id = full;
    true
}

/// [`namespaced_id`] of a text value, in place.
pub(crate) fn namespace_in_place(value: &mut Nbt) {
    if let Nbt::String(id) = value {
        complete(id);
    }
}
