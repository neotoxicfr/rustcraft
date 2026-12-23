//! Item component values given in SNBT (`item[component=value]`): checked against the
//! component's expected format, with the game decoder's error message (rendered in
//! `arguments.item.component.malformed`). Components with a simple value (bounded integer,
//! bounded real, boolean, enumeration, identifier) are checked in full; saved components decoded
//! from a compound or a list refuse a plain value (string, number, boolean); the contents of a
//! compound or list given to them stay accepted.

use std::collections::BTreeMap;

use crate::snbt::{Num, Value};

/// Components with no saved form: refused as unknown in commands.
pub const TRANSIENT: [&str; 3] =
    ["minecraft:creative_slot_lock", "minecraft:map_post_processing", "minecraft:additional_trade_cost"];

pub fn is_transient(id: &str) -> bool {
    TRANSIENT.contains(&id)
}

const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
const RARITIES: [&str; 4] = ["common", "uncommon", "rare", "epic"];

/// Saved components the game decodes from a compound (a record, or a map of entries).
const COMPOUND_VALUED: [&str; 9] = [
    "enchantments",
    "stored_enchantments",
    "food",
    "written_book_content",
    "firework_explosion",
    "fireworks",
    "trim",
    "block_state",
    "pot_decorations",
];

/// Saved components the game decodes from a list.
const LIST_VALUED: [&str; 7] =
    ["lore", "container", "bundle_contents", "charged_projectiles", "suspicious_stew_effects", "banner_patterns", "recipes"];

/// A string as the game prints its tag: quoted (double quotes unless the text holds one before
/// any single quote), backslashes, that quote and control characters escaped.
fn quoted_tag_text(s: &str) -> String {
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
    if word && !k.eq_ignore_ascii_case("true") && !k.eq_ignore_ascii_case("false") {
        k.to_owned()
    } else {
        quoted_tag_text(k)
    }
}

/// A value as the game prints its tag (numbers by the suffix of their type, compound sorted by key).
pub(crate) fn tag_text(v: &Value) -> String {
    match v {
        Value::Str(s) => quoted_tag_text(s),
        Value::Bool(b) => format!("{}b", u8::from(*b)),
        Value::Number(n) => match *n {
            Num::Byte(i) => format!("{i}b"),
            Num::Short(i) => format!("{i}s"),
            Num::Int(i) => i.to_string(),
            Num::Long(i) => format!("{i}L"),
            Num::Float(f) => format!("{}f", crate::javafmt::jf(f)),
            Num::Double(f) => format!("{}d", crate::javafmt::jd(f)),
        },
        Value::List(items) => format!("[{}]", items.iter().map(tag_text).collect::<Vec<_>>().join(",")),
        Value::Array(t, items) => {
            let suffix = if *t == 'I' { String::new() } else { t.to_string() };
            let items: Vec<String> = items.iter().map(|i| format!("{i}{suffix}")).collect();
            format!("[{t};{}]", items.join(","))
        }
        Value::Compound(fields) => {
            let sorted: BTreeMap<&str, &Value> = fields.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let fields: Vec<String> = sorted.iter().map(|(k, v)| format!("{}:{}", key_text(k), tag_text(v))).collect();
            format!("{{{}}}", fields.join(","))
        }
    }
}

/// The decoder's first step for a compound- or list-valued component: a plain value is refused
/// (`expected`: "map" or "list").
fn shaped(v: &Value, expected: &str) -> Result<(), String> {
    match v {
        Value::Compound(_) | Value::List(_) | Value::Array(..) => Ok(()),
        v => Err(format!("Not a {expected}: {}", tag_text(v))),
    }
}

/// Numeric reading of a tag by the decoder (booleans' bytes included).
fn number(v: &Value) -> Result<Num, String> {
    match v {
        Value::Bool(b) => Ok(Num::Byte(i8::from(*b))),
        Value::Number(n) => Ok(*n),
        _ => Err("Not a number".to_owned()),
    }
}

