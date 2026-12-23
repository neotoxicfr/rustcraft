//! What the narrator reads of the recipe book and of its button (`docs/specs/narrator.md` § 7).

use super::{ItemStack, Kind, MouseAt, RecipeBook};
use crate::dialog::NameOf;
use crate::gui::Gui;
use crate::narrator::{Part, Priority, Reader};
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
    Tab,
}

impl RecipeBook {
    /// The two elements of the screen, whose image is at the abscissa `x`: the button of the book,
    /// then the book itself, which counts as hovered as long as it is open.
    pub(crate) fn narrate(
        &self,
        gui: &Gui,
        kind: Kind,
        x: i32,
        name_of: NameOf<'_>,
        mouse: Option<(f32, f32)>,
        out: &mut Reader<'_>,
    ) {
        let over = |(bx, by)| MouseAt::of(mouse).over(bx, by, 20, 18);
        let button = if self.button_focused {
            Priority::Focused
        } else if Self::button_pos(gui, kind, x).is_some_and(over) {
            Priority::Hovered
        } else {
            Priority::None
        };
        let book = if self.visible { Priority::Hovered } else { Priority::None };
        let Some(k) = out.choose(&[(0, button), (1, book)], None) else { return out.screen_usage() };
        let focused = k == 0 && button == Priority::Focused;
        out.screen_position(k, 2, focused);
        let mut out = out.nest();
        if k == 0 {
            unnamed_button(focused, &mut out);
        } else {
            self.narrate_inside(gui, name_of, &mut out.nest());
        }
    }

    fn narrate_inside(&self, gui: &Gui, name_of: NameOf<'_>, out: &mut Reader<'_>) {
        let t = |key: &str, args: &[String]| tr(&gui.lang, key, args);
        match &self.hovered {
            _ if self.focused => self.narrate_search(out),
            Hovered::Nothing => {}
            Hovered::Recipe(stack, several) => {
                out.tr(Part::Title, "narration.recipe", &[name_of(stack)]);
                let usage = t("narration.button.usage.hovered", &[]);
                if *several {
                    out.add_pieces(Part::Usage, vec![usage, t("narration.recipe.usage.more", &[])]);
                } else {
                    out.add(Part::Usage, usage);
                }
            }
            Hovered::Search => self.narrate_search(out),
            Hovered::Filter => {
                let filter = self.settings[self.book].1;
                // Named by its value alone, which is that of its tooltip.
                let value = |filter| t("options.generic_value", &[String::new(), t(self.filter_key(filter), &[])]);
                out.tr(Part::Title, "gui.narrate.button", &[value(filter)]);
                out.tr(Part::Usage, "narration.cycle_button.usage.hovered", &[value(!filter)]);
                out.add(Part::Hint, t(self.filter_key(filter), &[]));
            }
            Hovered::Tab => unnamed_button(false, out),
        }
    }

    fn narrate_search(&self, out: &mut Reader<'_>) {
        let name = tr(out.lang, "itemGroup.search", &[]);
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

/// A button drawn by an image, which has no name in the game either.
fn unnamed_button(focused: bool, out: &mut Reader<'_>) {
    out.tr(Part::Title, "gui.narrate.button", &[String::new()]);
    let by = if focused { "narration.button.usage.focused" } else { "narration.button.usage.hovered" };
    out.tr(Part::Usage, by, &[]);
}
