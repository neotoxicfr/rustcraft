//! Presses and releases of the container screens (`inventories.md` § 2.7 to 2.9): what a double click
//! is, and where the click of a release goes. Times are given, never measured.

use super::*;
use std::time::Duration;

const LEFT: u8 = 0;
const RIGHT: u8 = 1;

fn stack(item: i32, count: i32) -> ItemStack {
    ItemStack { item, count, added: Vec::new(), removed: Vec::new() }
}

/// Clicks sent, as (slot, button, mode).
fn sent(clicks: &[Click]) -> Vec<(i16, i8, i32)> {
    clicks.iter().map(|c| (c.slot, c.button, c.mode)).collect()
}

/// A survival inventory screen and a clock moved by hand.
struct Hand {
    screens: Screens,
    inv: PlayerInventory,
    now: Instant,
}

impl Hand {
    fn new() -> Hand {
        Hand { screens: Screens::default(), inv: PlayerInventory::default(), now: Instant::now() }
    }

    fn press(&mut self, button: u8, slot: Option<usize>, outside: bool) -> Vec<(i16, i8, i32)> {
        self.clock(if button == LEFT { MouseButton::Left } else { MouseButton::Right });
        let button = ScreenButton { index: button, picks: false, swaps: &[] };
        sent(&self.screens.press_at(&self.inv, button, slot, outside, false, false))
    }

    /// A press of `button` 60 ms after the previous one, wherever it is.
    fn clock(&mut self, button: MouseButton) {
        self.now += Duration::from_millis(60);
        self.screens.clicks.press(button, self.now);
    }

    fn release(&mut self, button: u8, slot: Option<usize>, outside: bool) -> Vec<(i16, i8, i32)> {
        let button = ScreenButton { index: button, picks: false, swaps: &[] };
        sent(&self.screens.release_at(&self.inv, button, slot, outside, false))
    }
}

/// Left, right, left on the same slot in less than 250 ms: the right click breaks the pair, the last
/// one puts the stack down instead of gathering everything.
#[test]
fn another_button_in_between_breaks_the_double_click() {
    let mut h = Hand::new();
    h.inv.menu[9] = Some(stack(1, 10));
    assert_eq!(h.press(LEFT, Some(9), false), [(9, 0, 0)]);
    assert_eq!(h.release(LEFT, Some(9), false), []);
    h.inv.carried = h.inv.menu[9].take();
    assert_eq!(h.press(RIGHT, Some(9), false), []);
    assert_eq!(h.release(RIGHT, Some(9), false), [(9, 1, 0)], "one item put down");
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)], "no gathering");
}

/// Three quick left clicks: the second and the third both gather, the stack stays on the cursor.
#[test]
fn the_third_quick_click_gathers_again() {
    let mut h = Hand::new();
    h.inv.menu[9] = Some(stack(1, 10));
    assert_eq!(h.press(LEFT, Some(9), false), [(9, 0, 0)]);
    assert_eq!(h.release(LEFT, Some(9), false), []);
    h.inv.carried = h.inv.menu[9].take();
    for _ in 0..2 {
        assert_eq!(h.press(LEFT, Some(9), false), []);
        assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 6)]);
    }
    // 250 ms later it is a click like another.
    h.now += Duration::from_millis(250);
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)]);
}

/// A press outside the screen between two clicks on a slot counts too.
#[test]
fn a_press_outside_breaks_the_double_click() {
    let mut h = Hand::new();
    h.inv.carried = Some(stack(1, 10));
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)]);
    assert_eq!(h.press(LEFT, None, true), []);
    assert_eq!(h.release(LEFT, None, true), [(-999, 0, 0)]);
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)]);
}

/// The time runs from the last press of the screen, one taken by a button or the book included: slot,
/// button of the screen, same slot is a double click even if the slot was pressed 250 ms before. A
/// side button of the mouse breaks the pair.
#[test]
fn every_press_restarts_the_double_click_clock() {
    let mut h = Hand::new();
    h.inv.carried = Some(stack(1, 10));
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)]);
    h.now += Duration::from_millis(150);
    h.clock(MouseButton::Left);
    h.now += Duration::from_millis(150);
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 6)]);
    h.clock(MouseButton::Back);
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)]);
}

/// A side button pressed while the second click is still down: nothing is gathered.
#[test]
fn a_side_button_undoes_the_double_click() {
    let mut h = Hand::new();
    h.inv.carried = Some(stack(1, 10));
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)]);
    assert_eq!(h.press(LEFT, Some(9), false), []);
    h.clock(MouseButton::Back);
    assert_eq!(h.release(LEFT, Some(9), false), [(9, 0, 0)]);
}

