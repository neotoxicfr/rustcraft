//! What the narrator reads of the container screens (`docs/specs/narrator.md` § 7): their title and
//! the few components some of them have. The slots are not read, like in the game.

use super::{Gui, Kind, PlayerInventory, Rules, Target};
use crate::dialog::NameOf;
use crate::menu_special::Sp;
use crate::narrator::Reader;
use crate::recipe_book::RecipeBook;
use crate::widgets::{Panel, tr};

#[allow(clippy::too_many_arguments)]
pub(crate) fn narrate(
    gui: &Gui,
    inv: &PlayerInventory,
    book: &RecipeBook,
    name_of: NameOf<'_>,
    rules: &dyn Rules,
    focus: Option<Target>,
    mouse: Option<(f32, f32)>,
    out: &mut Reader<'_>,
) {
    let title = match &inv.container {
        Some(c) => c.title.as_ref().map_or_else(String::new, |t| rc_text::plain_string(t, &gui.lang)),
        None => tr(&gui.lang, "container.crafting", &[]),
    };
    out.title(&[&title]);
    let (kind, slots, ..) = super::current(inv);
    if crate::recipe_book::book_type(kind).is_some() {
        let (x, ..) = super::origin(gui, kind, slots.len(), (book.visible, RecipeBook::narrow(gui)));
        return book.narrate(gui, kind, x, name_of, focus, mouse, out);
    }
    let widgets = match (&inv.container, kind) {
        (Some(c), Kind::Special(s @ (Sp::Anvil | Sp::Beacon | Sp::Merchant))) => {
            let (w, h) = crate::menu_special::image_size(s);
            let corner = ((gui.width as i32 - w) / 2, (gui.height as i32 - h) / 2);
            match s {
                Sp::Merchant => crate::screens_trade::told_buttons(&c.extra.trade, corner, rules, &gui.lang, name_of),
                _ => crate::screens_work::told_widgets(gui, c, s, corner),
            }
        }
        _ => Vec::new(),
    };
    let mut panel = Panel::new(widgets);
    panel.hover_at(mouse);
    if let Some(Target::Button(id)) = focus {
        panel.focus_widget(id + 1);
    }
    panel.narrate(out, true);
}
