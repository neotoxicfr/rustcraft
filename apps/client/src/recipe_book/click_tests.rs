//! Clicks and keys of the recipe book (`creative-inventory.md` § 11): what takes a press and in which
//! order, where the focus and the page go.

use super::*;
use winit::keyboard::{KeyCode, ModifiersState};

/// Corner of the book.
const BX: i32 = 200;
const BY: i32 = 100;

/// A visible book of the inventory with one collection of two recipes (1 and 2) and its link.
struct Open {
    book: RecipeBook,
    view: PageView,
    layout: Layout,
    session: rc_client::Session,
    peer: rc_client::memory::Peer,
}

fn entry(id: i32, result: SlotDisplay) -> RecipeEntry {
    let display =
        RecipeDisplay::Shapeless { ingredients: vec![SlotDisplay::Empty], result, station: SlotDisplay::Empty };
    RecipeEntry { id, display, group: None, category: 0, requirements: None }
}

impl Open {
    fn new() -> Open {
        let data = std::sync::Arc::new(rc_testdata::version_data().expect("version data missing (extraction)"));
        let (session, peer) = rc_client::memory::session(data, 1).expect("in-memory link");
        let mut book = RecipeBook::new();
        book.settings[0] = (true, false);
        book.on_screen(Kind::Player);
        for id in [1, 2] {
            book.known_recipes.insert(id, (entry(id, SlotDisplay::Item(1)), id as u64));
        }
        book.collections = vec![Collection { category: 0, recipes: vec![1, 2] }];
        let key = PageViewKey {
            book_generation: 0,
            craftable_version: 0,
            book: 0,
            tab: 0,
            filter: false,
            kind: Kind::Player,
            search_index: None,
        };
        // 45 collections listed: 3 pages.
        let view = PageView { key, search: Vec::new(), listed: vec![0; 45], tabs: vec![0, 2], shown: Vec::new() };
        let layout = Layout { bx: BX, by: BY, page_items: 0..20, pages: 3 };
        Open { book, view, layout, session, peer }
    }

    /// Press at `(x, y)` from the corner of the book.
    fn press(&mut self, x: i32, y: i32, button: u8) -> bool {
        let at = MouseAt { x: BX + x, y: BY + y };
        let link = &self.session.link;
        self.book.press_book(&self.view, &self.layout, Kind::Player, 0, at, button, false, false, link)
    }

    fn key(&mut self, k: KeyCode, text: Option<&str>) -> bool {
        self.book.key(k, ModifiersState::empty(), text, (false, false), false, 0, false, &self.session.link)
    }

    /// The keys of the chat, or of the last recipe.
    fn action(&mut self, chat: bool, spectator: bool) -> bool {
        let k = KeyCode::KeyT;
        self.book.key(k, ModifiersState::empty(), None, (chat, !chat), false, 0, spectator, &self.session.link)
    }

    fn packets(&self) -> usize {
        self.peer.packets.try_iter().count()
    }
}

/// First recipe button, next page arrow, filter, field, magnifier, empty corner of the page.
const BUTTON: (i32, i32) = (20, 40);
const NEXT: (i32, i32) = (95, 140);
const FILTER: (i32, i32) = (115, 15);
const FIELD: (i32, i32) = (60, 18);
const MAGNIFIER: (i32, i32) = (10, 18);
const NOTHING: (i32, i32) = (5, 160);

/// Typing in the search stays on the page shown while it exists, then goes back to the first one,
/// never to the last.
#[test]
fn typing_keeps_the_page() {
    let mut o = Open::new();
    (o.book.page, o.book.focused) = (2, true);
    assert!(o.key(KeyCode::KeyA, Some("a")));
    assert_eq!((o.book.page, o.book.search.value().as_str()), (2, "a"));
    assert_eq!((o.book.page_of(3), o.book.page_of(2), o.book.page_of(1)), (2, 0, 0));
}

/// What takes the press takes the focus of the search, which a press on nothing leaves alone; only the
/// left button gives it.
#[test]
fn what_is_pressed_takes_the_search_focus() {
    let mut o = Open::new();
    for ((x, y), button, focused) in [
        (FIELD, 1, false),
        (FIELD, 0, true),
        (NOTHING, 0, true),
        (BUTTON, 0, false),
        (MAGNIFIER, 2, false),
        (MAGNIFIER, 0, true),
        (BUTTON, 1, false),
        (FIELD, 0, true),
        (NEXT, 0, false),
        (FIELD, 0, true),
        (FILTER, 0, false),
    ] {
        o.book.overlay = None;
        o.press(x, y, button);
        assert_eq!(o.book.focused, focused, "({x}, {y}) button {button}");
    }
    assert_eq!(o.book.page, 1, "arrow used once");
}

