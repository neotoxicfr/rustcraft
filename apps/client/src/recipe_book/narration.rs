//! What the narrator reads of the recipe book and of its button (`docs/specs/narrator.md` § 7).

use super::{FILTER, ItemStack, Kind, MouseAt, NEXT, PREVIOUS, RECIPES, RecipeBook, SEARCH, TABS, TOGGLE, VARIANTS};
use crate::gui::Gui;
use crate::narrator::{Part, Priority, Reader};
use crate::slot_focus::{AFTER_RESULT_TAB, BOOK_TAB, Target};
use crate::slot_narration::{self, Around, Group};
use crate::widgets::{Extra, tr};

/// Component of the book under the mouse, or with the focus, at the last draw.
#[derive(Default, Debug, Clone, PartialEq)]
pub(super) enum Hovered {
    #[default]
    Nothing,
    /// The recipe button: its place on the page, what it shows, and whether it stands for several recipes.
    Recipe(usize, ItemStack, bool),
    /// The recipe of the variants menu: its place and its result.
    Variant(usize, ItemStack),
    Search,
    Filter,
    Tab(usize),
    /// Page arrow, by the end of its translation key.
    Arrow(&'static str),
}

/// First number of the element of the screen that holds the button `b`.
fn element_of(b: u32) -> u32 {
    match b {
        TABS..RECIPES => TABS,
        RECIPES..VARIANTS => RECIPES,
        VARIANTS.. => VARIANTS,
        _ => b,
    }
}

impl RecipeBook {
    /// The elements of the screen, whose image is at the abscissa `x`: those of the book, its button and
    /// the groups of `slots`.
    pub(crate) fn narrate(
        &self,
        gui: &Gui,
        kind: Kind,
        x: i32,
        around: &Around<'_>,
        slots: Vec<Group>,
        out: &mut Reader<'_>,
    ) {
        const SLOTS: u32 = 1000;
        let Around { focus, mouse, .. } = *around;
        let focused = match focus {
            Some(Target::Button(b)) => Some(element_of(b)),
            _ => None,
        };
        let over = |(bx, by)| MouseAt::of(mouse).over(bx, by, 20, 18);
        let hovered = match self.hovered {
            _ if Self::button_pos(gui, kind, x).is_some_and(over) => Some(TOGGLE),
            Hovered::Nothing => None,
            Hovered::Recipe(..) => Some(RECIPES),
            Hovered::Variant(..) => Some(VARIANTS),
            Hovered::Search => Some(SEARCH),
            Hovered::Filter => Some(FILTER),
            Hovered::Tab(_) => Some(TABS),
            Hovered::Arrow(key) => Some(if key == "next_page" { NEXT } else { PREVIOUS }),
        };
        let element = |id: u32| match id {
            _ if focused == Some(id) => (id, Priority::Focused),
            _ if hovered == Some(id) => (id, Priority::Hovered),
            _ => (id, Priority::None),
        };
        let variants = self.overlay.is_some();
        let book = [
            (TABS, true),
            (SEARCH, true),
            (FILTER, true),
            (VARIANTS, variants),
            (RECIPES, !variants),
            (PREVIOUS, self.page > 0),
            (NEXT, self.page + 1 < self.drawn.pages),
        ];
        let book = book.into_iter().filter(|e| self.visible && e.1);
        let toggle_tab = if kind == Kind::Player { AFTER_RESULT_TAB } else { BOOK_TAB };
        let mut elements: Vec<_> = book.map(|(id, _)| (BOOK_TAB, element(id))).collect();
        elements.push((toggle_tab, element(TOGGLE)));
        elements.extend(slots.iter().zip(SLOTS..).map(|(g, id)| (g.tab, (id, g.priority))));
        elements.sort_by_key(|e| e.0);
        let items: Vec<_> = elements.iter().map(|&(_, (id, p))| (u64::from(id), p)).collect();
        let Some(k) = out.choose(&items, None) else { return out.screen_usage() };
        let (id, priority) = elements[k].1;
        let focused = priority == Priority::Focused;
        out.screen_position(k, elements.len(), focused);
        let mut out = out.nest();
        match id {
            SLOTS.. => slots[(id - SLOTS) as usize].narrate(&mut out),
            TOGGLE => {
                let state = tr(&gui.lang, if self.visible { OPEN[0] } else { OPEN[1] }, &[]);
                let name = tr(&gui.lang, "narrator.button.recipe_book", &[]);
                let name = tr(&gui.lang, "gui.narrate.button", &[name]);
                out.add_pieces(Part::Title, vec![name, state]);
                let does = if self.visible { "close" } else { "open" };
                out.tr(Part::Usage, &format!("narration.button.usage.{}.{does}", by(focused)), &[]);
            }
            TABS => {
                let place = |t: usize| self.drawn_tabs.iter().position(|&d| d == t);
                let hovered = if let Hovered::Tab(t) = self.hovered { place(t) } else { None };
                let names = self.drawn_tabs.iter().map(|&t| tr(&gui.lang, &super::tab_name(self.book, t), &[])).collect();
                let shown = place(self.tab).unwrap_or_default();
                Extra::Tabs { bar: None, names, shown, hovered, focused, hint: String::new() }.narrate(&mut out);
            }
            RECIPES | VARIANTS => self.narrate_recipe(gui, around, id, focused, &mut out),
            _ => self.narrate_component(gui, id, focused, &mut out),
        }
    }