/// Quantity bounds of an item predicate (`count=`, `count~`): a number, or a compound whose
/// `min` and `max` are optional numbers, `min` not above `max`; its other keys are ignored.
fn count_bounds(v: &Value) -> Result<(), String> {
    let Value::Compound(fields) = v else {
        return match number(v) {
            Ok(_) => Ok(()),
            Err(e) => Err(format!("Failed to parse either. First: Not a map: {}; Second: {e}", tag_text(v))),
        };
    };
    // A repeated key keeps its last value.
    let bound = |key: &str| {
        let last = fields.iter().rev().find(|(k, _)| k == key);
        last.map(|(_, v)| number(v).map(Num::as_i32)).transpose()
    };
    match (bound("min"), bound("max")) {
        (Ok(Some(min)), Ok(Some(max))) if min > max => {
            Err(format!("Swapped bounds in range: Optional[{min}] is higher than Optional[{max}]"))
        }
        (Ok(_), Ok(_)) => Ok(()),
        (Err(a), Err(b)) => Err(format!("{a}; {b}")),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

fn string(v: &Value) -> Result<&str, String> {
    match v {
        Value::Str(s) => Ok(s),
        _ => Err("Not a string".to_owned()),
    }
}

fn int_range(v: &Value, min: i32, max: i32, msg: impl Fn(i32) -> String) -> Result<(), String> {
    let n = number(v)?.as_i32();
    if (min..=max).contains(&n) { Ok(()) } else { Err(msg(n)) }
}

fn ns_char(c: char) -> bool {
    matches!(c, '_' | '-' | 'a'..='z' | '0'..='9' | '.')
}

fn path_char(c: char) -> bool {
    ns_char(c) || c == '/'
}

/// Decoder identifier: namespace then path checked, game message.
pub fn identifier(s: &str) -> Result<(), String> {
    let (ns, path) = match s.find(':') {
        Some(0) => ("minecraft", &s[1..]),
        Some(i) => (&s[..i], &s[i + 1..]),
        None => ("minecraft", s),
    };
    let bad = if ns == ".." || !ns.chars().all(ns_char) {
        Some(format!("Non [a-z0-9_.-] character in namespace of identifier: {ns}:{path}"))
    } else if !path.chars().all(path_char) {
        Some(format!("Non [a-z0-9/._-] character in path of location: {ns}:{path}"))
    } else {
        None
    };
    match bad {
        Some(e) => Err(format!("Not a valid resource location: {s} {e}")),
        None => Ok(()),
    }
}

fn enumerated(v: &Value, names: &[&str]) -> Result<(), String> {
    let s = string(v)?;
    if names.contains(&s) { Ok(()) } else { Err(format!("Unknown element name:{s}")) }
}

/// Check of a component value; `Err` = decoder message.
pub fn check(id: &str, v: &Value) -> Result<(), String> {
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    let non_negative = |n: i32| format!("Value must be non-negative: {n}");
    match short {
        "max_stack_size" => int_range(v, 1, 99, |n| format!("Value must be within range [1;99]: {n}")),
        "max_damage" => int_range(v, 1, i32::MAX, |n| format!("Value must be positive: {n}")),
        "damage" | "repair_cost" => int_range(v, 0, i32::MAX, non_negative),
        "count" => count_bounds(v),
        "map_id" => number(v).map(|_| ()),
        "enchantment_glint_override" => number(v).map(|_| ()),
        "minimum_attack_charge" => {
            let f = number(v)?.as_f32();
            if (0.0..=1.0).contains(&f) {
                Ok(())
            } else {
                Err(format!("Value must be within range [0.0;1.0]: {}", crate::javafmt::jf(f)))
            }
        }
        "potion_duration_scale" => {
            let f = number(v)?.as_f32();
            if (0.0..=f32::MAX).contains(&f) {
                Ok(())
            } else {
                Err(format!("Value must be non-negative: {}", crate::javafmt::jf(f)))
            }
        }
        "rarity" => enumerated(v, &RARITIES),
        "dye" | "base_color" | "wolf/collar" | "tropical_fish/base_color" | "tropical_fish/pattern_color" => {
            enumerated(v, &DYES)
        }
        "item_model" | "tooltip_style" | "note_block_sound" => identifier(string(v)?),
        s if COMPOUND_VALUED.contains(&s) => shaped(v, "map"),
        s if LIST_VALUED.contains(&s) => shaped(v, "list"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    /// Check of a value given by its text.
    fn check(id: &str, text: &str) -> Result<(), String> {
        let c: Vec<char> = text.chars().collect();
        super::check(id, &crate::snbt::value(&mut crate::reader::Reader::new(&c, 0)).unwrap())
    }

    #[test]
    fn decoder_messages() {
        assert_eq!(check("minecraft:damage", "'x'"), Err("Not a number".into()));
        assert_eq!(check("minecraft:damage", "-1"), Err("Value must be non-negative: -1".into()));
        assert_eq!(check("minecraft:damage", "3"), Ok(()));
        assert_eq!(check("minecraft:max_stack_size", "100"), Err("Value must be within range [1;99]: 100".into()));
        // Hexadecimal: a final `b` is a digit.
        assert_eq!(check("minecraft:max_stack_size", "0x6b"), Err("Value must be within range [1;99]: 107".into()));
        assert_eq!(check("minecraft:max_damage", "0"), Err("Value must be positive: 0".into()));
        assert_eq!(
            check("minecraft:minimum_attack_charge", "1.5f"),
            Err("Value must be within range [0.0;1.0]: 1.5".into())
        );
        assert_eq!(check("minecraft:rarity", "'legendary'"), Err("Unknown element name:legendary".into()));
        assert_eq!(check("minecraft:rarity", "1"), Err("Not a string".into()));
        assert_eq!(check("minecraft:dye", "'red'"), Ok(()));
        assert_eq!(
            check("minecraft:item_model", "'Diamond'"),
            Err("Not a valid resource location: Diamond Non [a-z0-9/._-] character in path of location: minecraft:Diamond"
                .into())
        );
        assert_eq!(check("minecraft:custom_data", "'x'"), Ok(()));
    }

    /// Saved components decoded from a compound or a list refuse a plain value, the tag printed
    /// as the game prints it; a compound or list is left to the rest of the reading.
    #[test]
    fn compound_and_list_components_refuse_plain_values() {
        assert_eq!(check("minecraft:enchantments", "'x'"), Err("Not a map: \"x\"".into()));
        assert_eq!(check("minecraft:food", "5"), Err("Not a map: 5".into()));
        assert_eq!(check("minecraft:food", "0x6b"), Err("Not a map: 107".into()));
        assert_eq!(check("minecraft:food", "0x7fsb"), Err("Not a map: 127b".into()));
        assert_eq!(check("minecraft:trim", "3b"), Err("Not a map: 3b".into()));
        assert_eq!(check("minecraft:fireworks", "7L"), Err("Not a map: 7L".into()));
        assert_eq!(check("minecraft:lore", "1.5f"), Err("Not a list: 1.5f".into()));
        assert_eq!(check("minecraft:container", "2.0"), Err("Not a list: 2.0d".into()));
        assert_eq!(check("minecraft:bundle_contents", "true"), Err("Not a list: 1b".into()));
        assert_eq!(check("minecraft:lore", r#"'say "hi"'"#), Err("Not a list: 'say \"hi\"'".into()));
        assert_eq!(check("minecraft:lore", r#""it's""#), Err("Not a list: \"it's\"".into()));
        assert_eq!(check("minecraft:enchantments", "{}"), Ok(()));
        assert_eq!(check("minecraft:lore", "[]"), Ok(()));
    }
}
