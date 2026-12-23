//! What the narrator reads of the sign editor (`docs/specs/narrator.md` § 7).

use super::{Gui, SignEdit};
use crate::narrator::Reader;
use crate::widgets::{Panel, Widget, tr};

impl SignEdit {
    /// Its title and its only button: the lines are not read, like in the game.
    pub(crate) fn narrate(&self, gui: &Gui, mouse: Option<(f32, f32)>, out: &mut Reader<'_>) {
        let t = |key: &str| tr(&gui.lang, key, &[]);
        out.title(&[&t(if self.hanging { "hanging_sign.edit" } else { "sign.edit" })]);
        let (w, h) = (gui.width as i32, gui.height as i32);
        let mut panel = Panel::new(vec![Widget::button(1, w / 2 - 100, h / 4 + 144, 200, &t("gui.done"))]);
        panel.hover_at(mouse);
        if self.done_focused {
            panel.focus_widget(1);
        }
        panel.narrate(out, true);
    }
}
