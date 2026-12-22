//! Clicks of the creative screen: search text selected by a click on the grid, double clicks
//! (`creative-inventory.md` § 4, 6.5).

use super::*;
use std::time::{Duration, Instant};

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

/// Double click: same button and same slot in less than 250 ms, on the inventory only.
#[test]
fn double_click_needs_the_same_button_and_slot() {
    let mut c = CreativeScreen::default();
    let mut now = Instant::now();
    let mut press = |c: &mut CreativeScreen, button: u8, hit: Hit, after: u64| {
        now += Duration::from_millis(after);
        c.note_press(button, Some(hit), now);
        c.take_double_click(0, Some(hit))
    };
    assert_eq!(press(&mut c, 0, Hit::Menu(36), 0), None);
    assert_eq!(press(&mut c, 0, Hit::Menu(36), 249), Some(36));
    assert_eq!(press(&mut c, 0, Hit::Menu(36), 249), Some(36), "third quick click");
    assert_eq!(press(&mut c, 0, Hit::Menu(36), 250), None, "too late");
    assert_eq!(press(&mut c, 1, Hit::Menu(36), 10), None, "other button");
    assert_eq!(press(&mut c, 0, Hit::Menu(36), 10), None, "after another button");
    assert_eq!(press(&mut c, 0, Hit::Menu(37), 10), None, "other slot");
    assert_eq!(press(&mut c, 0, Hit::Grid(3), 10), None);
    assert_eq!(press(&mut c, 0, Hit::Grid(3), 10), None, "never on the grid");
}
