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

/// Back after a dialog, the arrow up recalls the last message again, wherever the player was in the
/// history; before, it went on from there.
#[test]
fn the_history_starts_again_when_the_chat_comes_back() {
    let mut c = Chat::default();
    c.open("");
    c.history = ["one", "two", "three"].map(str::to_owned).to_vec();
    c.shown_again();
    let value = |c: &Chat| c.input.as_ref().expect("open").value();
    assert!(c.history_step(-1) && c.history_step(-1));
    assert_eq!(value(&c), "two");
    c.shown_again();
    assert_eq!(value(&c), "two", "text kept");
    assert!(c.history_step(-1));
    assert_eq!(value(&c), "three");
}

/// Tab or an arrow as the last input of the chat gives the focus to the first component of the dialog
/// that takes its place; a click since then does not.
#[test]
fn the_chat_remembers_a_navigation_key() {
    let mut c = Chat::default();
    c.note_navigation(true);
    assert!(!c.navigated(), "chat closed");
    c.open("");
    assert!(!c.navigated());
    c.note_navigation(true);
    assert!(c.navigated());
    c.note_navigation(false);
    assert!(!c.navigated());
}

/// A suggestion of a dialog over the chat is lost, but the text kept from the last time no longer
/// counts as a draft: typed over, it is not erased whole.
#[test]
fn a_suggestion_ends_the_draft_under_a_dialog() {
    let mut c = Chat { draft: Some("half a sentence".into()), ..Default::default() };
    c.open("");
    assert!(c.input.as_ref().expect("open").is_draft);
    c.no_longer_draft();
    c.shown_again();
    let i = c.input.as_ref().expect("open");
    assert!(!i.is_draft && i.value() == "half a sentence");
}
