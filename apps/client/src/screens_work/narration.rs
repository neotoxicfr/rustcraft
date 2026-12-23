//! What the narrator reads of the anvil and of the beacon (`docs/specs/narrator.md` § 7).

use super::*;
use crate::widgets::{Kind, Widget, chars, tr};

/// The open screen is an anvil whose name field takes what is typed.
pub(crate) fn names_an_item(inv: &crate::inventory::PlayerInventory) -> bool {
    let anvil = inv.container.as_ref().filter(|c| c.kind == crate::menu::Kind::Special(Sp::Anvil));
    anvil.is_some_and(|c| c.slots.first().is_some_and(Option::is_some))
}

/// The components of the screen and the one with the focus.
pub(crate) fn told_widgets(gui: &Gui, c: &Container, s: Sp, corner: (i32, i32)) -> (Vec<Widget>, Option<u32>) {
    let w = &c.extra.work;
    if s == Sp::Anvil {
        let [x, y, fw, fh] = anvil_field(corner);
        let field = w.name.clone().unwrap_or_else(|| crate::widgets::TextField::new(Vec::new()));
        let field = Widget::new(1, Kind::Field(Box::new(field)), x, y, fw, fh, Vec::new());
        return (vec![field.named(tr(&gui.lang, "container.repair", &[]))], Some(1));
    }
    let button = |i: usize, x: i32, y: i32, label: &str| {
        let mut b = Widget::new(i as u32 + 1, Kind::Button, x, y, 22, 22, chars(label));
        b.set_tooltip(gui, label);
        b.active = beacon_active(c, i);
        b
    };
    let effect = |(i, b): (usize, BeaconButton)| {
        let name = rc_text::plain_string(&beacon_effect(w, &b), &gui.lang);
        // An effect is read without the word "button".
        button(i, b.x, b.y, &name).saying(|s| s.title = Some(name.clone()))
    };
    let mut widgets: Vec<Widget> = beacon_buttons(w, corner.0, corner.1).enumerate().map(effect).collect();
    for (i, x, key) in [(BEACON_CONFIRM, 164, "gui.done"), (BEACON_CANCEL, 190, "gui.cancel")] {
        widgets.push(button(i, corner.0 + x, corner.1 + 107, &tr(&gui.lang, key, &[])));
    }
    (widgets, w.beacon_focus.map(|i| i as u32 + 1))
}