    /// The recipes of the page, or those of the variants menu: a grid, read by one of its buttons.
    fn narrate_recipe(&self, gui: &Gui, around: &Around<'_>, id: u32, group: bool, out: &mut Reader<'_>) {
        let t = |key: &str| tr(&gui.lang, key, &[]);
        let (count, columns) = match &self.overlay {
            Some(o) => (o.recipes.len(), o.cols as usize),
            None => (self.drawn.page_items.len(), 5),
        };
        let one = match &self.hovered {
            Hovered::Recipe(k, stack, several) if id == RECIPES => Some((*k, stack, *several)),
            Hovered::Variant(k, stack) if id == VARIANTS => Some((*k, stack, false)),
            _ => None,
        };
        if let Some((k, stack, several)) = one {
            let focused = around.focus == Some(Target::Button(id + k as u32));
            let mut out = out.nest();
            out.tr(Part::Title, "narration.recipe", &[(around.name_of)(stack)]);
            let mut usage = vec![t(&format!("narration.button.usage.{}", by(focused)))];
            if several {
                usage.push(t(if focused { "narration.recipe.usage.more.keyboard" } else { "narration.recipe.usage.more" }));
            }
            out.add_pieces(Part::Usage, usage);
            // The variants have no tooltip.
            if let Some(hint) = slot_narration::hint(Some(stack), around).filter(|_| id == RECIPES) {
                out.add(Part::Hint, hint);
            }
        }
        if let Some((k, ..)) = one.filter(|_| count > 1) {
            out.add(Part::Position, slot_narration::in_grid(&gui.lang, k, count, columns));
        }
        if group {
            let mut usage = Vec::new();
            if count > 1 {
                usage.push(slot_narration::go_to_another(&gui.lang, "recipe", "any"));
            }
            if id == VARIANTS {
                usage.push(t("narration.recipe.usage.close"));
            }
            if !usage.is_empty() {
                out.add_pieces(Part::Usage, usage);
            }
        }
    }

