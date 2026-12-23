//! What the narrator reads of the advancements screen (`docs/specs/narrator.md` § 7).

use super::{AdvancementsScreen, Gui};
use crate::narrator::Reader;
use crate::widgets::tr;

impl AdvancementsScreen {
    /// Neither the tabs nor the advancements are read, like in the game.
    pub(crate) fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        self.layout(gui);
        out.title(&[&tr(&gui.lang, "gui.advancements", &[])]);
        self.panel.narrate(out, true);
    }
}
