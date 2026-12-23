//! What the narrator reads of the resource packs screen (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::Reader;
use crate::widgets::Extra;

impl PackScreen {
    /// The confirmation shown above the packs, `None` for the packs themselves.
    pub(crate) fn narrated(&self) -> Option<u32> {
        let title = |c: &Column| crate::narrator::kind_of(&format!("{:?}", c.title));
        match self.confirm.as_ref()? {
            Confirm::Incompatible(_, c) | Confirm::Drop(_, c) | Confirm::Notice(c) => Some(title(c)),
        }
    }

    pub(crate) fn edits_directly(&self) -> bool {
        self.confirm.is_none() && self.panel.edits_directly()
    }

    pub(crate) fn narrate(&mut self, gui: &Gui, mouse: Option<(f32, f32)>, out: &mut Reader<'_>) {
        if let Some(Confirm::Incompatible(_, c) | Confirm::Drop(_, c) | Confirm::Notice(c)) = &mut self.confirm {
            c.layout(gui);
            return c.narrate(out);
        }
        self.layout(gui);
        out.title(&[&tr(&gui.lang, "resourcePack.title", &[])]);
        let focus = list_focus(&self.panel);
        let hit = mouse.and_then(|m| self.hit(m, &gui.lang));
        // Each list starts with its title.
        let list = |side: Side| {
            let packs = self.visible(side, &gui.lang);
            let (before, title) = match side {
                Side::Available => (AVAILABLE, "pack.available.title"),
                Side::Selected => (SELECTED, "pack.selected.title"),
            };
            let hovered = hit.as_ref().filter(|h| h.0 == side).map(|h| h.1.clone());
            let name = |id: &String| {
                let title = self.known.get(id).map_or_else(String::new, |s| plain(&s.entry.title, &gui.lang));
                tr(&gui.lang, "narrator.select", &[title])
            };
            Extra::Rows {
                before,
                rows: std::iter::once(tr(&gui.lang, title, &[])).chain(packs.iter().map(name)).collect(),
                hovered: hovered.and_then(|id| row_index(Some(&Row::Pack(id)), &packs)),
                selected: row_index(self.rows[side as usize].as_ref(), &packs),
                focused: focus == Some(side),
            }
        };
        self.panel.narrate_among(out, true, &[list(Side::Available), list(Side::Selected)], &|_, _| {});
    }
}
