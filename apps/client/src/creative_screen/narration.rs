//! What the narrator reads of the creative inventory (`docs/specs/narrator.md` § 7).

use super::{CreativeKind, CreativeScreen};
use crate::gui::Gui;
use crate::narrator::Reader;
use crate::slot_focus::Target;
use crate::widgets::{Kind, Panel, Widget, tr};

impl CreativeScreen {
    /// The tabs and the search field, `focus` being the element of the screen that has the focus.
    pub(crate) fn narrate(
        &self,
        gui: &Gui,
        data: &rc_data::VersionData,
        focus: Option<Target>,
        mouse: Option<(f32, f32)>,
        out: &mut Reader<'_>,
    ) {
        out.title(&[&tr(&gui.lang, "container.creative_inventory", &[])]);
        let corner = super::origin(gui);
        let mut widgets = Vec::new();
        for (k, t) in data.creative.tabs.iter().enumerate().filter(|&(k, _)| self.visible(data, k)) {
            let (x, y, w, h) = super::tab_rect(t, corner);
            let name = tr(&gui.lang, "gui.narrate.tab", &[tr(&gui.lang, &t.title, &[])]);
            let tab = Widget::new(super::TABS + k as u32 + 1, Kind::Button, x, y, w, h, Vec::new());
            widgets.push(tab.saying(|s| (s.title, s.usage) = (Some(name), Some([String::new(), String::new()]))));
        }
        if self.kind(data) == CreativeKind::Search {
            let [x, y, w, h] = Self::search_rect(corner);
            let field = Widget::new(super::SEARCH + 1, Kind::Field(Box::new(self.search.clone())), x, y, w, h, Vec::new());
            widgets.push(field.named(tr(&gui.lang, "itemGroup.search", &[])));
        }
        let mut panel = Panel::new(widgets);
        if let Some(Target::Button(id)) = focus {
            panel.focus_widget(id + 1);
        }
        panel.hover_at(mouse);
        panel.narrate(out, true);
    }
}
