//! The conversion rules, one file per range of versions and subject, and what they are written
//! with. [`crate::chain`] puts the lists of all the files in the game's order.
//!
//! # Declaring a rule
//!
//! Each file of [`ALL`] exports `RULES`, one line per rule, from the oldest to the newest:
//!
//! ```text
//! pub(crate) const RULES: &[Rule] = &[
//!     // A step's only rule, which edits values in place.
//!     rule(1474, 0, Kind::BlockName, |name, _| rename_id(name, PURPLE_SHULKER_BOX)),
//!     // The second rule (`nth(1)`) of a step that has several, here in another file. It can fail.
//!     fallible_rule(1451, 5, Kind::Structure, remove_block_entities).nth(1),
//!     // It changes a layout: until it has run, stacks are in the map before 1020.5.
//!     fallible_rule(1020, 5, Kind::ItemStack, tag_to_components).layouts(&[Kind::ItemStack]).whole(),
//! ];
//!
//! /// 1020.5: an item stack's `tag` becomes `components`.
//! fn tag_to_components(stack: &mut Nbt, step: &Step<'_>) -> Fixed { ... }
//! ```
//!
//! - [`rule`] takes the version, the step, the kind of data, and a function of one value of that
//!   kind; [`fallible_rule`] a function that returns [`Fixed`]. `Err("what was wrong")` stops the
//!   conversion of the whole file, which stays as it was: only where the game stops too. Anywhere
//!   else, a value of an unexpected form is left as it is, and nothing panics.
//! - `nth`: rank among the game's rules of that step, in its order, 0 by default. A
//!   rule of the game on several kinds is several lines of the same rank in the same file, in its
//!   order; each covers the whole file before the next one starts.
//! - `same_pass()`: the game runs some neighbouring rules together, value by value from the
//!   innermost one, instead of one after the other over the whole file (4291 and 4292). What the
//!   first one uncovers is then not visited by the next. Set on every rule of the group but its
//!   first; nothing shows unless a rule uncovers values of a kind the next one changes.
//! - A step that only adds identifiers to the map has no rule here.
//! - A reference case that starts with `#failure` says that the game fails, not where: any
//!   failure of ours passes. Check that the rule meant to stop it is the one that does.
//!
//! # What the map is when a rule runs
//!
//! Fields that hold data of other kinds are listed by [`crate::map`], per step. A rule reaches
//! the values of its kind through the map the data have at that moment.
//!
//! - **In place** (default): the rule edits values, no layout changes. It runs with the map of its
//!   own step, except for the kinds a later rule of the same step has still to change.
//! - **Changing the layout**: `layouts(&[kinds])` names the kinds whose layout in the map differs
//!   before and after the step because of this rule. Up to and including this rule they are in the
//!   map before the step; for the rules after it, in the step's map. When a step changes the map,
//!   name each changed kind on exactly one rule: a kind that no rule names has the step's map from
//!   the step's first rule on.
//! - Nested values come first: when the function sees a value, the ones it holds are converted by
//!   this rule already. What it creates or moves is not visited again by this rule: give it in the
//!   form the rule results in.
//!
//! # Fields that do not read
//!
//! Data are read once, before the first rule, with the map of their version. A field the map lists
//! but whose value does not have the form it says (an unknown entity in a list, a number for a
//! text) is put aside: `get`, [`field_mut`] and [`remove`] do not find it, no rule visits what it
//! holds, and it comes back at the end under its name, unless the name was set since. Three ways to
//! reach a field follow from it:
//!
//! - **NAMED** (a field the map lists; nothing happens when it did not read): `get`, [`field_mut`].
//! - **LOOSE** (what the map does not list, plus what did not read): `get` for a field the map
//!   does not list, [`unread`] for one it lists, [`remove_unread`] to take it away. A rule that
//!   drops an old name even when it did not read calls [`forget`].
//! - **WHOLE** (the game writes the value out, changes it, reads it again): `whole()` on the rule
//!   when it does so for every value of its kind. When only some are concerned, or only a part,
//!   the function does it, for the whole value (`&[]`) or the part at a path (`&["tag"]`):
//!
//!   ```text
//!   step.write_out(Kind::ItemStack, stack, &["tag"])?;
//!   // ... change what is under `tag`; what was put aside has its name back
//!   step.read_again(Kind::ItemStack, stack, &["tag"])?;
//!   ```
//!
//!   The conversion fails, like the game's, when the value holds an identifier that has left the
//!   map (a bed block entity after 4885), or does not read any more. `step.before().read_again`
//!   reads with the map before the whole step. For most rules `step.read_again` is enough: a kind that
//!   a later rule of the step changes (the block entities at 4885) is still in its old map there.
//!   [`Step::reads`] tells whether a value reads whole, for the rules that demand it. Reading again
//!   where the game does not is a mistake too: it uncovers what the game leaves.
//!
//!   Entries are read again in the order they are in. It only matters for the `dimensions` of the
//!   world generation settings (2551, 2832, 2967): the readable ones that come after one that does
//!   not read are lost, so the rule sorts them first, [`sort_like_the_game`].
//!
//! Do not go through the keys of a compound that was not written out unless keys that start with
//! `\u{1}` are left alone: they are the conversion's own.
//!
//! What a rule moves to another name, or lets go, without its holder being read again, stays
//! beside in the game under the old name as it was when last read. The engine does it for the
//! fields of `map::MOVED_FIELDS`: the rule just moves the field ([`rename`]).
//!
//! When a step's map starts listing a field old data may already hold, and the rule neither
//! writes it nor has its holder read again, the rule calls [`set_aside`]: it stays unvisited, like
//! in the game. A value the map had nothing for in a list (a block entity of unknown identifier)
//! is marked so by the reading, see [`left_alone`].
//!
//! # Values
//!
//! - Identifiers in the fields the map lists are complete (`minecraft:stone`); elsewhere, compare
//!   [`namespaced_id`]. Entity identifiers before 705 and block entity ones before 704 are compared
//!   as they are written (`Chest`).
//! - Numbers: the game reads any number type as any other. [`int_or`], [`long_or`]... give a field
//!   that way; [`as_i32`]... a value. A byte or a short is the int `as i8`, `as i16`. The game
//!   reads `-0.0` as `0.0`: add `0.0` to a decimal before writing it as a text.
//! - A list the map lists is always `Nbt::List`, never a number array; elsewhere it can be either,
//!   and [`list_mut`] does not find an array. A rule of the game that goes through such a list
//!   leaves a list, even when nothing in it changes (4888: an entity's `attributes: [I; 1, 2]`
//!   becomes `[1, 2]`): call [`array_to_list`] on the field first.
//! - An objective has its criterion as `CriteriaType: {type, id}` from 1451.6 on.
//! - Words of packed bits: [`packed`]. JSON in texts: [`v1_21_2::json`]. Tables of the versions
//!   before 1.13: [`crate::tables`].

