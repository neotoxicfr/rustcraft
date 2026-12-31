//! Keyboard on the screens with slots: what has the focus, where Tab and the arrows take it, what Enter
//! and Space do there. The navigation itself is in `slot_focus`, the mouse-or-keyboard state in
//! `input_mode`; under the keyboard the screens are drawn with the middle of the focused element as
//! their mouse.

use std::time::Instant;

use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::keyboard::KeyCode;

use crate::App;
use crate::menu::Kind;
use crate::menu_special::Sp;
use crate::screens::FocusKey;
use crate::slot_focus::{self, Node, Rect, Target};
use crate::{creative_screen, input_mode, recipe_book, screens, screens_trade, screens_work};

/// Tab Ctrl+Tab (Shift: `back`) or Ctrl + digit goes to among `n` tabs, from tab `at`.
fn tab_by_key(k: KeyCode, back: bool, at: usize, n: usize) -> Option<usize> {
    use KeyCode::{Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9};
    const DIGITS: [KeyCode; 10] = [Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9];
    if k == KeyCode::Tab {
        return Some((at + if back { n - 1 } else { 1 }) % n);
    }
    let digit = DIGITS.iter().position(|&d| d == k)?;
    // The digit 0 is the tenth.
    Some(((digit + 9) % 10).min(n - 1))
}

impl App {
    /// A screen with slots takes the input: nothing is open over it.
    fn slots_steered(&self) -> bool {
        (self.screens.open || self.creative_ui.open)
            && self.chat.input.is_none()
            && self.death.is_none()
            && !self.menus.is_open()
            && self.special.overlay.is_none()
            && self.exact.dialog.is_none()
    }

    /// Everything the keyboard reaches on the open screen.
    fn focus_nodes(&self) -> Vec<Node> {
        let Some(gui) = self.renderer.as_ref().map(|r| &r.gui) else { return Vec::new() };
        if self.creative_ui.open {
            return self.creative_ui.nodes(gui, &self.data);
        }
        let (kind, slots, ..) = screens::current(&self.inventory);
        let (gx, gy, ..) = screens::origin(gui, kind, slots.len(), self.screens.book);
        let mut nodes = match (&self.inventory.container, kind) {
            (Some(c), Kind::Special(Sp::Merchant)) => screens_trade::nodes(&c.extra.trade, (gx, gy)),
            (Some(c), Kind::Special(s)) => screens_work::nodes(c, s, (gx, gy)),
            _ if recipe_book::book_type(kind).is_some() => self.recipe_book.nodes(gui, kind, gx),
            _ => Vec::new(),
        };
        // A book shown alone covers the slots.
        if self.screens.book != (true, true) {
            nodes.extend(slot_focus::slot_nodes(kind, slots.len(), (gx, gy)));
        }
        nodes
    }

    /// The text field of the screen what is typed goes to.
    fn typed_field(&self) -> Option<u32> {
        if self.creative_ui.open {
            self.creative_ui.typing(&self.data).then_some(creative_screen::SEARCH)
        } else if self.recipe_book.visible && self.recipe_book.focused {
            Some(recipe_book::SEARCH)
        } else {
            screens_work::names_an_item(&self.inventory).then_some(screens_work::ANVIL_FIELD)
        }
    }

    /// Element of the open screen that has the focus.
    pub(crate) fn focus(&self) -> Option<Target> {
        self.typed_field().map(Target::Button).or(self.screens.focus)
    }

    fn focused_rect(&self) -> Option<Rect> {
        slot_focus::rect_of(&self.focus_nodes(), self.focus()?)
    }

    /// Start of a frame: the mouse the screens are drawn with (`input_mode::frame`).
    pub(crate) fn screen_mouse(&self) -> Option<(f32, f32)> {
        let steered = self.slots_steered() && input_mode::keyboard();
        if steered {
            crate::widgets::request_cursor(crate::widgets::Cursor::Hidden);
        }
        input_mode::frame(self.gui_mouse(), steered.then(|| self.focused_rect()))
    }

