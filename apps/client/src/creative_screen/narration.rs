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
    /// The tabs, the search field, then the slots.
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
        let mut widgets = Vec::new();
        for (k, t) in data.creative.tabs.iter().enumerate().filter(|&(k, _)| self.visible(data, k)) {
            let (x, y, w, h) = super::tab_rect(t, corner);
            let name = tr(lang, "gui.narrate.tab", &[tr(lang, &t.title, &[])]);
            let tab = Widget::new(super::TABS + k as u32 + 1, Kind::Button, x, y, w, h, Vec::new());
            widgets.push(tab.saying(|s| (s.title, s.usage) = (Some(name), Some([String::new(), String::new()]))));
        }
        if self.kind(data) == CreativeKind::Search {
            let [x, y, w, h] = Self::search_rect(corner);
            let field = Widget::new(super::SEARCH + 1, Kind::Field(Box::new(self.search.clone())), x, y, w, h, Vec::new());
            widgets.push(field.named(tr(lang, "itemGroup.search", &[])));
        }
        let read = |key, place, focused| self.told_slot(gui, data, inv, rules, around, (key, place, focused));
        let groups = slots::groups(&self.nodes_from(corner, data), around, out, &read);
        let extras: Vec<_> = groups.into_iter().map(|group| Extra::Slots { before: None, group }).collect();
        let mut panel = Panel::new(widgets);
        if let Some(Target::Button(id)) = around.focus {
            panel.focus_widget(id + 1);
        }
        panel.hover_at(around.mouse);
        panel.narrate_among(out, true, &extras, &|_, _| {});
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
