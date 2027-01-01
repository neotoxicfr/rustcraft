//! Slots read by the narrator, in the words of the game's keys (no language file: each text is its key,
//! so the tests give the few they need).

use super::*;

const WORDS: &[u8] = br#"{
"narration.slot.empty": "Empty",
"narration.count_and_item": "%s %s",
"narration.slot.title.named": "%s, %s slot",
"narration.slot.title.named.located": "%s, %s slot, %s",
"narration.slot.name.head": "Helmet",
"narration.slot_group.inventory": "Inventory",
"narration.slot_group.result": "Result",
"narrator.position.grid": "Column %s of %s, row %s of %s",
"narrator.position.slot": "%s out of %s",
"narration.slot.usage.focused.pick_up": "pick up",
"narration.slot.usage.focused.place": "place %s",
"narration.slot.usage.hovered.store": "store %s in %s",
"narration.crafter_slot.disabled": "Disabled",
"narration.crafter_slot.usage.hovered.enable": "enable",
"narration.crafter_slot.usage.hovered.disable": "disable",
"narration.group_navigation.usage.direction.any": "arrows",
"narration.group_navigation.usage.direction.horizontal": "left or right",
"narration.group_navigation.usage.slot": "%s: another slot"
}"#;

fn stack(item: i32, count: i32) -> Option<ItemStack> {
    Some(ItemStack { item, count, added: Vec::new(), removed: Vec::new() })
}

/// Item 7 is a bundle; the others go everywhere.
struct Any;

impl Rules for Any {
    fn max_stack(&self, _: &ItemStack) -> i32 {
        64
    }
    fn equip_slot(&self, _: &ItemStack) -> u8 {
        0
    }
    fn is_fuel(&self, _: &ItemStack) -> bool {
        false
    }
    fn smeltable(&self, _: &ItemStack) -> bool {
        false
    }
    fn is_potion(&self, _: &ItemStack) -> bool {
        false
    }
    fn brew_fuel(&self, _: &ItemStack) -> bool {
        false
    }
    fn brew_ingredient(&self, _: &ItemStack) -> bool {
        false
    }
    fn item_name(&self, s: &ItemStack) -> &str {
        if s.item == 7 { "bundle" } else { "stone" }
    }
}

struct Case {
    kind: Kind,
    slots: usize,
    held: (usize, Option<ItemStack>),
    carried: Option<ItemStack>,
    disabled: u16,
}

impl Case {
    fn told(&self, i: usize, focused: bool, spectator: bool) -> Told {
        let lang = rc_text::Lang::load(WORDS, None, None);
        let mut slots = vec![None; self.slots];
        slots[self.held.0].clone_from(&self.held.1);
        let mut carried = self.carried.clone();
        let menu = menu::Menu {
            kind: self.kind,
            slots: &mut slots,
            carried: &mut carried,
            rules: &Any,
            creative: false,
            trade: None,
            disabled: self.disabled,
        };
        let name_of = |s: &ItemStack| if s.item == 7 { "Bundle".to_owned() } else { "Stone".to_owned() };
        let around = Around { focus: None, mouse: None, name_of: &name_of, tooltip_of: &|_| "tip".to_owned(), enchantments: &[], spectator };
        let nodes = crate::slot_focus::slot_nodes(self.kind, self.slots, (0, 0));
        let group = nodes.iter().filter_map(Node::slots).find(|g| g.iter().any(|s| s.0 == i)).expect("group");
        let k = group.iter().position(|s| s.0 == i).expect("slot");
        of_menu(&lang, &menu, "Chest", &around, (i, position(&lang, &group, k), focused))
    }
}

fn told(title: &str, usage: Option<&str>, hint: Option<&str>) -> Told {
    Told { title: title.to_owned(), usage: usage.map(str::to_owned), hint: hint.map(str::to_owned) }
}

/// What it holds, its name or that of its group, its place, and what Enter does.
#[test]
fn a_slot_is_told_with_its_group_and_its_place() {
    let player = |held, carried| Case { kind: Kind::Player, slots: 46, held, carried, disabled: 0 };
    let case = player((20, stack(1, 5)), None);
    let title = "5 Stone, Inventory slot, Column 3 of 9, row 2 of 3";
    assert_eq!(case.told(20, true, false), told(title, Some("pick up"), Some("tip")));
    assert_eq!(case.told(20, true, true), told(title, None, Some("tip")), "spectator");
    // Four pieces of armour and the shield: not a grid.
    assert_eq!(case.told(5, true, false), told("Empty, Helmet slot, 1 out of 5", None, None));
    // The result is alone, and nothing is put there.
    let case = player((9, None), stack(1, 1));
    assert_eq!(case.told(0, true, false), told("Empty, Result slot", None, None));
    let title = "Empty, Inventory slot, Column 1 of 9, row 1 of 3";
    assert_eq!(case.told(9, true, false), told(title, Some("place Stone"), None));
    // A bundle in the slot, or in the hand, stores the other stack.
    let case = player((9, stack(7, 1)), stack(1, 3));
    assert_eq!(case.told(9, false, false).usage.as_deref(), Some("store 3 Stone in Bundle"));
    let case = player((9, stack(1, 3)), stack(7, 1));
    assert_eq!(case.told(9, false, false).usage.as_deref(), Some("store 3 Stone in Bundle"));
    // The slots of a container are called as its screen.
    let case = Case { kind: Kind::Chest(3), slots: 63, ..player((0, None), None) };
    assert_eq!(case.told(10, true, false).title, "Empty, Chest slot, Column 2 of 9, row 2 of 3");
}

#[test]
fn the_cells_of_the_crafter_say_what_they_become() {
    let kind = Kind::Special(Sp::Crafter);
    let case = Case { kind, slots: 46, held: (0, None), carried: None, disabled: 0b10 };
    assert_eq!(case.told(0, false, false).usage.as_deref(), Some("disable"));
    let off = case.told(1, false, false);
    assert!(off.title.starts_with("Disabled, ") && off.usage.as_deref() == Some("enable"), "{off:?}");
}

/// The arrows that go through a group: those of its line, or all of them.
#[test]
fn a_group_tells_the_arrows_that_go_through_it() {
    let lang = rc_text::Lang::load(WORDS, None, None);
    let usages: Vec<_> = crate::slot_focus::slot_nodes(Kind::Player, 46, (0, 0))
        .iter()
        .filter_map(Node::slots)
        .map(|g| usage_of_group(&lang, &g))
        .collect();
    let (any, line) = (Some("arrows: another slot".to_owned()), Some("left or right: another slot".to_owned()));
    // Equipment, input, result, inventory, hotbar.
    assert_eq!(usages, [any.clone(), any.clone(), None, any, line]);
}
