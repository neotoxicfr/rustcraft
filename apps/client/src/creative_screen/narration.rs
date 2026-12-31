//! What the narrator reads of the creative inventory (`docs/specs/narrator.md` § 7).

use super::{CreativeKind, CreativeScreen, Hit};
use crate::gui::Gui;
use crate::inventory::PlayerInventory;
use crate::menu::{Kind as Menu, Rules, same};
use crate::narrator::Reader;
use crate::slot_focus::Target;
use crate::slot_narration::{self as slots, Around, Told};
use crate::widgets::{Extra, Kind, Panel, Widget, tr};

impl CreativeScreen {
    /// The two rows of tabs, the search field, then the slots.
    pub(crate) fn narrate(
        &self,
        gui: &Gui,
        data: &rc_data::VersionData,
        inv: &PlayerInventory,
        rules: &dyn Rules,
        around: &Around<'_>,
        out: &mut Reader<'_>,
    ) {
        let lang = &gui.lang;
        out.title(&[&tr(lang, "container.creative_inventory", &[])]);
        let corner = super::origin(gui);
        let mut extras: Vec<_> = ["top", "bottom"].iter().filter_map(|r| self.told_tabs(gui, data, around, r)).collect();
        let mut widgets = Vec::new();
        if self.kind(data) == CreativeKind::Search {
            let [x, y, w, h] = Self::search_rect(corner);
            let field = Widget::new(super::SEARCH + 1, Kind::Field(Box::new(self.search.clone())), x, y, w, h, Vec::new());
            widgets.push(field.named(tr(lang, "itemGroup.search", &[])));
        }
        let read = |key, place, focused| self.told_slot(gui, data, inv, rules, around, (key, place, focused));
        let groups = slots::groups(&self.nodes_from(corner, data), around, out, &read);
        extras.extend(groups.into_iter().map(|group| Extra::Slots { before: None, group }));
        let mut panel = Panel::new(widgets);
        if let Some(Target::Button(id)) = around.focus {
            panel.focus_widget(id + 1);
        }
        panel.hover_at(around.mouse);
        panel.narrate_among(out, true, &extras, &|_, _| {});
    }

    /// A row of tabs, an element while it has the tab shown or the mouse.
    fn told_tabs(&self, gui: &Gui, data: &rc_data::VersionData, around: &Around<'_>, row: &str) -> Option<Extra> {
        let tabs = self.row_of_tabs(data, row == "top");
        let shown = tabs.iter().position(|&(k, _)| k == self.tab);
        let (mx, my) = around.mouse.map_or((-1, -1), |(x, y)| (x.floor() as i32, y.floor() as i32));
        let hovered = tabs.iter().position(|(_, t)| {
            let (x, y, w, h) = super::tab_rect(t, super::origin(gui));
            (x..x + w).contains(&mx) && (y..y + h).contains(&my)
        });
        shown.or(hovered)?;
        Some(Extra::Tabs {
            bar: Some(tr(&gui.lang, &format!("narration.tab_navigation.{row}"), &[])),
            names: tabs.iter().map(|(_, t)| tr(&gui.lang, &t.title, &[])).collect(),
            shown: shown.unwrap_or_default(),
            hovered,
            focused: tabs.iter().any(|&(k, _)| around.focus == Some(Target::Button(super::TABS + k as u32))),
            hint: String::new(),
        })
    }

    fn told_slot(
        &self,
        gui: &Gui,
        data: &rc_data::VersionData,
        inv: &PlayerInventory,
        rules: &dyn Rules,
        around: &Around<'_>,
        (key, place, focused): (usize, Option<String>, bool),
    ) -> Told {
        let (lang, name_of) = (&*gui.lang, around.name_of);
        let hit = super::hit_of(key);
        let (stack, carried) = (self.slot_stack(inv, hit), inv.carried.as_ref());
        let what = slots::contents(lang, stack, name_of);
        let (title, usage) = match (hit, carried) {
            (Hit::Trash, _) => {
                (tr(lang, "inventory.binSlot", &[]), carried.map(|c| slots::destroys(lang, c, focused, name_of)))
            }
            (Hit::Grid(i), _) => {
                let tab = tr(lang, &data.creative.tabs[self.tab].title, &[]);
                let k = 9 * self.first_row() as usize + i;
                let at = slots::in_grid(lang, k, self.grid_len().max(45), 9);
                let usage = match (stack, carried) {
                    (_, None) => stack.map(|_| slots::picks_up(lang, focused)),
                    (Some(s), Some(c)) if same(s, c) => {
                        (c.count < rules.max_stack(c)).then(|| slots::picks_up(lang, focused))
                    }
                    (_, Some(c)) => Some(slots::destroys(lang, c, focused, name_of)),
                };
                (tr(lang, "narration.creative_item.located", &[what, tab, at]), usage)
            }
            (Hit::Menu(i), _) => {
                let accept = crate::menu::slot_def(Menu::Player, i, 46).accept;
                let takes = carried.is_some_and(|c| match accept {
                    crate::menu::Accept::Armor(e) => rules.equip_slot(c) == e,
                    _ => true,
                });
                let usage = slots::usage(lang, (stack, carried), takes, focused, rules, name_of);
                (slots::title(lang, what, (Menu::Player, i, 46), "", place), usage)
            }
        };
        Told { title, usage: usage.filter(|_| !around.spectator), hint: slots::hint(stack, around) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_ecarts_m41::{Ears, KEYBOARD, Stage};

    /// A row of tabs says its name and the place of the tab in it, and counts only with the tab shown.
    #[test]
    fn a_row_of_tabs_says_its_name() {
        let Some(s) = Stage::new() else { return };
        let mut data = rc_data::VersionData::default();
        for (row, title) in [(0, "itemGroup.tools"), (0, "itemGroup.combat"), (1, "itemGroup.search")] {
            let kind = CreativeKind::Search;
            data.creative.tabs.push(rc_data::CreativeTab { kind, row, title: title.into(), ..Default::default() });
        }
        let c = CreativeScreen { tab: 1, ..Default::default() };
        let focus = Some(Target::Button(super::super::TABS + 1));
        let (name_of, tooltip_of) = (&|_: &_| String::new(), &|_: &_| String::new());
        let around = Around { focus, mouse: None, name_of, tooltip_of, enchantments: &[], spectator: false };
        assert!(c.told_tabs(&s.gui, &data, &around, "bottom").is_none());
        let top = c.told_tabs(&s.gui, &data, &around, "top").expect("row");
        let heard = Ears::new().hear(&s.gui.lang, KEYBOARD, |out| top.narrate(out));
        assert!(heard.starts_with(&s.with("gui.narrate.tab", &[&s.t("itemGroup.combat")])), "{heard}");
        let place = s.with("narrator.position.tab.index", &["2", "2"]);
        let row = s.t("narration.tab_navigation.top");
        assert!(heard.contains(&s.with("narrator.position.tab.named", &[&row, &place])), "{heard}");
        assert!(heard.contains(&s.t("narration.tab_navigation.usage")), "{heard}");
    }
}
