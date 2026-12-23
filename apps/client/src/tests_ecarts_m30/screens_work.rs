//! Mouse in the name field of the anvil.

use super::*;

/// The name takes a left click, with an item in the anvil or not; before, only the keyboard moved its
/// cursor.
#[test]
fn anvil_name_click_places_the_cursor() {
    let mut w = Work::default();
    let corner = (100, 50);
    let at = |dx: i32, dy: i32| ((100 + 62 + dx) as f32, (50 + 24 + dy) as f32);
    assert!(!anvil_press(&mut w, corner, at(5, 5), 0, false, false), "no field yet");
    let mut t = crate::widgets::TextField::new(Vec::new());
    t.bordered = false;
    t.set_value("Sword");
    t.drawn_as(0, 0, vec![6.0, 12.0, 18.0, 24.0, 30.0]);
    w.name = Some(t);
    let selection = |w: &Work| w.name.as_ref().map(crate::widgets::TextField::selection);
    assert!(!anvil_press(&mut w, corner, at(5, 5), 1, false, false) && !w.dragging, "right click");
    assert!(!anvil_press(&mut w, corner, at(103, 5), 0, false, false), "beside the field");
    assert_eq!(selection(&w), Some((5, 5)));
    assert!(anvil_press(&mut w, corner, at(13, 5), 0, false, false) && w.dragging);
    assert_eq!(selection(&w), Some((2, 2)));
    assert!(anvil_press(&mut w, corner, at(25, 5), 0, true, false));
    assert_eq!(selection(&w), Some((2, 4)), "with Shift");
}
