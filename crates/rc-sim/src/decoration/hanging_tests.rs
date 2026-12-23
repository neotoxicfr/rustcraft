//! Frames: the comparator's "is there an item" test agrees with decoding the stack.

use rc_proto::nbt::Nbt;

use crate::player::Stack;

fn item(fields: Vec<(&str, Nbt)>) -> Nbt {
    Nbt::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// The borrowed test refuses exactly what decoding refuses: no identifier (or not a string), air,
/// an item this version does not have,
/// a count of zero or less, and takes a missing count as 1.
#[test]
fn a_readable_stack_is_one_that_decodes() {
    if let Some(data) = rc_testdata::version_data() {
        crate::items::know_items(&data);
        assert!(!Stack::readable(&item(vec![("id", Nbt::String("minecraft:double_stone_slab".into()))])));
    }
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
        item(vec![id("air")]),
        item(vec![id("stone")]),
        item(vec![id("minecraft:double_stone_slab")]),
        item(vec![("id", Nbt::Int(3)), ("count", Nbt::Int(1))]),
        item(vec![("count", Nbt::Int(1))]),
        item(vec![]),
        Nbt::String("minecraft:stone".to_owned()),
    ];
    for (n, case) in cases.iter().enumerate() {
        assert_eq!(Stack::readable(case), Stack::from_nbt(case).is_some(), "case {n}: {case:?}");
    }
}
