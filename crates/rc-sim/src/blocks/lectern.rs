//! Integrated-server lectern: book placed (tag `lectern_books`), reading screen
//! (menu `lectern`, one slot and one datum: the page), pages turned (2-tick pulse
//! downward, event 1043), book taken back, comparator output according to the page, book
//! dropped when the block disappears.
//!
//! Block entity data (the game's keys): `Book` (the stack) and `Page`.

use rc_data::PropKey;
use rc_proto::nbt::Nbt;

use super::use_block::ItemOn;
use super::{Dir, Kind, P, below};
use crate::menus::{Kind as MenuKind, Menu, Role, SlotDef, Src};
use crate::mobs::brains::InteractSwing;
use crate::mobs::mob::Ent;
use crate::player::Stack;
use crate::server::Server;

/// Network type of the lectern menu (registry `menu`).
pub(crate) const MENU_TYPE: i32 = 17;

/// The two contents that make a stack readable, in the order the game looks for them.
const CONTENTS: [&str; 2] = ["minecraft:written_book_content", "minecraft:writable_book_content"];

/// Number of pages of the book (written content, otherwise editable content).
fn page_count(book: &Stack) -> i32 {
    let content = CONTENTS.iter().find_map(|key| crate::items::effective_component(book, key));
    content.map_or(0, |c| crate::nbtio::list(c.get("pages")).len() as i32)
}

/// `page` brought back among the pages of `book`: at least 0, then at most pages − 1 (−1 for a
/// book without pages, as in the game).
fn clamped_page(page: i32, book: Option<&Stack>) -> i32 {
    page.max(0).min(book.map_or(0, page_count) - 1)
}

/// Readable book: one of the two contents, on the stack or by default (a book and quill never
/// written in carries nothing, its item has an empty content). The stack is looked at first
/// without a copy: an open screen asks every tick.
fn readable(book: &Stack) -> bool {
    CONTENTS.iter().any(|key| crate::items::component(book, key).is_some())
        || CONTENTS.iter().any(|key| crate::items::effective_component(book, key).is_some())
}

impl Server {
    /// Source a written book placed on the lectern at `p` is resolved with: the lectern itself
    /// (named "Lectern", at the block's centre, game master level, no entity), never the player
    /// who placed it, as in the game.
    fn lectern_source(&self, p: P) -> crate::commands::src::Src {
        let mut src = self.server_source();
        src.pos = [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.5];
        src.rot = [0.0, 0.0];
        src.dim = self.dim.name.clone();
        src.level = 2;
        src.name = "Lectern".into();
        src.display = rc_text::Component::text("Lectern");
        src
    }

    fn lectern_book(&self, p: P) -> Option<Stack> {
        self.be_get(p).and_then(|b| b.get("Book")).and_then(Stack::from_nbt)
    }

    /// Book placed on an empty lectern; empty hand → nothing (no empty attempt).
    pub(crate) fn lectern_use_item(&mut self, p: P, s: u32, slot: usize) -> ItemOn {
        if self.view().get_bool(s, PropKey::HasBook) {
            return ItemOn::TryEmptyHand;
        }
        let Some(held) = self.slots[slot].clone() else { return ItemOn::Pass };
        if !self.life.items.has_tag("minecraft:lectern_books", &held.id) {
            return ItemOn::TryEmptyHand;
        }
        if self.be_get(p).is_some() {
            let mut book = Stack { count: 1, ..held };
            self.consume_held(slot);
            let lectern = self.lectern_source(p);
            self.resolve_written_book(&mut book, &lectern);
            if let Some(be) = self.be_get_mut(p) {
                crate::nbtio::set(be, "Book", book.to_nbt(None));
                crate::nbtio::set(be, "Page", Nbt::Int(0));
            }
            self.lectern_reset(p, s, true, Some(Ent::Player));
            self.block_sound(p, "minecraft:item.book.put", 1.0, 1.0);
        }
        ItemOn::Done
    }

