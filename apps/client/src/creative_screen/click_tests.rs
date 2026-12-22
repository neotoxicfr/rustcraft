//! Clicks of the creative screen: search text selected by a click on the grid, double clicks, where an
//! item held is put down, and the world the search index must not depend on (`creative-inventory.md`
//! § 4, 6.5).

use super::*;

fn stack(item: i32) -> ItemStack {
    ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() }
}

/// "stone" typed, a stack of the grid taken, then "a": the search becomes "a", not "stonea".
#[test]
fn grid_click_selects_the_search_text() {
    let mut c = CreativeScreen::default();
    c.show_stacks(&[Some(stack(5))]);
    c.search.insert("stone");
    assert_eq!(c.click_grid(0), Some(stack(5)));
    c.search.insert("a");
    assert_eq!(c.search.value(), "a");
}

/// Double click: a quick press over the same slot, on the inventory only.
#[test]
fn double_click_needs_the_same_slot() {
    let mut c = CreativeScreen::default();
    let mut click = |hit: Hit, quick: bool| {
        c.press_at(LEFT, (Some(hit), false), true, false, quick);
        c.release_at(LEFT, (Some(hit), false), true, false)
    };
    assert_eq!(click(Hit::Menu(36), false), Release::Click(0));
    assert_eq!(click(Hit::Menu(36), true), Release::Gather(36));
    assert_eq!(click(Hit::Menu(36), true), Release::Gather(36), "third quick click");
    assert_eq!(click(Hit::Menu(36), false), Release::Click(0), "too late, or after another button");
    assert_eq!(click(Hit::Menu(37), true), Release::Click(0), "other slot");
    assert_eq!(click(Hit::Grid(3), true), Release::Click(0));
    assert_eq!(click(Hit::Grid(3), true), Release::Click(0), "never on the grid");
}

const LEFT: ScreenButton<'static> = ScreenButton { index: 0, picks: false, swaps: &[] };
const RIGHT: ScreenButton<'static> = ScreenButton { index: 1, ..LEFT };
/// The middle button, "Pick Block" by default.
const PICK: ScreenButton<'static> = ScreenButton { index: 2, picks: true, ..LEFT };
const SLOT: (Option<Hit>, bool) = (Some(Hit::Menu(36)), false);
const GRID: (Option<Hit>, bool) = (Some(Hit::Grid(3)), false);
const OUTSIDE: (Option<Hit>, bool) = (None, true);
const BACKGROUND: (Option<Hit>, bool) = (None, false);

/// An item held is put down where the button comes up, even after a press on the background or on a
/// tab (which starts nothing); once it was dragged over a single slot it goes there, not where the
/// button comes up.
#[test]
fn the_release_puts_the_item_down() {
    let mut c = CreativeScreen::default();
    assert_eq!(c.press_at(LEFT, BACKGROUND, true, false, false), None);
    assert_eq!(c.release_at(LEFT, SLOT, true, false), Release::Click(0));
    assert_eq!(c.release_at(RIGHT, SLOT, true, true), Release::Click(1), "press taken by a tab, with Shift");
    assert_eq!(c.press_at(LEFT, SLOT, true, false, false), None);
    c.drag.as_mut().expect("drag").1.push(36);
    assert_eq!(c.release_at(LEFT, GRID, true, false), Release::Drag(vec![36]), "the grid would erase it");
    assert_eq!(c.press_at(LEFT, SLOT, true, false, false), None);
    assert_eq!(c.release_at(LEFT, BACKGROUND, true, false), Release::Nothing);
    assert_eq!(c.release_at(LEFT, OUTSIDE, true, true), Release::Click(0), "thrown, even with Shift");
    assert_eq!(c.release_at(PICK, OUTSIDE, true, false), Release::Nothing, "the middle button throws nothing");
}

/// Shift held, the item comes up on the background: the stack last Shift-clicked is forgotten, a Shift +
/// double click then gathers nothing. Without Shift, or outside the screen, it is kept.
#[test]
fn a_shift_release_on_the_background_forgets_the_last_stack() {
    let mut c = CreativeScreen { last_quick_moved: Some(stack(5)), ..Default::default() };
    c.release_at(LEFT, BACKGROUND, true, false);
    c.release_at(LEFT, OUTSIDE, true, true);
    c.release_at(LEFT, BACKGROUND, false, true);
    assert_eq!(c.last_quick_moved, Some(stack(5)));
    c.release_at(LEFT, BACKGROUND, true, true);
    assert_eq!(c.last_quick_moved, None);
}

/// With an empty hand the press clicks, and its release does nothing though the hand is now full.
/// Another button coming up gives a drag up.
#[test]
fn a_press_that_clicked_leaves_nothing_to_its_release() {
    let mut c = CreativeScreen::default();
    for (button, shift, mode) in [(LEFT, false, 0), (RIGHT, false, 0), (LEFT, true, 1), (PICK, true, 3)] {
        assert_eq!(c.press_at(button, SLOT, false, shift, false), Some(mode));
        assert_eq!(c.release_at(button, SLOT, true, shift), Release::Nothing);
    }
    assert_eq!(c.press_at(LEFT, BACKGROUND, false, true, false), None);
    assert_eq!(c.press_at(LEFT, OUTSIDE, false, true, false), Some(0));
    c.press_at(LEFT, SLOT, true, false, false);
    assert_eq!(c.release_at(RIGHT, SLOT, true, false), Release::Nothing);
    assert_eq!(c.release_at(LEFT, SLOT, true, false), Release::Nothing);
}

/// The index is made for nobody, in no world: a potion of 45 seconds answers to "0:45" whatever the
/// tick rate, an egg is never disabled, no warning for operators, and the attack lines leave out the
/// base values of the player. Making it leaves the context of the world alone.
#[test]
fn search_index_ignores_the_player_and_the_world() {
    use crate::tooltips::test_fixture::{TooltipWorld, world_inputs_lock};
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let potion = world.regeneration_potion();
    let mut stacks = world.stacks();
    let mut named = |label: &str| {
        let i = stacks.iter().position(|(l, _)| *l == label).expect("stack of the fixture");
        stacks.swap_remove(i).1
    };
    let sword = named("sword with default attributes");
    let eggs = [named("spawn egg of a hostile mob"), named("egg carrying operator-only entity data")];
    let mut c = CreativeScreen::default();
    c.lists.search = vec![potion.clone(), sword.clone(), eggs[0].clone(), eggs[1].clone()];
    crate::tooltips::set_context(true, true, 10.0);
    c.ensure_index(&world.english, &world.items(), &[], &Received::default());
    let in_world = |st: &ItemStack| -> String {
        let lines = crate::screens::tooltip_lines(st, &world.items(), &[], &world.english, false);
        lines.iter().flatten().map(|c| c.c).collect()
    };
    let seen = [&potion, &sword, &eggs[0], &eggs[1]].map(in_world);
    crate::tooltips::set_context(false, false, 20.0);
    let lines = &c.index.as_ref().expect("index").1.lines;
    assert!(lines[0].join(" ").contains("0:45"), "{:?}", lines[0]);
    assert!(lines[1].iter().any(|l| l == "+6 attack damage"), "{:?}", lines[1]);
    assert_eq!((lines[2].len(), lines[3].len()), (1, 1), "names only: {:?} {:?}", lines[2], lines[3]);
    let expected = ["1:30", " 7 Attack Damage", "Disabled in Peaceful", "item.op_warning.line1"];
    for (text, part) in seen.iter().zip(expected) {
        assert!(text.contains(part), "in the world: {text}");
    }
}