    /// Where the keys of the open screen act: under the mouse, or on the focused element.
    pub(crate) fn acting_mouse(&self) -> Option<(f32, f32)> {
        if self.slots_steered() && input_mode::keyboard() {
            return self.focused_rect().map(input_mode::middle);
        }
        self.gui_mouse()
    }

    /// Input of a screen with slots, before the screen gets it: true if it goes no further.
    pub(crate) fn focus_event(&mut self, event: &WindowEvent) -> bool {
        if !self.slots_steered() {
            return false;
        }
        match event {
            WindowEvent::MouseInput { state, button, .. } => {
                input_mode::mouse();
                if *state == ElementState::Pressed
                    && *button == MouseButton::Left
                    && let Some(m) = self.gui_mouse()
                    && let Some(target) = slot_focus::at(&self.focus_nodes(), m)
                {
                    // The fields and their neighbours see to the text cursor themselves.
                    if matches!(target, Target::Slot(_)) {
                        self.leave_fields();
                    }
                    self.screens.focus = Some(target);
                }
                false
            }
            WindowEvent::MouseWheel { .. } => {
                input_mode::mouse();
                false
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((position.x, position.y));
                if let Some(m) = self.gui_mouse() {
                    input_mode::moved(m);
                }
                input_mode::keyboard()
            }
            WindowEvent::KeyboardInput { event, .. } => self.focus_key(event),
            _ => false,
        }
    }

    fn focus_key(&mut self, event: &KeyEvent) -> bool {
        let Some(k) = crate::widgets::edit_key(event, self.mods) else { return false };
        let selects = crate::widgets::selection_key(k);
        if event.state == ElementState::Released {
            if selects {
                input_mode::key(k, false, self.typed_field().is_some(), self.gui_mouse());
                self.slot_key_up();
            }
            return false;
        }
        let typing = self.typed_field().is_some();
        // The keys of the game are for the screen while no field takes them.
        let game = crate::widgets::physical_key(event).filter(|_| !typing);
        let repeats = game.is_some_and(|p| self.binds.is(crate::keys::REPEAT_RECIPE, crate::keys::Input::Key(p)));
        if repeats && self.trade_repeat() {
            return true;
        }
        let game = game.filter(|_| !event.repeat);
        input_mode::key(k, event.repeat, typing, self.gui_mouse());
        let (shift, ctrl) = (self.mods.shift_key(), self.mods.control_key());
        let key = FocusKey { code: k, repeat: event.repeat, shift, ctrl, alt: self.mods.alt_key() };
        if ctrl && self.switch_tab(k, shift) {
            return true;
        }
        let arrow = match k {
            // Along the text of a field.
            KeyCode::ArrowLeft | KeyCode::ArrowRight if typing => None,
            KeyCode::ArrowLeft => Some((-1, 0)),
            KeyCode::ArrowRight => Some((1, 0)),
            KeyCode::ArrowUp => Some((0, -1)),
            KeyCode::ArrowDown => Some((0, 1)),
            _ => None,
        };
        if arrow.is_some() || k == KeyCode::Tab {
            if !self.scroll_under_focus(arrow) {
                self.move_focus(arrow, shift);
                self.slot_key_of_game(key, game);
            }
            return true;
        }
        if typing {
            return false;
        }
        if selects
            && input_mode::keyboard()
            && let Some(focus) = self.focus()
        {
            match focus {
                Target::Button(b) => {
                    self.activate_focused(b, ctrl);
                    if game.is_some_and(|p| self.screen_key_actions(p).close) {
                        self.close_screen();
                    }
                }
                Target::Slot(_) => self.slot_key_of_game(key, game),
            }
            return true;
        }
        self.slot_key(key);
        false
    }

