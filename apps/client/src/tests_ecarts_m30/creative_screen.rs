//! Mouse in the search field of the creative inventory.

use super::*;

/// The search takes the clicks and the drags; before, only the keyboard moved its cursor.
#[test]
fn creative_search_click_places_the_cursor() {
    let mut c = CreativeScreen::default();
    c.search.set_value("abcd");
    c.search.drawn_as(0, 0, vec![6.0, 12.0, 18.0, 24.0]);
    let corner = (100, 50);
    let at = |dx: i32, dy: i32| ((100 + 82 + dx) as f32, (50 + 6 + dy) as f32);
    assert!(!c.search_press(corner, at(-1, 2), false, false) && !c.search_press(corner, at(14, 9), false, false));
    assert_eq!(c.search.selection(), (4, 4), "beside the field");
    assert!(c.search_press(corner, at(14, 2), false, false));
    assert_eq!(c.search.selection(), (2, 2));
    c.search_motion(corner, at(200, 60));
    assert_eq!(c.search.selection(), (2, 4));
    assert!(c.search_press(corner, at(14, 2), false, true));
    assert_eq!(c.search.selection(), (0, 4), "double click: the word");
    c.clear_search();
    c.search.set_value("abcd");
    c.search_motion(corner, at(0, 0));
    assert_eq!(c.search.selection(), (4, 4), "opened again: nothing held");
}
