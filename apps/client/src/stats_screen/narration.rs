//! What the narrator reads of the statistics screen (`docs/specs/narrator.md` § 7).

use super::*;
use crate::dialog::NameOf;
use crate::narrator::{Part, Reader};
use crate::widgets::{Extra, Kind, text_of};

impl StatsScreen {
    pub(crate) fn narrate(
        &mut self,
        gui: &Gui,
        s: &Stats,
        name_of: NameOf<'_>,
        mouse: Option<(f32, f32)>,
        out: &mut Reader<'_>,
    ) {
        self.layout(gui);
        let t = |key: &str| tr(&gui.lang, key, &[]);
        out.title(&[&t("gui.stats")]);
        let hovered = mouse.and_then(|m| self.tab_at(m));
        let hint = match hovered {
            Some(i) if self.loaded && !self.active[i] => t("gui.stats.none_found"),
            _ if !self.loaded => t("multiplayer.downloadingStats"),
            _ => String::new(),
        };
        let names = ["stat.generalButton", "stat.itemsButton", "stat.mobsButton"].map(t).to_vec();
        let focused = self.tabs.get(&self.panel).is_some();
        let tabs = [Extra::Tabs { bar: None, names, shown: self.tab, hovered, focused, hint }];
        if self.loaded && self.tab == 1 && !self.items.is_empty() {
            return self.items_panel(gui, name_of, mouse).narrate_among(out, true, &tabs, &|_, _| {});
        }
        self.panel.narrate_among(out, true, &tabs, &|i, out| {
            let text = match self.tab {
                0 => self.general.get(i).map(|(id, name)| {
                    let value = stats::format(CUSTOM_STATS[*id].1, s.get(stats::CUSTOM, *id as i32));
                    format!("{} {value}", text_of(name))
                }),
                _ => self.mobs.get(i).map(|(id, name)| {
                    let lines = mob_lines(&gui.lang, s, *id, name);
                    format!("{}. {}", text_of(&lines.killed), text_of(&lines.killed_by))
                }),
            };
            out.tr(Part::Title, "narrator.select", &[text.unwrap_or_default()]);
        });
    }

    /// The Items list as rows of components: the sort buttons, then one item per row. Only those of
    /// the row under the mouse are needed.
    fn items_panel(&self, gui: &Gui, name_of: NameOf<'_>, mouse: Option<(f32, f32)>) -> Panel {
        let mut panel = Panel::new(self.panel.widgets.clone());
        panel.focus = self.panel.focus;
        let Some(l) = &self.panel.list else { return panel };
        let (rh, x) = (self.row_h(), l.row_left() + 2);
        let mut l = l.clone();
        let row = mouse.and_then(|m| l.entry_at(m));
        l.entries.clear();
        l.rows = (0..self.rows() as i32).map(|i| (i * rh, rh)).collect();
        let mut component = |i: usize, w: Widget| {
            let mut w = w;
            (w.in_list, w.y) = (true, i as i32 * rh + 2 + w.y);
            panel.widgets.push(w);
        };
        match row {
            Some(0) => {
                for (c, (.., name)) in COLUMNS.iter().enumerate() {
                    let name = tr(&gui.lang, &format!("stat_type.minecraft.{name}"), &[]);
                    let mut w = Widget::new(100 + c as u32, Kind::Button, x + col_x(c) - 18, 1, 18, 18, chars(&name));
                    w.set_tooltip(gui, &name);
                    component(0, w);
                }
            }
            Some(i) => {
                let name = self.items.get(i - 1).map_or_else(String::new, |r| name_of(&r.stack));
                let label = Kind::Label { color: 0, centered: false };
                let item = Widget::new(99, label, x, 0, 18, 18, Vec::new())
                    .saying(|s| s.title = Some(tr(&gui.lang, "narration.item", &[name])));
                component(i, item);
            }
            None => {}
        }
        panel.list = Some(l);
        panel.hover_at(mouse);
        panel
    }
}