pub(crate) mod packed;
pub(crate) mod v1_12;
pub(crate) mod v1_13;
pub(crate) mod v1_14;
pub(crate) mod v1_16;
pub(crate) mod v1_18;
pub(crate) mod v1_2;
pub(crate) mod v1_20;
pub(crate) mod v1_20_5;
pub(crate) mod v1_21_2;
pub(crate) mod v1_21_5;
pub(crate) mod v26_1;
pub(crate) mod v26_3;

use rc_proto::nbt::Nbt;

pub(crate) use crate::chain::{Fixed, Rule, Step, fallible_rule, rule};
pub(crate) use crate::kind::Kind;
pub(crate) use crate::walk::{
    array_to_list, left_alone, namespaced_id, remove_unread, set_aside, sort_like_the_game, unread,
};

/// The rules of every file.
pub(crate) const ALL: &[&[Rule]] = &[
    v1_2::entities::RULES,
    v1_2::items::RULES,
    v1_12::chunk::RULES,
    v1_12::entities::RULES,
    v1_12::items::RULES,
    v1_12::leaves::RULES,
    v1_12::renames::RULES,
    v1_12::stats::RULES,
    v1_12::worldgen::RULES,
    v1_13::rest::RULES,
    v1_13::villages::RULES,
    v1_14::chunks::RULES,
    v1_14::rest::RULES,
    v1_14::uuids::RULES,
    v1_14::worldgen::RULES,
    v1_16::chunk_height::RULES,
    v1_16::rest::RULES,
    v1_16::worldgen::RULES,
    v1_18::chunks::RULES,
    v1_18::entities::RULES,
    v1_18::signs::RULES,
    v1_20::around_components::RULES,
    v1_20::effects::RULES,
    v1_20::item_components::RULES,
    v1_20::rest::RULES,
    v1_20_5::RULES,
    v1_21_2::blocks::RULES,
    v1_21_2::components::RULES,
    v1_21_2::entities::RULES,
    v1_21_2::saved::RULES,
    v1_21_2::text::RULES,
    v1_21_5::level::RULES,
    v1_21_5::rest::RULES,
    v26_1::RULES,
    v26_3::RULES,
];

