//! Item data on its way to the client: partial predicates on an absent component, component
//! values checked and kept in the game's own form, every component sent and read back.

use rc_proto::nbt::Nbt;

use crate::commands::itempred::ItemPred;
use crate::player::Stack;

fn stack(id: &str, components: Vec<(&str, Nbt)>) -> Stack {
    let c: Vec<_> = components.into_iter().map(|(k, v)| (format!("minecraft:{k}"), v)).collect();
    Stack { id: format!("minecraft:{id}"), count: 1, components: (!c.is_empty()).then_some(Nbt::Compound(c)) }
}

/// A partial predicate of a component the item does not carry fails, whatever little it asks:
/// `clear @s *[container~{}]` used to take the whole inventory.
#[test]
fn partial_predicate_of_an_absent_component_fails() {
    let (p, _dir) = crate::tests_g3f13::open("m07-absent");
    let test = |pred: &str, s: &Stack| p.s.item_pred_test(&ItemPred::parse(pred), s);
    let stick = stack("stick", vec![]);
    for pred in [
        "container~{}",
        "container~{items:{size:0}}",
        "bundle_contents~{items:{size:{max:3}}}",
        "stored_enchantments~[]",
        "enchantments~[{levels:{min:1}}]",
    ] {
        assert!(!test(&format!("*[{pred}]"), &stick), "{pred} matched a stick");
    }
    // Every ordinary item carries an (empty) enchantment list by default, a shulker box an empty
    // container, and free data is compared as an empty compound.
    assert!(test("*[enchantments~[]]", &stick));
    assert!(test("*[custom_data~{}]", &stick));
    assert!(test("*[container~{items:{size:0}}]", &stack("shulker_box", vec![])));
}
