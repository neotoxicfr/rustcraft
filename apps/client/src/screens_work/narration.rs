//! What the narrator reads of the anvil and of the beacon (`docs/specs/narrator.md` § 7).

use super::*;
use crate::narrator::Reader;
use crate::slot_narration::{self, Around, Group};
use crate::widgets::{Kind, Widget, chars, tr};

/// The open screen is an anvil whose name field takes what is typed.
pub(crate) fn names_an_item(inv: &crate::inventory::PlayerInventory) -> bool {
    let anvil = inv.container.as_ref().filter(|c| c.kind == crate::menu::Kind::Special(Sp::Anvil));
    anvil.is_some_and(|c| c.extra.work.typing && c.slots.first().is_some_and(Option::is_some))
}

/// The list of the patterns, recipes or enchantments of the screen.
pub(crate) fn told_list(
    c: &Container,
    s: Sp,
    corner: (i32, i32),
    rules: &dyn crate::menu::Rules,
    around: &Around<'_>,
    out: &Reader<'_>,
) -> Option<Group> {
    let (w, lang) = (&c.extra.work, out.lang);
    let button = |label: String| tr(lang, "gui.narrate.button", &[label]);
    let chosen = |i: usize, title: String| {
        if i as i32 == c.props[0] { tr(lang, "narrator.select", &[title]) } else { title }
    };
    let recipe = |i: usize| {
        let name = w.recipes[i].as_ref().map_or_else(String::new, around.name_of);
        (chosen(i, tr(lang, "narration.recipe", &[button(name)])), None)
    };
    let pattern = |i: usize| {
        let dye = c.slots[1].as_ref().and_then(|d| dye_index(rules.item_name(d)));
        (chosen(i, button(tr(lang, &pattern_key(w.patterns[i], dye), &[]))), None)
    };
    let enchantment = |i: usize| {
        let lines = enchant_lines(c, i, around.enchantments).unwrap_or_default();
        let mut lines = lines.iter().map(|l| rc_text::plain_string(l, lang));
        let clue = button(lines.next().unwrap_or_default());
        let costs = lines.collect::<Vec<_>>().join("\n");
        (clue, Some(costs).filter(|costs| !costs.is_empty()))
    };
    let (list, read): (_, &dyn Fn(usize) -> (String, Option<String>)) = match s {
        Sp::Stonecutter => ((list_of(c, s, corner).count, 4, "recipe"), &recipe),
        Sp::Loom => ((list_of(c, s, corner).count, 4, "pattern"), &pattern),
        Sp::Enchant => ((3, 1, "enchantment"), &enchantment),
        _ => return None,
    };
    Some(slot_narration::of_buttons(nodes(c, s, corner).first()?, list, around, out, read))
}

/// The components of the screen.
pub(crate) fn told_widgets(gui: &Gui, c: &Container, s: Sp, corner: (i32, i32)) -> Vec<Widget> {
    let w = &c.extra.work;
    if s == Sp::Anvil {
        let [x, y, fw, fh] = anvil_field(corner);
        let field = w.name.clone().unwrap_or_else(|| crate::widgets::TextField::new(Vec::new()));
        let field = Widget::new(1, Kind::Field(Box::new(field)), x, y, fw, fh, Vec::new());
        return vec![field.named(tr(&gui.lang, "container.repair", &[]))];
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
    widgets
}