// ---- Compounds ----

/// Field `name` of a compound, to change.
pub(crate) fn field_mut<'a>(value: &'a mut Nbt, name: &str) -> Option<&'a mut Nbt> {
    match value {
        Nbt::Compound(entries) => entries.iter_mut().find(|(k, _)| k == name).map(|(_, v)| v),
        _ => None,
    }
}

/// Field `name` of a compound, added as an empty compound when it is not there; `None` when
/// `value` is not a compound.
pub(crate) fn child_mut<'a>(value: &'a mut Nbt, name: &str) -> Option<&'a mut Nbt> {
    let Nbt::Compound(entries) = value else { return None };
    let at = entries.iter().position(|(k, _)| k == name).unwrap_or_else(|| {
        entries.push((name.to_owned(), compound([])));
        entries.len() - 1
    });
    Some(&mut entries[at].1)
}

/// The elements of the list `name` of a compound, to change.
pub(crate) fn list_mut<'a>(value: &'a mut Nbt, name: &str) -> Option<&'a mut Vec<Nbt>> {
    match field_mut(value, name) {
        Some(Nbt::List(items)) => Some(items),
        _ => None,
    }
}

/// Removes field `name` of a compound; its value if it was there.
pub(crate) fn remove(value: &mut Nbt, name: &str) -> Option<Nbt> {
    let Nbt::Compound(entries) = value else { return None };
    let at = entries.iter().position(|(k, _)| k == name)?;
    Some(entries.remove(at).1)
}

/// [`remove`] of a field the map lists, put aside or not: nothing of it is left at the end.
pub(crate) fn forget(value: &mut Nbt, name: &str) -> Option<Nbt> {
    remove_unread(value, name);
    remove(value, name)
}

/// Sets field `name` of a compound (replaced in place when present, added last otherwise).
pub(crate) fn set(value: &mut Nbt, name: &str, new: Nbt) {
    let Nbt::Compound(entries) = value else { return };
    match entries.iter_mut().find(|(k, _)| k == name) {
        Some((_, v)) => *v = new,
        None => entries.push((name.to_owned(), new)),
    }
}

/// Moves field `from` to `to` when present (replacing any `to`), like the game's field rename.
pub(crate) fn rename(value: &mut Nbt, from: &str, to: &str) {
    if let Some(v) = remove(value, from) {
        set(value, to, v);
    }
}