/// An item held is put down where the button comes up: on a slot after a press on the background,
/// and on the background with the slot -1. The release that follows the opening click does nothing.
#[test]
fn the_release_chooses_the_target() {
    let mut h = Hand::new();
    h.inv.carried = Some(stack(1, 10));
    assert_eq!(h.press(LEFT, None, false), []);
    assert_eq!(h.release(LEFT, Some(12), false), [(12, 0, 0)]);
    assert_eq!(h.press(LEFT, Some(12), false), []);
    assert_eq!(h.release(LEFT, None, false), [(-1, 0, 0)]);
    h.screens.show();
    assert_eq!(h.release(LEFT, Some(12), false), [], "release of the button that opened the screen");
}

/// Another button coming up during a drag gives the drag up: neither release sends anything.
#[test]
fn another_button_gives_the_drag_up() {
    let mut h = Hand::new();
    h.inv.carried = Some(stack(1, 10));
    assert_eq!(h.press(LEFT, Some(9), false), []);
    assert_eq!(h.release(RIGHT, Some(9), false), []);
    assert_eq!(h.release(LEFT, Some(9), false), []);
}

/// A cell of the crafter that is switched off takes no part in a drag.
#[test]
fn a_disabled_crafter_cell_refuses_the_drag() {
    struct Plain;
    impl Rules for Plain {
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
    }
    let mut inv = PlayerInventory::default();
    let kind = Kind::Special(crate::menu_special::Sp::Crafter);
    inv.open(1, kind, None);
    inv.container.as_mut().expect("crafter").props[4] = 1;
    let disabled = disabled_cells(&inv);
    assert_eq!(disabled, 1 << 4);
    let (mut slots, mut carried) = (vec![None; kind.total_size()], Some(stack(1, 10)));
    let menu =
        Menu { kind, slots: &mut slots, carried: &mut carried, rules: &Plain, creative: false, trade: None, disabled };
    assert!(menu.drag_accepts(3, 0, 0, true));
    assert!(!menu.drag_accepts(4, 0, 0, true));
}

/// Item thrown to the left of an open recipe book: the strip of the tabs is outside the screen, the
/// chosen tab and the book are not.
#[test]
fn the_strip_left_of_the_book_is_outside() {
    let size = (176, 166);
    assert!(outside_screen((-160, 100), size, true, false), "30 px strip left of the book");
    assert!(!outside_screen((-160, 20), size, true, true), "chosen tab");
    assert!(!outside_screen((-100, 100), size, true, false), "book");
    assert!(outside_screen((-100, 100), size, false, false), "no book");
    assert!(!outside_screen((50, 50), size, true, false), "screen");
}

/// The jukebox plays its discs in the order of the slots, round and round; alone, a disc comes again.
#[test]
fn the_next_disc_of_a_jukebox() {
    let next = |playing: i32, discs: &[usize]| playing_next(playing, |s| discs.contains(&s));
    assert_eq!(next(-1, &[0, 5]), Some(0));
    assert_eq!(next(0, &[0, 5]), Some(5));
    assert_eq!(next(5, &[0, 5]), Some(0));
    assert_eq!(next(26, &[3]), Some(3));
    assert_eq!(next(5, &[5]), Some(5));
    assert_eq!(next(27, &[0, 1]), Some(1), "past the last slot");
    assert_eq!(next(4, &[]), None);
}

/// Every stack goes everywhere, 64 at most.
struct Any;

impl Rules for Any {
    fn max_stack(&self, _: &ItemStack) -> i32 {
        64
    }
    fn equip_slot(&self, _: &ItemStack) -> u8 {
        0
    }
    fn is_fuel(&self, _: &ItemStack) -> bool {
        true
    }
    fn smeltable(&self, _: &ItemStack) -> bool {
        true
    }
    fn is_potion(&self, _: &ItemStack) -> bool {
        true
    }
    fn brew_fuel(&self, _: &ItemStack) -> bool {
        true
    }
    fn brew_ingredient(&self, _: &ItemStack) -> bool {
        true
    }
}

const ENTER: winit::keyboard::KeyCode = winit::keyboard::KeyCode::Enter;
const RIGHT_ARROW: winit::keyboard::KeyCode = winit::keyboard::KeyCode::ArrowRight;

fn key(code: winit::keyboard::KeyCode) -> FocusKey {
    FocusKey { code, repeat: false, shift: false, ctrl: false, alt: false }
}