/// Variants menu open: it takes every press, of any button, wherever the mouse is; only a left click
/// on a variant places it, and the menu stays.
#[test]
fn the_variants_menu_takes_every_click() {
    let mut o = Open::new();
    let open = |o: &mut Open| {
        o.book.overlay = None;
        assert!(o.press(BUTTON.0, BUTTON.1, 1));
        o.book.overlay.as_ref().map(|v| (v.x - BX + 10, v.y - BY + 10)).expect("menu open")
    };
    let first = open(&mut o);
    assert!(o.press(first.0, first.1, 0));
    assert!(o.book.overlay.is_some(), "the menu stays after a placement");
    assert_eq!(o.packets(), 1, "recipe placed");
    for ((x, y), button) in [(first, 1), (first, 2), ((500, 20), 0), (FILTER, 0), ((-25, 10), 0)] {
        open(&mut o);
        assert!(o.press(x, y, button), "taken: ({x}, {y}) button {button}");
        assert!(o.book.overlay.is_none(), "closed");
    }
    assert_eq!(o.packets(), 0, "nothing under the menu was pressed");
}

/// Two presses on the same recipe that cannot be crafted: the second one is refused, but its button
/// keeps the press, with its sound.
#[test]
fn a_refused_placement_keeps_the_press() {
    let mut o = Open::new();
    assert!(o.press(BUTTON.0, BUTTON.1, 0));
    assert!(o.press(BUTTON.0, BUTTON.1, 0));
    assert_eq!((o.packets(), o.book.clicks), (1, 2));
}

/// The right button does nothing on a recipe alone, not even a sound; on several it opens the menu,
/// whose first recipe takes the focus and gives it back to the button.
#[test]
fn the_variants_menu_needs_several_recipes() {
    let mut o = Open::new();
    assert!(o.press(BUTTON.0 + 25, BUTTON.1, 1));
    assert_eq!((o.book.focus_to.take(), o.book.clicks), (Some(Target::Button(VARIANTS)), 1));
    assert!(o.key(KeyCode::Escape, None), "Escape closes the menu first");
    assert_eq!(o.book.focus_to, Some(Target::Button(RECIPES + 1)));
    assert!(o.book.overlay.is_none() && o.book.visible);
    o.book.collections[0].recipes.truncate(1);
    assert!(!o.press(BUTTON.0, BUTTON.1, 1));
    assert_eq!((o.book.overlay.is_none(), o.book.clicks), (true, 1));
}

/// The repeat key places the last recipe clicked, with a sound, unless the search is being typed in; it
/// does nothing before a first recipe, nor for a spectator.
#[test]
fn the_repeat_key_places_the_last_recipe() {
    let mut o = Open::new();
    assert!(!o.action(false, false), "nothing placed yet");
    o.press(BUTTON.0, BUTTON.1, 0);
    (o.book.last_placed, o.book.clicks) = (None, 0);
    assert_eq!(o.packets(), 1);
    assert!(!o.action(false, true), "spectator");
    assert!(o.action(false, false));
    assert_eq!((o.packets(), o.book.clicks), (1, 1));
    o.book.focused = true;
    assert!(o.action(false, false), "taken by the search");
    assert_eq!(o.packets(), 0);
}

/// The chat key gives the focus to the search, except under the variants menu.
#[test]
fn the_chat_key_goes_to_the_search() {
    let mut o = Open::new();
    assert!(o.press(BUTTON.0, BUTTON.1, 1));
    assert!(!o.action(true, false));
    assert!(!o.book.focused);
    o.book.overlay = None;
    assert!(o.action(true, false));
    assert!(o.book.focused);
}

/// Tab visits the book in its order: tabs by the chosen one, search, filter, first recipe of the page,
/// arrows, then the button of the book.
#[test]
fn tab_goes_through_the_book() {
    use crate::slot_focus::tab;
    let mut o = Open::new();
    (o.book.drawn, o.book.drawn_tabs, o.book.tab, o.book.page) = (o.layout.clone(), vec![0, 2], 2, 1);
    let nodes = [o.book.book_node()];
    let mut focus = None;
    let mut reached = Vec::new();
    for _ in 0..7 {
        focus = tab(&nodes, focus, false);
        reached.push(focus);
    }
    let expected = [TABS + 2, SEARCH, super::FILTER, RECIPES, PREVIOUS, super::NEXT, TABS + 2];
    assert_eq!(reached, expected.map(|b| Some(Target::Button(b))));
}

/// The chosen tab is drawn 2 px to the left but clicked in place; another tab starts at its first
/// page. The strip around the tabs belongs to nobody.
#[test]
fn tabs_are_clicked_where_they_stand() {
    let mut o = Open::new();
    o.book.page = 1;
    assert!(!o.press(-31, 10, 0), "drawing of the chosen tab only");
    assert!(o.press(-30, 10, 0));
    assert_eq!((o.book.tab, o.book.page, o.book.clicks), (0, 1, 0), "already chosen: no sound");
    assert!(!o.press(-20, 10, 1), "right click");
    assert!(!o.press(-20, 90, 0), "under the tabs");
    assert!(o.press(-20, 35, 0));
    assert_eq!((o.book.tab, o.book.page, o.book.clicks), (2, 0, 1));
    (o.book.drawn, o.book.drawn_tabs) = (o.layout.clone(), vec![0, 2]);
    let over = |o: &Open, x: i32, y: i32| o.book.over_tabs(((BX + x) as f32, (BY + y) as f32));
    assert!(over(&o, -30, 3) && over(&o, 4, 56));
    assert!(!over(&o, -31, 30) && !over(&o, -20, 57));
    o.book.visible = false;
    assert!(!over(&o, -30, 30), "no book");
}

