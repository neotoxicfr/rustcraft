//! What the narrator reads of the recipe book and of its button (`docs/specs/narrator.md` § 7).

use super::{ItemStack, Kind, MouseAt, RecipeBook};
use crate::dialog::NameOf;
use crate::gui::Gui;
use crate::narrator::{Part, Priority, Reader};
use crate::slot_focus::Target;
use crate::slot_narration::{Around, Group};
use crate::widgets::tr;

/// Component of the book under the mouse at the last draw.
#[derive(Default, Debug, Clone, PartialEq)]
pub(super) enum Hovered {
    #[default]
    Nothing,
    /// The recipe button: what it shows, and whether it stands for several recipes.
    Recipe(ItemStack, bool),
    Search,
    Filter,
    Tab(usize),
    /// Page arrow, by the end of its translation key.
    Arrow(&'static str),
}

impl RecipeBook {
    /// The elements of the screen, whose image is at the abscissa `x`: the button of the book, what the
    /// mouse or the keyboard is on in the book, then the groups of `slots`.
    pub(crate) fn narrate(
        &self,
        gui: &Gui,
        kind: Kind,
        x: i32,
        around: &Around<'_>,
        slots: Vec<Group>,
        out: &mut Reader<'_>,
    ) {
        let Around { focus, mouse, name_of, .. } = *around;
        let over = |(bx, by)| MouseAt::of(mouse).over(bx, by, 20, 18);
        let button = if focus == Some(Target::Button(super::TOGGLE)) {
            Priority::Focused
        } else if Self::button_pos(gui, kind, x).is_some_and(over) {
            Priority::Hovered
        } else {
            Priority::None
        };
        let in_book = matches!(focus, Some(Target::Button(b)) if b != super::TOGGLE);
        let book = match self.hovered {
            _ if !self.visible => Priority::None,
            _ if in_book => Priority::Focused,
            Hovered::Nothing => Priority::None,
            _ => Priority::Hovered,
        };
        let elements: Vec<_> = [button, book].into_iter().chain(slots.iter().map(|g| g.priority)).collect();
        let items: Vec<_> = elements.iter().enumerate().map(|(k, &p)| (k as u64, p)).collect();
        let Some(k) = out.choose(&items, None) else { return out.screen_usage() };
        let focused = elements[k] == Priority::Focused;
        out.screen_position(k, elements.len(), focused);
        let mut out = out.nest();
        if k > 1 {
            slots[k - 2].narrate(&mut out);
        } else if k == 0 {
            let state = tr(&gui.lang, if self.visible { OPEN[0] } else { OPEN[1] }, &[]);
            let name = tr(&gui.lang, "narrator.button.recipe_book", &[]);
            let name = tr(&gui.lang, "gui.narrate.button", &[name]);
            out.add_pieces(Part::Title, vec![name, state]);
            let does = if self.visible { "close" } else { "open" };
            out.tr(Part::Usage, &format!("narration.button.usage.{}.{does}", by(focused)), &[]);
        } else {
            self.narrate_inside(gui, name_of, focused, &mut out.nest());
        }
    }

    fn narrate_inside(&self, gui: &Gui, name_of: NameOf<'_>, focused: bool, out: &mut Reader<'_>) {
        let t = |key: &str, args: &[String]| tr(&gui.lang, key, args);
        match &self.hovered {
            _ if self.focused => self.narrate_search(out),
            Hovered::Nothing => {}
            Hovered::Recipe(stack, several) => {
                out.tr(Part::Title, "narration.recipe", &[name_of(stack)]);
                let usage = t(&format!("narration.button.usage.{}", by(focused)), &[]);
                if *several {
                    let more = if focused { "narration.recipe.usage.more.keyboard" } else { "narration.recipe.usage.more" };
                    out.add_pieces(Part::Usage, vec![usage, t(more, &[])]);
                } else {
                    out.add(Part::Usage, usage);
                }
            }
            Hovered::Search => self.narrate_search(out),
            Hovered::Filter => {
                let filter = self.settings[self.book].1;
                let name = || t("gui.recipebook.filter", &[]);
                let value = |filter| t("options.generic_value", &[name(), t(self.filter_key(filter), &[])]);
                out.tr(Part::Title, "gui.narrate.button", &[value(filter)]);
                out.tr(Part::Usage, &format!("narration.cycle_button.usage.{}", by(focused)), &[value(!filter)]);
                out.add(Part::Hint, t(self.filter_key(filter), &[]));
            }
            Hovered::Tab(tab) => {
                let name = t(&super::tab_name(self.book, *tab), &[]);
                out.tr(Part::Title, "gui.narrate.tab", &[name]);
            }
            Hovered::Arrow(key) => {
                let name = t("gui.narrate.button", &[t(&format!("gui.recipebook.{key}"), &[])]);
                let pages = [self.page + 1, self.drawn.pages].map(|n| n.to_string());
                out.add_pieces(Part::Title, vec![name, t("narration.recipe_book.current_page", &pages)]);
                out.tr(Part::Usage, &format!("narration.button.usage.{}", by(focused)), &[]);
            }
        }
    }

    fn narrate_search(&self, out: &mut Reader<'_>) {
        let name = tr(out.lang, "gui.recipebook.search_box", &[]);
        out.tr(Part::Title, "gui.narrate.editBox", &[name, self.search.value()]);
    }

    /// Text of the filter button.
    pub(super) fn filter_key(&self, filter: bool) -> &'static str {
        const ONLY: [&str; 4] = [
            "gui.recipebook.toggleRecipes.craftable",
            "gui.recipebook.toggleRecipes.smeltable",
            "gui.recipebook.toggleRecipes.blastable",
            "gui.recipebook.toggleRecipes.smokable",
        ];
        if filter { ONLY[self.book] } else { "gui.recipebook.toggleRecipes.all" }
    }
}

/// Said after the name of the book's button.
const OPEN: [&str; 2] = ["narration.button.state.open", "narration.button.state.closed"];

fn by(focused: bool) -> &'static str {
    if focused { "focused" } else { "hovered" }
}