impl Hand {
    /// Key pressed `ms` after the previous one, slot `slot` having the focus.
    fn key(&mut self, k: FocusKey, slot: usize, ms: u64) -> Vec<(i16, i8, i32)> {
        self.now += Duration::from_millis(ms);
        sent(&self.screens.focus_press(&self.inv, k, Some(slot), true, &Any, self.now))
    }

    fn key_up(&mut self, slot: usize, shift: bool, ctrl: bool) -> Vec<(i16, i8, i32)> {
        sent(&self.screens.focus_release(&self.inv, Some(slot), shift, ctrl))
    }
}

/// Enter on a slot, the hand empty: left click; with Ctrl the right one, with Shift the quick move,
/// with Alt the copy of the creative mode. The key coming up then does nothing.
#[test]
fn enter_takes_the_stack_of_the_focused_slot() {
    let taken = |k: FocusKey| {
        let mut h = Hand::new();
        h.inv.menu[9] = Some(stack(1, 10));
        let clicks = h.key(k, 9, 1000);
        h.inv.carried = Some(stack(1, 10));
        assert_eq!(h.key_up(9, k.shift, k.ctrl), [], "{k:?}");
        clicks
    };
    assert_eq!(taken(key(ENTER)), [(9, 0, 0)]);
    assert_eq!(taken(FocusKey { ctrl: true, ..key(ENTER) }), [(9, 1, 0)]);
    assert_eq!(taken(FocusKey { shift: true, ..key(ENTER) }), [(9, 0, 1)]);
    assert_eq!(taken(FocusKey { alt: true, ..key(ENTER) }), [(9, 0, 3)]);
    // The key held, then coming up with the stack it took.
    let mut h = Hand::new();
    h.inv.menu[9] = Some(stack(1, 10));
    assert_eq!(h.key(key(ENTER), 9, 1000), [(9, 0, 0)]);
    h.inv.carried = h.inv.menu[9].take();
    assert_eq!(h.key(FocusKey { repeat: true, ..key(ENTER) }, 9, 500), []);
    assert_eq!(h.key_up(9, false, false), []);
}

/// Enter held with an item in the hand while the arrows go from slot to slot shares the item between
/// them when it comes up; pressed and let go on one slot, it puts it down there.
#[test]
fn enter_held_shares_the_item_between_the_slots() {
    let mut h = Hand::new();
    h.inv.carried = Some(stack(1, 10));
    assert_eq!(h.key(key(ENTER), 9, 1000), []);
    assert_eq!(h.key(key(RIGHT_ARROW), 10, 1000), []);
    assert_eq!(h.key(key(RIGHT_ARROW), 11, 1000), []);
    let shared = h.key_up(11, false, false);
    assert_eq!(shared, [(-999, 0, 5), (9, 1, 5), (10, 1, 5), (11, 1, 5), (-999, 2, 5)]);
    let right = FocusKey { ctrl: true, ..key(ENTER) };
    assert_eq!(h.key(right, 12, 1000), []);
    assert_eq!(h.key_up(12, false, true), [(-999, 4, 5), (12, 5, 5), (-999, 6, 5)]);
}

/// Enter twice in less than 250 ms on the same slot gathers the stack; not after an arrow, nor later.
#[test]
fn a_double_press_gathers() {
    let gathered = |between: Option<usize>, ms: u64| {
        let mut h = Hand::new();
        h.inv.menu[9] = Some(stack(1, 10));
        h.key(key(ENTER), 9, 1000);
        h.inv.carried = h.inv.menu[9].take();
        h.key_up(9, false, false);
        if let Some(slot) = between {
            h.key(key(RIGHT_ARROW), slot, 10);
        }
        h.key(key(ENTER), 9, ms);
        h.key_up(9, false, false) == [(9, 0, 6)]
    };
    assert!(gathered(None, 249));
    assert!(!gathered(None, 250));
    assert!(!gathered(Some(10), 10));
}

/// Under the keyboard the item held glides to the focused slot: 63 % of the way in 50 ms.
#[test]
fn the_held_item_glides_to_the_focus() {
    let mut held = HeldItem::default();
    let now = Instant::now();
    crate::input_mode::frame(Some((5.0, 5.0)), Some(Some((100, 40, 18, 18))));
    assert_eq!(held.corner(None, now), Some((102.0, 38.0)));
    crate::input_mode::frame(Some((5.0, 5.0)), Some(Some((200, 40, 18, 18))));
    let then = now + Duration::from_millis(50);
    assert_eq!(held.corner(None, then), Some((165.0, 38.0)));
    crate::input_mode::frame(Some((30.5, 40.5)), None);
    assert_eq!(held.corner(Some((30.5, 40.5)), then), Some((22.0, 32.0)), "back under the mouse");
}