    /// Up and Down inside the creative grid scroll it first.
    fn scroll_under_focus(&mut self, arrow: Option<(i32, i32)>) -> bool {
        match (arrow, self.focus()) {
            (Some((0, down)), Some(Target::Slot(s))) if self.creative_ui.open => {
                self.creative_ui.scroll_row(&self.data, creative_screen::hit_of(s), down > 0)
            }
            _ => false,
        }
    }

    /// Tab (`arrow` absent, Shift: `back`) or an arrow.
    fn move_focus(&mut self, arrow: Option<(i32, i32)>, back: bool) {
        let Some(screen) = self.renderer.as_ref().map(|r| (r.gui.width as i32, r.gui.height as i32)) else { return };
        let focus = self.focus();
        // The variants menu of the book holds the arrows; Tab leaves and closes it.
        let menu = if self.creative_ui.open { None } else { self.recipe_book.variants_node() };
        let next = match (arrow, menu) {
            (None, _) => slot_focus::tab(&self.focus_nodes(), focus, back),
            (Some(d), Some(menu)) => slot_focus::arrow(&[menu], focus, screen, d),
            (Some(d), None) => slot_focus::arrow(&self.focus_nodes(), focus, screen, d),
        };
        if arrow.is_none() && self.recipe_book.variants_open() {
            self.recipe_book.hide_variants();
        }
        if let Some(next) = next {
            self.give_focus(next, arrow.is_none());
        }
    }

    fn leave_fields(&mut self) {
        self.creative_ui.editing = false;
        self.recipe_book.focused = false;
        if let Some(c) = &mut self.inventory.container {
            c.extra.work.typing = false;
        }
    }

    /// The keyboard goes to `target`: a tab is chosen at once, a row of a list is scrolled to, a text
    /// field reached by Tab (`edits`) takes the keys.
    fn give_focus(&mut self, target: Target, edits: bool) {
        self.leave_fields();
        self.screens.focus = Some(target);
        let Target::Button(b) = target else { return };
        if self.creative_ui.open {
            match b.checked_sub(creative_screen::TABS) {
                Some(tab) => self.creative_select(tab as usize),
                None => self.creative_ui.editing = edits,
            }
            return;
        }
        match screens::current(&self.inventory).0 {
            Kind::Special(Sp::Merchant) => self.trade_reveal(b as usize),
            Kind::Special(Sp::Anvil) => self.name_field_takes_keys(edits),
            Kind::Special(s) => self.work_reveal(s, b as usize),
            _ if b == recipe_book::SEARCH => self.recipe_book.focused = edits,
            _ if (recipe_book::TABS..recipe_book::RECIPES).contains(&b) => self.press_in_book(0),
            _ => {}
        }
    }

    fn name_field_takes_keys(&mut self, takes: bool) {
        if let Some(c) = &mut self.inventory.container {
            c.extra.work.typing = takes;
        }
    }

    /// Enter or Space on button `b`; Ctrl on a recipe opens its variants.
    fn activate_focused(&mut self, b: u32, ctrl: bool) {
        if self.creative_ui.open {
            self.creative_ui.editing |= b == creative_screen::SEARCH;
            return;
        }
        match screens::current(&self.inventory).0 {
            Kind::Special(Sp::Merchant) => self.trade_activate(b as usize),
            Kind::Special(Sp::Anvil) => self.name_field_takes_keys(true),
            Kind::Special(s) => self.work_activate(s, b as usize),
            _ => match b {
                recipe_book::TOGGLE => self.book_toggle(),
                recipe_book::SEARCH => self.recipe_book.focused = true,
                recipe_book::RECIPES..recipe_book::VARIANTS => self.press_in_book(u8::from(ctrl)),
                // Already chosen when the keyboard reached it.
                recipe_book::TABS..recipe_book::RECIPES => {}
                _ => self.press_in_book(0),
            },
        }
    }

