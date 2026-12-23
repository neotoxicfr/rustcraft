//! Mouse in the book being written: drags over the page, clicks in the title. Without an installed
//! game or a GPU: skipped.

use super::*;
use crate::gui::tests_opt;

/// A drag selects from the character pressed to the one under the mouse, even out of the page, until
/// the button comes up; before, only clicks placed the cursor.
#[test]
fn book_page_drag_selects() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(1600, 900);
    let mut b = Book::edit(vec!["abcdef".into()], 0, String::new());
    let (x, y) = ((area_x(gui.width as i32) + AREA_PAD) as f32, (AREA_Y + AREA_PAD + 3) as f32);
    let selection = |b: &Book| match &b.mode {
        Mode::Edit { area, .. } => area.selection(),
        Mode::Read { .. } => unreachable!(),
    };
    // The letters are 6 px wide, the "f" is narrower and is not aimed at.
    b.press(&gui, (x + 7.0, y), 0, false);
    b.motion(&gui, (x + 25.0, y), false);
    assert_eq!(selection(&b), (1, 4));
    b.motion(&gui, (x - 40.0, y), false);
    assert_eq!(selection(&b), (0, 1));
    b.release();
    b.motion(&gui, (x + 25.0, y), false);
    assert_eq!(selection(&b), (0, 1), "button up");
    b.press(&gui, (x + 7.0, y), 1, false);
    b.motion(&gui, (x + 25.0, y), false);
    assert_eq!(selection(&b), (0, 1), "right button");
}

/// The title of the signing screen takes the clicks and the drags too, from its centred text.
#[test]
fn book_title_click_places_the_cursor() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(1600, 900);
    let mut b = Book::edit(vec!["page".into()], 0, String::new());
    let field = Book::title_field("abcd");
    field.drawn_as(0, 45, vec![6.0, 12.0, 18.0, 24.0]);
    if let Mode::Edit { signing, .. } = &mut b.mode {
        *signing = Some(Box::new(field));
    }
    let [x, y, _, _] = title_rect(gui.width as i32);
    let at = |dx: i32| ((x + 45 + dx) as f32, (y + 5) as f32);
    let selection = |b: &Book| match &b.mode {
        Mode::Edit { signing: Some(t), .. } => (t.anchor, t.cursor),
        _ => unreachable!(),
    };
    b.press(&gui, at(13), 0, false);
    assert_eq!(selection(&b), (2, 2));
    b.motion(&gui, at(2), false);
    assert_eq!(selection(&b), (2, 0));
}