    /// Reading screen with a book (statistic), otherwise action kept.
    pub(crate) fn lectern_use_without_item(&mut self, p: P, s: u32) -> bool {
        if !self.view().get_bool(s, PropKey::HasBook) {
            self.mobs.interaction_swing = InteractSwing::None;
            return true;
        }
        if self.lectern_open(p) {
            self.award_stat("minecraft:custom", "minecraft:interact_with_lectern", 1);
        }
        true
    }

    /// Opens the reading screen of a lectern that holds a book (a spectator's click does it too);
    /// false for anything else.
    pub(crate) fn lectern_open(&mut self, p: P) -> bool {
        let s = self.get(p);
        if self.view().kind(s) != Kind::Lectern
            || !self.view().get_bool(s, PropKey::HasBook)
            || self.be_get(p).is_none()
        {
            return false;
        }
        let book = self.lectern_book(p);
        let page = self.be_int(p, "Page");
        let window = {
            self.life.counter = self.life.counter % 100 + 1;
            self.life.counter
        };
        let slots = vec![SlotDef { src: Src::Own(0), role: Role::TakeOnly }];
        let mut m = Menu::base(window, MenuKind::Container { menu_type: MENU_TYPE, size: 1 }, slots, 1, 1);
        m.own = vec![book];
        m.data[0] = page;
        m.block = Some(p);
        self.open_menu(m, Some(rc_text::Component::translate("container.lectern", Vec::new())));
        true
    }

    /// Block data read (command, placed item, chunk): the stored page brought back among the
    /// book's pages. The only place where it is, as in the game: a book without pages placed by
    /// hand stays at page 0 until a page is asked for, which then changes it to -1.
    pub(crate) fn lectern_reloaded(&mut self, p: P) {
        if let Some(book) = self.lectern_book(p) {
            let stored = self.be_int(p, "Page");
            let page = clamped_page(stored, Some(&book));
            if page != stored {
                self.be_set_int(p, "Page", page);
            }
        }
    }

    /// Open reading screen realigned on the lectern: page turned by another reader, book changed.
    pub(crate) fn lectern_pull(&mut self, p: P) {
        let Some(m) = &self.life.menu else { return };
        // The stored book is decoded only when it differs from the menu's: this runs every tick.
        let same = match self.be_get(p).and_then(|b| b.get("Book")) {
            Some(stored) => Stack::decodes_to(stored, m.own[0].as_ref()) == Some(true),
            None => m.own[0].is_none(),
        };
        let fresh = (!same).then(|| self.lectern_book(p));
        let page = self.be_int(p, "Page");
        if let Some(m) = &mut self.life.menu {
            if let Some(book) = fresh {
                m.own[0] = book;
            }
            m.data[0] = page;
        }
    }

    /// Not powered, book present or not, event, neighbours below.
    fn lectern_reset(&mut self, p: P, s: u32, has_book: bool, by: Option<Ent>) {
        let v = self.view();
        let ns = v.set_bool(v.set_bool(s, PropKey::Powered, false), PropKey::HasBook, has_book);
        self.set_update(p, ns);
        self.game_event_block("minecraft:block_change", p, by, Some(ns));
        self.lectern_update_below(p, s);
    }

    /// "Neighbour changed" around the block below.
    pub(crate) fn lectern_update_below(&mut self, p: P, s: u32) {
        let b = self.view().block(s);
        let front = self.view().facing(s).opposite();
        let orientation = self.experimental_orientation(Some(front), Some(super::Dir::Up));
        self.update_neighbors_oriented(below(p), b, orientation);
    }

