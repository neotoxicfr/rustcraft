//! Item components in commands (`item[component=value]`, `item[component~value]`): the value is
//! read by its format (`component_schema`) and refused with the game decoder's error message
//! (rendered in `arguments.item.component.malformed` and `arguments.item.predicate.malformed`).

use crate::component_value::{self, tag_of};
use crate::data::Data;
use crate::snbt::Value;

/// Components with no saved form: refused as unknown in commands.
pub const TRANSIENT: [&str; 3] =
    ["minecraft:creative_slot_lock", "minecraft:map_post_processing", "minecraft:additional_trade_cost"];

pub fn is_transient(id: &str) -> bool {
    TRANSIENT.contains(&id)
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

/// Quantity of the stack, tested like a component (`count=`) or a predicate (`count~`).
const COUNT: &str = "minecraft:count";

fn refused(r: component_value::Read) -> Result<(), String> {
    r.error.map_or(Ok(()), Err)
}

/// Check of the component value `id=v`; `Err` = decoder message.
pub fn check(id: &str, v: &Value, d: Option<&Data>) -> Result<(), String> {
    let v = tag_of(v);
    if id == COUNT {
        return refused(component_value::bounds(&v, false, d));
    }
    component_value::component(id, &v, d).map_or(Ok(()), refused)
}

/// Check of the partial predicate `id~v`; `Err` = decoder message.
pub fn check_predicate(id: &str, v: &Value, d: Option<&Data>) -> Result<(), String> {
    let v = tag_of(v);
    if id == COUNT {
        return refused(component_value::bounds(&v, false, d));
    }
    refused(component_value::predicate(id.strip_prefix("minecraft:").unwrap_or(id), &v, d))
}

#[cfg(test)]
mod tests {
    /// Check of a value given by its text.
    fn check(id: &str, text: &str) -> Result<(), String> {
        let c: Vec<char> = text.chars().collect();
        super::check(id, &crate::snbt::value(&mut crate::reader::Reader::new(&c, 0)).unwrap(), None)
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
        assert_eq!(check("minecraft:rarity", "'legendary'"), Err("Unknown element name: legendary".into()));
        assert_eq!(check("minecraft:rarity", "1"), Err("Not a string".into()));
        assert_eq!(check("minecraft:dye", "'red'"), Ok(()));
        assert_eq!(
            check("minecraft:item_model", "'Diamond'"),
            Err("Not a valid resource location: Diamond Non [a-z0-9/._-] character in path of location: minecraft:Diamond"
                .into())
        );
        assert_eq!(check("minecraft:custom_data", "'{x:1}'"), Ok(()));
        assert_eq!(
            check("minecraft:custom_data", "'x'"),
            Err("Failed to parse either. First: Not a compound tag: \"x\"; Second: Expected compound tag, got \"x\"".into())
        );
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