    fn narrate_component(&self, gui: &Gui, id: u32, focused: bool, out: &mut Reader<'_>) {
        let t = |key: &str, args: &[String]| tr(&gui.lang, key, args);
        match id {
            SEARCH => {
                let name = t("gui.recipebook.search_box", &[]);
                out.tr(Part::Title, "gui.narrate.editBox", &[name, self.search.value()]);
            }
            FILTER => {
                let filter = self.settings[self.book].1;
                let name = || t("gui.recipebook.filter", &[]);
                let value = |filter| t("options.generic_value", &[name(), t(self.filter_key(filter), &[])]);
                out.tr(Part::Title, "gui.narrate.button", &[value(filter)]);
                out.tr(Part::Usage, &format!("narration.cycle_button.usage.{}", by(focused)), &[value(!filter)]);
                out.add(Part::Hint, t(self.filter_key(filter), &[]));
            }
            _ => {
                let key = if id == NEXT { "gui.recipebook.next_page" } else { "gui.recipebook.previous_page" };
                let name = t("gui.narrate.button", &[t(key, &[])]);
                let pages = [self.page + 1, self.drawn.pages].map(|n| n.to_string());
                out.add_pieces(Part::Title, vec![name, t("narration.recipe_book.current_page", &pages)]);
                out.tr(Part::Usage, &format!("narration.button.usage.{}", by(focused)), &[]);
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_ecarts_m41::{Ears, KEYBOARD, MOUSE, Stage};

    /// Each component of the book is an element of the screen, the recipes one together; the variants menu
    /// takes the place of the page.
    #[test]
    fn the_book_reads_its_components_one_by_one() {
        let Some(s) = Stage::new() else { return };
        let stack = || ItemStack { item: 1, count: 1, added: Vec::new(), removed: Vec::new() };
        let mut book = RecipeBook::new();
        (book.visible, book.tab, book.drawn_tabs) = (true, 0, vec![0, 2]);
        (book.drawn.page_items, book.drawn.pages) = (0..20, 3);
        let hear = |book: &RecipeBook, due, focus: Option<u32>| {
            Ears::new().hear(&s.gui.lang, due, |out| {
                let (name_of, tooltip_of) = (&|_: &_| "Stone".to_owned(), &|_: &_| "tip".to_owned());
                let focus = focus.map(Target::Button);
                let around = Around { focus, mouse: None, name_of, tooltip_of, enchantments: &[], spectator: false };
                book.narrate(&s.gui, Kind::Crafting, 0, &around, Vec::new(), out);
            })
        };
        let rank = |i: &str, n: &str| s.with("narrator.position.screen", &[i, n]);
        let recipe = s.with("narration.recipe", &["Stone"]);
        let grid = |at: [&str; 4]| s.with("narrator.position.grid", &at);
        let arrows = s.with("narration.group_navigation.usage.recipe", &[&s.t("narration.group_navigation.usage.direction.any")]);

        // Tabs, search, filter, recipes, next page, then the button of the book.
        book.hovered = Hovered::Tab(2);
        let tab = s.with("gui.narrate.tab", &[&s.t("recipe_book_category.minecraft.crafting_building_blocks")]);
        let second = s.with("narrator.position.tab", &["2", "2"]);
        let heard = hear(&book, MOUSE, None);
        assert!(heard.starts_with(&tab) && heard.contains(&rank("1", "6")) && heard.contains(&second), "{heard}");

        book.hovered = Hovered::Recipe(7, stack(), true);
        let heard = hear(&book, MOUSE, None);
        assert!(heard.starts_with(&recipe) && heard.contains(&rank("4", "6")), "{heard}");
        assert!(heard.contains(&grid(["3", "5", "2", "4"])) && heard.contains("tip"), "{heard}");
        assert!(heard.contains(&s.t("narration.recipe.usage.more")) && !heard.contains(&arrows), "{heard}");
        let heard = hear(&book, KEYBOARD, Some(RECIPES + 7));
        assert!(heard.contains(&arrows) && heard.contains(&s.t("narration.recipe.usage.more.keyboard")), "{heard}");

        book.page = 1;
        book.hovered = Hovered::Arrow("next_page");
        let heard = hear(&book, MOUSE, None);
        assert!(heard.contains(&s.with("narration.recipe_book.current_page", &["2", "3"])), "{heard}");
        assert!(heard.contains(&rank("6", "7")), "{heard}");

        book.overlay = Some(super::super::Overlay { x: 0, y: 0, cols: 4, recipes: vec![(1, true); 6], opener: 7 });
        book.hovered = Hovered::Variant(5, stack());
        let heard = hear(&book, KEYBOARD, Some(VARIANTS + 5));
        assert!(heard.starts_with(&recipe) && heard.contains(&grid(["2", "4", "2", "2"])), "{heard}");
        assert!(heard.contains(&arrows) && heard.contains(&s.t("narration.recipe.usage.close")), "{heard}");
        assert!(!heard.contains("tip"), "{heard}");
    }
}
