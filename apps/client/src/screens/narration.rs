//! What the narrator reads of the container screens (`docs/specs/narrator.md` § 7): their title, their
//! slots and the few components some of them have.

use super::{Gui, Kind, PlayerInventory, Rules, Target};
use crate::menu_special::Sp;
use crate::narrator::Reader;
use crate::recipe_book::RecipeBook;
use crate::slot_focus::{self, Node};
use crate::slot_narration::{self, Around};
use crate::widgets::{Extra, Panel, tr};

pub(crate) fn narrate(
    gui: &Gui,
    inv: &PlayerInventory,
    book: &RecipeBook,
    rules: &dyn Rules,
    around: &Around<'_>,
    out: &mut Reader<'_>,
) {
    let title = match &inv.container {
        Some(c) => c.title.as_ref().map_or_else(String::new, |t| rc_text::plain_string(t, &gui.lang)),
        None => tr(&gui.lang, "container.crafting", &[]),
    };
    out.title(&[&title]);
    let (kind, slots, ..) = super::current(inv);
    let has_book = crate::recipe_book::book_type(kind).is_some();
    let shown = (has_book && book.visible, RecipeBook::narrow(gui));
    let (x, y, ..) = super::origin(gui, kind, slots.len(), shown);
    let (mut slots, mut carried) = (slots.to_vec(), inv.carried.clone());
    // A book shown alone covers the slots.
    let nodes = if shown == (true, true) { Vec::new() } else { slot_focus::slot_nodes(kind, slots.len(), (x, y)) };
    let disabled = super::disabled_cells(inv);
    let menu =
        crate::menu::Menu { kind, slots: &mut slots, carried: &mut carried, rules, creative: false, trade: None, disabled };
    let read = |i, place, focused| slot_narration::of_menu(&gui.lang, &menu, &title, around, (i, place, focused));
    let mut groups = slot_narration::groups(&nodes, around, out, &read);
    if has_book {
        return book.narrate(gui, kind, x, around, groups, out);
    }
    let (widgets, buttons) = match (&inv.container, kind) {
        (Some(c), Kind::Special(Sp::Merchant)) => {
            groups.push(crate::screens_trade::told_offers(&c.extra.trade, (x, y), rules, around, out));
            Default::default()
        }
        (Some(c), Kind::Special(s @ (Sp::Anvil | Sp::Beacon))) => {
            (crate::screens_work::told_widgets(gui, c, s, (x, y)), crate::screens_work::nodes(c, s, (x, y)))
        }
        (Some(c), Kind::Special(s)) => {
            groups.extend(crate::screens_work::told_list(c, s, (x, y), rules, around, out));
            Default::default()
        }
        _ => Default::default(),
    };
    groups.sort_by_key(|g| g.tab);
    let after = |tab: i32| buttons.iter().filter(|b| b.tab > tab).filter_map(Node::first_button).min().map(|id| id + 1);
    let extras: Vec<_> = groups.into_iter().map(|group| Extra::Slots { before: after(group.tab), group }).collect();
    let mut panel = Panel::new(widgets);
    panel.hover_at(around.mouse);
    if let Some(Target::Button(id)) = around.focus {
        panel.focus_widget(id + 1);
    }
    panel.narrate_among(out, true, &extras, &|_, _| {});
}