    /// Menu button: previous page (1), next (2), book taken (3,
    /// if the player can build), chosen page (≥ 100).
    pub(crate) fn lectern_button(&mut self, button: i32) {
        let Some(p) = self.life.menu.as_ref().and_then(|m| m.block) else { return };
        // The lectern's own page: another reader may have turned it since this menu was last sent.
        let cur = self.be_int(p, "Page");
        match button {
            1 => self.lectern_set_page(p, cur - 1),
            2 => self.lectern_set_page(p, cur + 1),
            3 => {
                if self.game_mode == 2 {
                    return;
                }
                let Some(book) = self.lectern_take_book(p) else { return };
                if let Some(m) = &mut self.life.menu {
                    m.own[0] = None;
                }
                let selected = self.held as usize;
                let creative = self.game_mode == 1;
                if let Some(rest) = self.pickup_into_inventory(book, creative, selected) {
                    self.drop_from_player(rest, true);
                }
            }
            b if b >= 100 => self.lectern_set_page(p, b - 100),
            _ => return,
        }
        self.broadcast_menus();
        self.after_menu_action();
    }

    /// Page clamped; if it changes, comparators told, pulse and menu datum sent back.
    fn lectern_set_page(&mut self, p: P, page: i32) {
        let new = clamped_page(page, self.lectern_book(p).as_ref());
        if new == self.be_int(p, "Page") {
            return;
        }
        self.be_set_int(p, "Page", new);
        if let Some(m) = &mut self.life.menu {
            m.data[0] = new;
        }
        let s = self.get(p);
        let b = self.view().block(s);
        // A lectern still powered by the last page keeps its state: the comparators hear of the
        // new page from here only.
        self.update_neighbour_for_output_signal(p, b);
        let ns = self.view().set_bool(s, PropKey::Powered, true);
        self.set_update(p, ns);
        self.lectern_update_below(p, s);
        self.schedule_tick(p, b, 2);
        self.level_event(1043, p, 0);
    }

    /// Book removed from the block entity (removal without update, then removal of the book).
    pub(crate) fn lectern_take_book(&mut self, p: P) -> Option<Stack> {
        let book = self.lectern_book(p)?;
        if let Some(be) = self.be_get_mut(p) {
            crate::nbtio::remove(be, "Book");
            crate::nbtio::remove(be, "Page");
        }
        let s = self.get(p);
        if self.view().kind(s) == Kind::Lectern {
            self.lectern_reset(p, s, false, None);
        }
        Some(book)
    }

    /// Scheduled tick: end of the page pulse.
    pub(crate) fn lectern_tick(&mut self, s: u32, p: P) {
        let ns = self.view().set_bool(s, PropKey::Powered, false);
        self.set_update(p, ns);
        self.lectern_update_below(p, s);
    }

    /// Comparator output: `floor(page / (pages − 1) × 14) + 1` (1 if a single page).
    pub(crate) fn lectern_comparator(&self, p: P, s: u32) -> i32 {
        if !self.view().get_bool(s, PropKey::HasBook) {
            return 0;
        }
        let Some(book) = self.lectern_book(p) else { return 0 };
        let n = page_count(&book);
        let page = self.be_int(p, "Page");
        let progress = if n > 1 { page as f32 / (n as f32 - 1.0) } else { 1.0 };
        (progress * 14.0).floor() as i32 + i32::from(readable(&book))
    }

    /// Is the menu opened on this lectern still valid?
    pub(crate) fn lectern_menu_valid(&self, p: P) -> bool {
        self.lectern_book(p).is_some_and(|b| readable(&b))
    }

    /// Block entity removed: book dropped in front of the lectern.
    pub(crate) fn lectern_pre_remove(&mut self, p: P, old: u32) {
        if !self.view().get_bool(old, PropKey::HasBook) {
            return;
        }
        let Some(book) = self.lectern_book(p) else { return };
        let f: Dir = self.view().facing(old);
        let at = [
            f64::from(p[0]) + 0.5 + f64::from(0.25f32 * f.step_x() as f32),
            f64::from(p[1] + 1),
            f64::from(p[2]) + 0.5 + f64::from(0.25f32 * f.step_z() as f32),
        ];
        self.spawn_item_random(at, book, 10);
    }
}
