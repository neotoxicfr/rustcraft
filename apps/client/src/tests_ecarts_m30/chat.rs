//! Clicks in the input field of the chat.

use super::*;
use crate::gui::tests_opt;
use std::time::Duration;

struct Six;
impl rc_text::Metrics for Six {
    fn advance(&self, _: &str, _: char) -> (f32, f32) {
        (6.0, 1.0)
    }
}

/// Ctrl+A on a long message shows its start, like the other fields (the anchor is placed last).
#[test]
fn selecting_everything_shows_the_start_of_the_message() {
    let mut c = Chat::default();
    c.open(&"a".repeat(30));
    let start = |c: &mut Chat| {
        let i = c.input.as_mut().expect("open");
        i.follow_cursor(&Six, 60.0);
        i.display
    };
    assert_eq!(start(&mut c), 20);
    c.select_all();
    assert_eq!(start(&mut c), 0);
}

/// Two clicks a pixel apart are a double click, wherever the first one fell; a click on nothing is
/// not a first one. Without an installed game or a GPU: skipped.
#[test]
fn chat_double_click_ignores_a_one_pixel_move() {
    let Some(e) = tests_opt::env() else { return };
    let mut gui = tests_opt::gui(&e, tests_opt::ALL);
    gui.begin(1600, 900);
    let y = gui.height - 6.0;
    let (t0, ms) = (Instant::now(), Duration::from_millis);
    let mut c = Chat::default();
    c.open("hello world");
    c.press_field(&gui, (20.0, y), false, t0);
    c.press_field(&gui, (21.0, y), false, t0 + ms(100));
    assert_eq!(c.selected(), "hello ");
    // Above the field: nothing takes the click.
    c.open("hello world");
    c.press_field(&gui, (20.0, 10.0), false, t0);
    c.press_field(&gui, (20.0, y), false, t0 + ms(100));
    assert_eq!(c.selected(), "");
}
