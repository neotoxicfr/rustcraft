//! Which of the mouse and the keyboard drives the open screen: the rule of every screen, and the
//! state of those with slots (a [`crate::widgets::Panel`] keeps its own).
//!
//! Tab, and the arrows and Enter / Space while no text field takes them, give the hand to the
//! keyboard: nothing is hovered any more and the cursor hides. A button, the wheel, or the mouse
//! moved by more than 7 interface pixels gives it back.

use std::cell::Cell;

use winit::keyboard::KeyCode;

use crate::slot_focus::Rect;

/// Interface pixels the mouse travels before it takes the hand back.
const SWITCH_DISTANCE: f32 = 7.0;

#[derive(Clone, Copy, Default)]
struct Mode {
    keyboard: bool,
    /// Where the mouse was when the keyboard took over.
    anchor: Option<(f32, f32)>,
}

/// What a frame driven by the keyboard draws with. The screens are given the middle of the focused
/// element as their mouse: what they highlight under the mouse is then what has the focus.
#[derive(Clone, Copy)]
struct Focused {
    rect: Option<Rect>,
    real_mouse: Option<(f32, f32)>,
}

thread_local! {
    static MODE: Cell<Mode> = const { Cell::new(Mode { keyboard: false, anchor: None }) };
    static FRAME: Cell<Option<Focused>> = const { Cell::new(None) };
}

/// Start of a frame, the mouse being at `real_mouse`; `rect`: the focused element of the open screen
/// with slots (`None`: no such screen, or the mouse drives it). Returns the mouse to give the screen.
pub(crate) fn frame(real_mouse: Option<(f32, f32)>, rect: Option<Option<Rect>>) -> Option<(f32, f32)> {
    FRAME.set(rect.map(|rect| Focused { rect, real_mouse }));
    match rect {
        Some(focused) => focused.map(middle),
        None => real_mouse,
    }
}

/// Middle of an element.
pub(crate) fn middle((x, y, w, h): Rect) -> (f32, f32) {
    (x as f32 + w as f32 / 2.0, y as f32 + h as f32 / 2.0)
}

/// The focused element of the screen being drawn, while the keyboard drives it.
pub(crate) fn focus_rect() -> Option<Rect> {
    FRAME.get()?.rect
}

/// Where the mouse really is, for what follows it in both modes; `given`: the screen's mouse.
pub(crate) fn real_mouse(given: Option<(f32, f32)>) -> Option<(f32, f32)> {
    FRAME.get().map_or(given, |f| f.real_mouse)
}

/// The keyboard drives the screen.
pub(crate) fn keyboard() -> bool {
    MODE.get().keyboard
}

/// The key gives the hand to the keyboard; `typing`: a text field takes the keys.
pub(crate) fn steers(k: KeyCode, typing: bool) -> bool {
    k == KeyCode::Tab || !typing && (crate::widgets::keyboard_input(k) || crate::widgets::selection_key(k))
}

/// The mouse at `m` has gone far enough from `anchor`, where the keyboard took over, to take the hand back.
pub(crate) fn away(anchor: (f32, f32), m: (f32, f32)) -> bool {
    let (dx, dy) = (m.0 - anchor.0, m.1 - anchor.1);
    dx * dx + dy * dy > SWITCH_DISTANCE * SWITCH_DISTANCE
}

/// Key pressed on a screen, the mouse being at `mouse`. `typing`: a text field takes the keys.
pub(crate) fn key(k: KeyCode, repeat: bool, typing: bool, mouse: Option<(f32, f32)>) {
    // Of the keys held, only Tab does.
    if steers(k, typing || repeat) && !keyboard() {
        MODE.set(Mode { keyboard: true, anchor: mouse });
    }
}

/// A mouse button or the wheel was used, or the mouse went back to a screen just opened with it.
pub(crate) fn mouse() {
    MODE.set(Mode::default());
}

/// Mouse at `m` (interface units).
pub(crate) fn moved(m: (f32, f32)) {
    let Mode { keyboard: true, anchor } = MODE.get() else { return };
    let Some(from) = anchor else { return MODE.set(Mode { keyboard: true, anchor: Some(m) }) };
    if away(from, m) {
        mouse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_input_drives_the_screen() {
        let at = Some((100.0, 50.0));
        mouse();
        key(KeyCode::KeyA, false, false, at);
        assert!(!keyboard(), "a letter steers nothing");
        key(KeyCode::ArrowDown, false, true, at);
        key(KeyCode::Space, false, true, at);
        assert!(!keyboard(), "the arrows and Space go to the field being typed in");
        key(KeyCode::ArrowDown, true, false, at);
        assert!(!keyboard(), "a repeated arrow");
        for k in [KeyCode::ArrowDown, KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space] {
            mouse();
            key(k, false, false, at);
            assert!(keyboard(), "{k:?}");
        }
        mouse();
        key(KeyCode::Tab, true, true, at);
        assert!(keyboard(), "Tab always");
        // 7 pixels from where the keyboard took over, not from the last position.
        moved((104.0, 50.0));
        key(KeyCode::ArrowUp, false, false, Some((104.0, 50.0)));
        moved((107.0, 50.0));
        assert!(keyboard());
        moved((107.5, 50.0));
        assert!(!keyboard());
    }
}
