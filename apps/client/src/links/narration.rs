//! What the narrator reads of a confirmation (`docs/specs/narrator.md` § 7).

use super::{Confirm, Gui, Kind, Layout, layout_key};
use crate::narrator::Reader;
use crate::widgets::tr;

impl Confirm {
    pub(crate) fn narrate(&mut self, gui: &Gui, out: &mut Reader<'_>) {
        // Its components are placed by the layout.
        if self.layout.as_ref().is_none_or(|l| l.built_for != layout_key(gui)) {
            self.layout = Some(Layout::new(&self.kind, gui, &mut self.panel));
        }
        let t = |key: &str, args: &[String]| tr(&gui.lang, key, args);
        match &self.kind {
            Kind::Link(url) => out.title(&[&t("chat.link.confirm", &[]), url, &t("chat.link.warning", &[])]),
            Kind::Command { command, key, .. } => {
                let message = t(key, std::slice::from_ref(command));
                out.title(&[&t("multiplayer.confirm_command.title", &[]), &message]);
            }
        }
        self.panel.narrate(out, true);
    }
}