/// Item held, book open, click on the book button: the inventory closes the book, moves away from under
/// the mouse, and must not take the release for a click outside it, which would throw the stack. The
/// crafting table does send its click, on the background where the button comes up.
#[test]
fn the_inventory_ignores_the_release_after_the_book_button() {
    use crate::screens::{Click, Screens};
    let corner = (300, 90);
    for (kind, outside, expected) in [(Kind::Player, true, None), (Kind::Crafting, false, Some(-1))] {
        let mut o = Open::new();
        o.book.on_screen(kind);
        let mut inv = PlayerInventory::default();
        if kind != Kind::Player {
            inv.open(1, kind, None);
        }
        inv.carried = Some(ItemStack { item: 1, count: 64, added: Vec::new(), removed: Vec::new() });
        let mut screens = Screens::default();
        // What `book_mouse` does, then the slots if the book leaves them the release.
        let mut release = |o: &mut Open, button: u8, outside: bool| -> Vec<Click> {
            if o.book.release() {
                return Vec::new();
            }
            let button = crate::screens::ScreenButton { index: button, picks: false, swaps: &[] };
            screens.release_at(&inv, button, None, outside, false)
        };
        let at = MouseAt { x: corner.0 + 5, y: corner.1 + 5 };
        assert!(o.book.press_book_button(kind, corner, at, 0, &o.session.link));
        assert!(!o.book.visible);
        let slots = |clicks: Vec<Click>| clicks.first().map(|c| c.slot);
        assert_eq!(slots(release(&mut o, 0, outside)), expected, "{kind:?}");
        assert_eq!(slots(release(&mut o, 0, true)), Some(-999), "one release only");

        // From the keyboard too, whatever the mouse button that comes up next.
        o.book.press_button(kind, &o.session.link);
        assert_eq!(slots(release(&mut o, 1, outside)), expected, "{kind:?}, keyboard");

        // Another screen does not inherit it.
        o.book.press_book_button(kind, corner, at, 0, &o.session.link);
        o.book.on_screen(kind);
        assert_eq!(slots(release(&mut o, 0, true)), Some(-999), "{kind:?}, new screen");
    }
}

/// Hint of the search: grey and italic, the colours of the menus' search fields.
#[test]
fn the_search_hint_is_grey_and_italic() {
    let mut line = crate::widgets::chars("Search...");
    grey_italic(&mut line);
    let expected = crate::widgets::chars("§7§oSearch...");
    assert_eq!(
        line.iter().map(|c| &c.style).collect::<Vec<_>>(),
        expected.iter().map(|c| &c.style).collect::<Vec<_>>()
    );
}

/// The recipe search does not depend on the tick rate of the world either: a potion of 45 seconds
/// answers to "0:45" at 10 ticks per second.
#[test]
fn recipe_index_ignores_the_tick_rate_of_the_world() {
    use crate::tooltips::test_fixture::{TooltipWorld, world_inputs_lock};
    let _one_at_a_time = world_inputs_lock();
    let world = TooltipWorld::new();
    let received = Received::default();
    let ctx = Ctx { data: &world.data, rec: &received, item_names: &world.item_names };
    let mut book = RecipeBook::new();
    book.known_recipes.insert(3, (entry(3, SlotDisplay::Stack(world.regeneration_potion())), 3));
    crate::tooltips::set_context(true, false, 10.0);
    book.ensure_index(&ctx, &world.english, &world.items(), &[]);
    crate::tooltips::set_context(false, false, 20.0);
    let lines = book.index.as_ref().expect("index").1[&3].join(" ");
    assert!(lines.contains("0:45"), "{lines}");
}

/// A left click in the search field places its cursor, the magnifier only gives the focus; with the focus and the button held, the selection follows the mouse.
#[test]
fn the_search_field_follows_the_mouse() {
    let mut o = Open::new();
    o.book.search.set_value("abcdef");
    o.book.search.drawn_as(0, 4, vec![6.0, 12.0, 18.0, 24.0, 30.0, 36.0]);
    assert!(o.press(10, 18, 0));
    assert_eq!((o.book.focused, o.book.search.selection()), (true, (6, 6)));
    assert!(o.press(25 + 6, 18, 0));
    assert_eq!(o.book.search.selection(), (0, 0), "first pixels of the field");
    assert!(o.press(25 + 4 + 13, 18, 0));
    assert_eq!(o.book.search.selection(), (2, 2));
    let at = MouseAt { x: BX + 25 + 4 + 25, y: BY + 90 };
    assert!(!o.book.motion_from(BX, at), "button up");
    o.book.held = true;
    assert!(o.book.motion_from(BX, at));
    assert_eq!(o.book.search.selection(), (2, 4));
    o.book.release();
    assert!(!o.book.motion_from(BX, at));
    o.book.quick = true;
    assert!(o.press(25 + 4 + 13, 18, 0));
    assert_eq!(o.book.search.selection(), (0, 6), "double click: the word");
}
