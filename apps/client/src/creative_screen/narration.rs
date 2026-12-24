//! What the narrator reads of the creative inventory (`docs/specs/narrator.md` § 7).

use super::{CreativeKind, CreativeScreen, H, W};
use crate::gui::Gui;
use crate::narrator::Reader;
use crate::widgets::{Kind, Panel, Widget, tr};

impl CreativeScreen {
    /// It has no title in the game, and its search field is its only component.
    pub(crate) fn narrate(&self, gui: &Gui, data: &rc_data::VersionData, out: &mut Reader<'_>) {
        out.title(&[]);
        if self.kind(data) != CreativeKind::Search {
            return out.screen_usage();
        }
        let (x, y) = ((gui.width as i32 - W) / 2 + 82, (gui.height as i32 - H) / 2 + 6);
        let field = Widget::new(1, Kind::Field(Box::new(self.search.clone())), x, y, 80, 9, Vec::new());
        let mut panel = Panel::new(vec![field.named(tr(&gui.lang, "itemGroup.search", &[]))]);
        panel.focus_widget(1);
        panel.narrate(out, true);
    }
}
