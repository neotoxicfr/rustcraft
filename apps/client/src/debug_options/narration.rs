//! What the narrator reads of the F3 options (`docs/specs/narrator.md` § 7).

use super::{DebugScreen, FIELD, Gui, tr};
use crate::narrator::Reader;
use crate::widgets::Kind;

impl DebugScreen {
    /// The list was filtered since the last call.
    pub(crate) fn options_filtered(&mut self) -> bool {
        let Some(s) = &mut self.options_screen else { return false };
        let text = |s: &super::OptionsScreen| match s.panel.get(FIELD).map(|w| &w.kind) {
            Some(Kind::Field(f)) => f.value(),
            _ => String::new(),
        };
        let now = text(s);
        let changed = now != s.told;
        s.told = now;
        changed
    }

    pub(crate) fn narrate_options(&mut self, gui: &Gui, scale: i32, out: &mut Reader<'_>) {
        let Some(mut s) = self.options_screen.take() else { return };
        s.mount(gui, self, scale);
        out.title(&[&tr(&gui.lang, "debug.options.title", &[])]);
        s.panel.narrate(out, true);
        self.options_screen = Some(s);
    }
}