/// A compound of the given fields, in order.
pub(crate) fn compound(fields: impl IntoIterator<Item = (&'static str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// A text value.
pub(crate) fn text(text: impl Into<String>) -> Nbt {
    Nbt::String(text.into())
}

// ---- Numbers and texts, as the game reads them ----

/// A number of any type as an int: the low 32 bits of a long, a decimal cut towards zero.
pub(crate) fn as_i32(value: &Nbt) -> Option<i32> {
    match *value {
        Nbt::Float(v) => Some(v as i32),
        Nbt::Double(v) => Some(v as i32),
        ref v => v.as_i64().map(|v| v as i32),
    }
}

/// A number of any type as a long.
pub(crate) fn as_i64(value: &Nbt) -> Option<i64> {
    match *value {
        Nbt::Float(v) => Some(v as i64),
        Nbt::Double(v) => Some(v as i64),
        ref v => v.as_i64(),
    }
}

/// A number of any type as a float.
pub(crate) fn as_f32(value: &Nbt) -> Option<f32> {
    match *value {
        Nbt::Float(v) => Some(v),
        Nbt::Double(v) => Some(v as f32),
        ref v => v.as_i64().map(|v| v as f32),
    }
}

/// A number of any type as a double.
pub(crate) fn as_f64(value: &Nbt) -> Option<f64> {
    match *value {
        Nbt::Float(v) => Some(f64::from(v)),
        Nbt::Double(v) => Some(v),
        ref v => v.as_i64().map(|v| v as f64),
    }
}

/// Field `name` as an int, `default` when it is not a number.
pub(crate) fn int_or(value: &Nbt, name: &str, default: i32) -> i32 {
    value.get(name).and_then(as_i32).unwrap_or(default)
}

/// Field `name` as a long, `default` when it is not a number.
pub(crate) fn long_or(value: &Nbt, name: &str, default: i64) -> i64 {
    value.get(name).and_then(as_i64).unwrap_or(default)
}

/// Field `name` as a float, `default` when it is not a number.
pub(crate) fn float_or(value: &Nbt, name: &str, default: f32) -> f32 {
    value.get(name).and_then(as_f32).unwrap_or(default)
}

/// Field `name` as a double, `default` when it is not a number.
pub(crate) fn double_or(value: &Nbt, name: &str, default: f64) -> f64 {
    value.get(name).and_then(as_f64).unwrap_or(default)
}

/// Field `name` as a flag: any number but zero is true; `default` when it is not a number.
pub(crate) fn bool_or(value: &Nbt, name: &str, default: bool) -> bool {
    value.get(name).and_then(as_f64).map_or(default, |v| v != 0.0)
}

/// Field `name` as a text, `default` when it is not one.
pub(crate) fn text_or<'a>(value: &'a Nbt, name: &str, default: &'a str) -> &'a str {
    value.get(name).and_then(Nbt::as_str).unwrap_or(default)
}

/// The `translate` key of a text that is only `{translate: ...}`.
pub(crate) fn plain_translation_key(text: &Nbt) -> Option<&str> {
    match text {
        Nbt::Compound(entries) if entries.len() == 1 => text.get("translate").and_then(Nbt::as_str),
        _ => None,
    }
}

// ---- Renames by table ----

/// Old identifiers and their new ones, both with their namespace.
pub(crate) type Renames = &'static [(&'static str, &'static str)];

/// The new identifier of `id`, which may lack its namespace; `None` when it is not renamed.
pub(crate) fn renamed(id: &str, table: Renames) -> Option<&'static str> {
    let id = namespaced_id(id);
    table.iter().find(|(old, _)| *old == id).map(|&(_, new)| new)
}

/// Renames an identifier (a block, item, entity... name); one not in the table stays as written.
pub(crate) fn rename_id(id: &mut Nbt, table: Renames) {
    if let Nbt::String(id) = id
        && let Some(new) = renamed(id, table)
    {
        *id = new.to_owned();
    }
}

/// [`rename_id`] of the identifier in the field `name`: `id` of an entity or a block entity,
/// `Name` of a block state (its name until 5006). With [`Kind::BlockName`] and
/// [`rename_flat_state`], the three lines of a block rename.
pub(crate) fn rename_id_in(value: &mut Nbt, name: &str, table: Renames) {
    if let Some(id) = field_mut(value, name) {
        rename_id(id, table);
    }
}

/// Renames the block of a state written as a text, `minecraft:stone[a=b]{...}`.
pub(crate) fn rename_flat_state(state: &mut Nbt, table: Renames) {
    let Nbt::String(state) = state else { return };
    let (block, rest) = state.split_at(state.find(['[', '{']).unwrap_or(state.len()));
    if let Some(new) = renamed(block, table) {
        *state = format!("{new}{rest}");
    }
}

/// Renames the keys of a compound, compared as they are written. Like the game, fails when a key
/// takes the name of another one.
pub(crate) fn rename_keys(value: &mut Nbt, table: Renames) -> Fixed {
    let Nbt::Compound(entries) = value else { return Ok(()) };
    let mut new_keys = Vec::new();
    for (key, _) in entries.iter_mut() {
        if let Some(&(_, new)) = table.iter().find(|(old, _)| *old == *key) {
            *key = new.to_owned();
            new_keys.push(new);
        }
    }
    let taken_twice = |new: &str| entries.iter().filter(|(key, _)| key == new).count() > 1;
    if new_keys.into_iter().any(taken_twice) { Err("two keys with the same new name") } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: Renames = &[("minecraft:a", "minecraft:b"), ("minecraft:c", "minecraft:d")];

    #[test]
    fn numbers_read_as_any_type() {
        let ints = |v: Nbt| (as_i32(&v), as_i64(&v));
        assert_eq!(ints(Nbt::Long(0x1_0000_0007)), (Some(7), Some(0x1_0000_0007)));
        assert_eq!(ints(Nbt::Double(-2.9)), (Some(-2), Some(-2)));
        assert_eq!(ints(Nbt::Float(1e30)), (Some(i32::MAX), Some(i64::MAX)));
        assert_eq!(ints(Nbt::Double(f64::NAN)), (Some(0), Some(0)));
        assert_eq!(ints(text("1")), (None, None));
        let node = compound([("half", Nbt::Float(0.5)), ("zero", Nbt::Long(0)), ("text", text("x"))]);
        assert_eq!((bool_or(&node, "half", false), bool_or(&node, "zero", true)), (true, false));
        assert_eq!((bool_or(&node, "text", true), int_or(&node, "text", 4), long_or(&node, "none", 5)), (true, 4, 5));
        assert_eq!((float_or(&node, "half", 0.0), double_or(&node, "half", 0.0)), (0.5, 0.5));
        assert_eq!((text_or(&node, "text", ""), text_or(&node, "zero", "-")), ("x", "-"));
    }

    #[test]
    fn renames_complete_the_identifier_they_look_up() {
        let after = |rename: fn(&mut Nbt, Renames), old: &str| {
            let mut value = text(old);
            rename(&mut value, TABLE);
            value.as_str().unwrap_or_default().to_owned()
        };
        assert_eq!(after(rename_id, "a"), "minecraft:b");
        assert_eq!(after(rename_id, "minecraft:c"), "minecraft:d");
        assert_eq!(after(rename_id, "z"), "z", "another identifier stays as written");
        assert_eq!(after(rename_flat_state, "a[x=y]{z:1}"), "minecraft:b[x=y]{z:1}");
        assert_eq!(after(rename_flat_state, "minecraft:c{z:1}"), "minecraft:d{z:1}");
        assert_eq!(after(rename_flat_state, "z[a=c]"), "z[a=c]");
    }

    #[test]
    fn renamed_keys_must_stay_apart() {
        let one = || Nbt::Int(1);
        let mut fields = compound([("minecraft:a", one()), ("z", one()), ("minecraft:c", one())]);
        assert_eq!(rename_keys(&mut fields, TABLE), Ok(()));
        assert_eq!(fields, compound([("minecraft:b", one()), ("z", one()), ("minecraft:d", one())]));
        let mut both = compound([("minecraft:b", one()), ("minecraft:a", one())]);
        assert!(rename_keys(&mut both, TABLE).is_err());
        assert_eq!(rename_keys(&mut Nbt::Int(1), TABLE), Ok(()));
    }

    #[test]
    fn children_are_created_only_in_compounds() {
        let mut node = compound([("n", Nbt::Int(1))]);
        set(child_mut(&mut node, "child").expect("a compound"), "x", Nbt::Int(2));
        set(child_mut(&mut node, "child").expect("a compound"), "y", Nbt::Int(3));
        assert_eq!(node.get("child"), Some(&compound([("x", Nbt::Int(2)), ("y", Nbt::Int(3))])));
        assert_eq!(child_mut(&mut node, "n"), Some(&mut Nbt::Int(1)));
        assert_eq!(child_mut(&mut Nbt::Int(1), "child"), None);
    }
}
