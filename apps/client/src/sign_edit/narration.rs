//! What the narrator reads of the sign editor (`docs/specs/narrator.md` § 7).

use super::{Gui, SignEdit};
use crate::narrator::Reader;
use crate::widgets::tr;

impl SignEdit {
    /// Its title, then the line or the button with the focus or under the mouse.
    pub(crate) fn narrate(&self, gui: &Gui, out: &mut Reader<'_>) {
        let key = if self.hanging { "hanging_sign.edit" } else { "sign.edit" };
        out.title(&[&tr(&gui.lang, key, &[])]);
        self.panel.narrate(out, true);
    }
}
