//! Text fields: how a long text scrolls under the cursor, and what counts as a double click. Each test
//! fails on the code before it.

use super::*;
use std::time::Duration;

/// 6 px a character, 60 px for `W`.
struct Six;
impl rc_text::Metrics for Six {
    fn advance(&self, _: &str, c: char) -> (f32, f32) {
        (if c == 'W' { 60.0 } else { 6.0 }, 1.0)
    }
}

/// Useful width of the fields: 10 narrow characters.
const INNER: i32 = 60;

/// First character shown and the one after the last, as the next draw finds them.
fn shown(t: &TextField) -> (usize, usize) {
    let all = chars(&t.value());
    let start = t.scrolled(&Six, &all, INNER);
    let mut sums = Vec::new();
    visible_widths(&Six, &all[start..], INNER, &mut sums);
    (start, start + visible_count(&Six, &all[start..], INNER, &sums, true))
}

fn field(text: &str) -> TextField {
    let mut t = TextField::new(Vec::new());
    t.max_len = 100;
    t.set_value(text);
    t
}

/// The text only moves once the cursor leaves the part shown, then by a whole page: before, the
/// cursor stayed against the right edge and the text slid under it at each arrow.
#[test]
fn field_scrolls_by_pages_when_walking_back() {
    let mut t = field(&"a".repeat(30));
    assert_eq!(shown(&t), (20, 30));
    let none = ModifiersState::empty();
    for cursor in (21..30).rev() {
        t.key(KeyCode::ArrowLeft, none);
        assert_eq!((t.cursor, shown(&t)), (cursor, (20, 30)), "still in the part shown");
    }
    t.key(KeyCode::ArrowLeft, none);
    assert_eq!((t.cursor, shown(&t)), (20, (10, 20)), "a page back");
    t.key(KeyCode::End, none);
    assert_eq!(shown(&t), (20, 30));
    t.key(KeyCode::Home, none);
    assert_eq!(shown(&t), (0, 10));
}

/// The view moves by as many characters as are missing, not by their width: after a wide one, the
/// cursor stays out of the part shown.
#[test]
fn wide_character_can_leave_the_cursor_outside() {
    let mut t = field("aaaaaaaaaaW");
    let none = ModifiersState::empty();
    t.key(KeyCode::Home, none);
    assert_eq!(shown(&t), (0, 10));
    t.key(KeyCode::End, none);
    assert_eq!((t.cursor, shown(&t)), (11, (2, 10)));
}

/// Selecting everything places the anchor last: a long text goes back to its start.
#[test]
fn selecting_everything_shows_the_start_of_the_text() {
    let mut t = field(&"a".repeat(30));
    assert_eq!(shown(&t).0, 20);
    t.key(KeyCode::KeyA, ModifiersState::CONTROL);
    assert_eq!((t.selection(), shown(&t).0), ((0, 30), 0));
}

/// A click in a scrolled field aims from its first visible character, and a drag past the left edge
/// goes on scrolling.
#[test]
fn click_and_drag_follow_the_scroll() {
    let mut t = field(&"a".repeat(30));
    let (start, end) = shown(&t);
    t.drawn_as(start, 4, (1..=end - start).map(|k| 6.0 * k as f32).collect());
    t.click(4 + 13, INNER + 8, false, false);
    assert_eq!(t.selection(), (22, 22));
    t.drag(-50, INNER + 8);
    assert_eq!((t.selection(), shown(&t).0), ((20, 22), 10));
}

/// Same button, less than 250 ms after the last click taken; a double click counts for the next.
#[test]
fn double_clicks_depend_on_the_time_and_the_button_only() {
    let (t0, ms) = (Instant::now(), Duration::from_millis);
    let mut timer = ClickTimer::default();
    assert!(!timer.double(t0, 0));
    timer.accept(t0, 0);
    assert!(timer.double(t0 + ms(249), 0));
    assert!(!timer.double(t0 + ms(250), 0) && !timer.double(t0 + ms(10), 1));
}
