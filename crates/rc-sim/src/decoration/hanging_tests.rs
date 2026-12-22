//! Frames: the comparator's "is there an item" test agrees with decoding the stack.

use rc_proto::nbt::Nbt;

use super::holds_stack;
use crate::player::Stack;

fn item(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// The borrowed test refuses exactly what decoding refuses: no identifier (or not a string), air,
/// a count of zero or less, and takes a missing count as 1.
#[test]
fn holds_stack_agrees_with_decoding() {
    let id = |s: &str| ("id", Nbt::String(s.to_owned()));
    let cases = [
        item(vec![id("minecraft:filled_map"), ("count", Nbt::Int(1))]),
        item(vec![id("minecraft:stone"), ("count", Nbt::Int(64))]),
        item(vec![id("minecraft:stone")]),
        item(vec![id("minecraft:stone"), ("count", Nbt::Byte(1))]),
        item(vec![id("minecraft:stone"), ("count", Nbt::Int(0))]),
        item(vec![id("minecraft:stone"), ("count", Nbt::Int(-3))]),
        item(vec![id("minecraft:stone"), ("count", Nbt::Long(0x1_0000_0001))]),
        item(vec![id("minecraft:stone"), ("count", Nbt::Long(0x1_0000_0000))]),
        item(vec![id("minecraft:air"), ("count", Nbt::Int(1))]),
        item(vec![id("minecraft:air")]),
        item(vec![("id", Nbt::Int(3)), ("count", Nbt::Int(1))]),
        item(vec![("count", Nbt::Int(1))]),
        item(vec![]),
        Nbt::String("minecraft:stone".to_owned()),
    ];
    for (n, case) in cases.iter().enumerate() {
        assert_eq!(holds_stack(case), Stack::from_nbt(case).is_some(), "case {n}: {case:?}");
    }
}