    /// Press of button `button` on the focused element of the book.
    fn press_in_book(&mut self, button: u8) {
        if let Some(m) = self.focused_rect().map(input_mode::middle) {
            self.book_press(m, button);
        }
    }

    /// Ctrl+Tab and Ctrl + digit, on a row of tabs only.
    fn switch_tab(&mut self, k: KeyCode, back: bool) -> bool {
        let Some(focus) = self.focus() else { return false };
        let Some(tabs) = slot_focus::tabs_around(&self.focus_nodes(), focus) else { return false };
        let at = tabs.iter().position(|&t| t == focus).unwrap_or(0);
        let Some(to) = tab_by_key(k, back, at, tabs.len()) else { return false };
        self.give_focus(tabs[to], false);
        true
    }

    /// [`App::slot_key`] of a key that steers the screens and that the player may have given to an
    /// action of the game (`game`): it closes the screen, or swaps, before it acts on the slot; it
    /// drops or copies after.
    fn slot_key_of_game(&mut self, k: FocusKey, game: Option<KeyCode>) {
        let keys = game.map(|p| self.screen_key_actions(p)).unwrap_or_default();
        if keys.close {
            return self.close_screen();
        }
        let [swap, other] = keys.steps();
        self.screen_key_step(&swap);
        self.slot_key(k);
        self.screen_key_step(&other);
    }

    /// One step of a key of the game (`ScreenKeys::steps`) where the keys act.
    pub(crate) fn screen_key_step(&mut self, keys: &crate::keys::ScreenKeys) {
        let Some(m) = self.acting_mouse() else { return };
        if self.creative_ui.open {
            return self.creative_key_step(m, keys);
        }
        let click = self.renderer.as_ref().and_then(|r| self.screens.key(&r.gui, &self.inventory, m, keys));
        if let Some(c) = click {
            self.screen_clicks(vec![c]);
        }
    }

    /// Key pressed, for the slot that has the focus once the key has moved it.
    fn slot_key(&mut self, k: FocusKey) {
        let slot = self.screens.focused_slot().filter(|_| self.typed_field().is_none());
        if self.creative_ui.open {
            if let (Some(s), Some(m)) = (slot, self.focused_rect().map(input_mode::middle)) {
                self.creative_focus_press(k, s, m);
            }
            return;
        }
        let rules = screens::ItemRules {
            infos: &self.data.items,
            names: &self.item_names,
            ids: &self.component_ids,
            data: &self.data,
        };
        let creative = self.env.game_mode == 1;
        let clicks = self.screens.focus_press(&self.inventory, k, slot, creative, &rules, Instant::now());
        self.screen_clicks(clicks);
    }

    fn slot_key_up(&mut self) {
        let slot = self.screens.focused_slot().filter(|_| self.typed_field().is_none());
        if self.creative_ui.open {
            // On no slot, the end of a drag all the same.
            let m = slot.and_then(|_| self.focused_rect()).map(input_mode::middle);
            return self.creative_focus_release(m);
        }
        let (shift, ctrl) = (self.mods.shift_key(), self.mods.control_key());
        let clicks = self.screens.focus_release(&self.inventory, slot, shift, ctrl);
        self.screen_clicks(clicks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ctrl+Tab goes round the tabs both ways; Ctrl + digit goes to a tab by its rank, a digit past
    /// the last one to the last, 0 included.
    #[test]
    fn tabs_change_by_the_keyboard() {
        let to = |k, back| tab_by_key(k, back, 3, 4);
        assert_eq!((to(KeyCode::Tab, false), to(KeyCode::Tab, true)), (Some(0), Some(2)));
        assert_eq!(tab_by_key(KeyCode::Tab, true, 0, 4), Some(3));
        assert_eq!([KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit9].map(|k| to(k, false)), [
            Some(3),
            Some(0),
            Some(1),
            Some(3)
        ]);
        assert_eq!(to(KeyCode::KeyA, false), None);
    }
}
