//! What the narrator reads of the trades (`docs/specs/narrator.md` § 7).

use super::{Trade, offer_button};
use crate::widgets::{Kind, Widget};

/// The buttons of the offers, which have no name, like in the game, and the one with the focus.
pub(crate) fn told_buttons(t: &Trade, (gx, gy): (i32, i32)) -> (Vec<Widget>, Option<u32>) {
    let button = |i: usize| {
        let (x, y, w, h) = offer_button(i, gx, gy);
        Widget::new(i as u32 + 1, Kind::Button, x, y, w, h, Vec::new())
    };
    ((0..t.offers.len().min(7)).map(button).collect(), t.focused.map(|i| i as u32 + 1))
}
