//! Inventory and container screens (`docs/specs/inventories.md` § 2–5): mouse
//! and keyboard input → clicks, prediction and sending of `container_click`, rendering (background, slots, items,
//! highlight, carried item, drag preview, tooltip).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use hashbrown::HashMap;
use rc_packets::container::ComponentHasher;
use rc_packets::item::ItemStack;
use rc_text::{Component, StyledChar};
use winit::event::MouseButton;

use crate::gui::{Blend, Gui};
use crate::hud::HotbarItems;
use crate::inventory::PlayerInventory;
use crate::menu::{self, Kind, Menu, Rules};
use crate::slot_focus::{self, Target};
use crate::tooltips::{Audience, shared_cache};

pub(crate) mod narration;

/// Protocol click: slot, button, mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Click {
    pub slot: i16,
    pub button: i8,
    pub mode: i32,
}

/// Clock of the double clicks: every press counts, those a button, the recipe book or a tab takes
/// included, whatever the mouse button.
#[derive(Default)]
pub struct ClickClock {
    last: Option<(Instant, MouseButton)>,
    /// The last press came less than 250 ms after another one of the same button.
    pub quick: bool,
}

impl ClickClock {
    pub fn press(&mut self, button: MouseButton, now: Instant) {
        self.quick = self.last.is_some_and(|(t, b)| b == button && now.duration_since(t).as_millis() < 250);
        self.last = Some((now, button));
    }
}

/// Key pressed on a screen with slots the keyboard drives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FocusKey {
    pub code: winit::keyboard::KeyCode,
    pub repeat: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// Where the item held is drawn under the keyboard: it glides from one element to the next.
#[derive(Default)]
pub(crate) struct HeldItem(Option<([f32; 2], Instant)>);

impl HeldItem {
    /// Its corner at `now`: under the mouse, or gliding to the focused element (50 ms time constant)
    /// while the keyboard drives the screen.
    pub(crate) fn corner(&mut self, mouse: Option<(f32, f32)>, now: Instant) -> Option<(f32, f32)> {
        let Some((x, y, ..)) = crate::input_mode::focus_rect() else {
            self.0 = None;
            return crate::input_mode::real_mouse(mouse).map(|(mx, my)| (mx.floor() - 8.0, my.floor() - 8.0));
        };
        let target = [(x + 2) as f32, (y - 2) as f32];
        let at = self.0.map_or(target, |(from, then)| {
            let part = 1.0 - (-now.duration_since(then).as_secs_f32() / 0.05).exp();
            [0, 1].map(|a| from[a] + part * (target[a] - from[a]))
        });
        self.0 = Some((at, now));
        Some(((at[0] + 0.5).floor(), (at[1] + 0.5).floor()))
    }
}

struct Drag {
    button: u8,
    kind: u8,
    slots: Vec<usize>,
}

/// Memoised rendering of a stack (redone when the stack or the tick change).
pub(crate) struct Cached {
    pub(crate) stack: ItemStack,
    pub(crate) tick: i64,
    /// Place of the stack and chosen bundle item at this rendering.
    pub(crate) hold: (crate::stack::Hold, i32),
    pub(crate) layers: Vec<rc_assets::item::Layer>,
    /// Identity of `layers`, folded into `key` (buffer kept from one rendering to the next).
    identity: Vec<u64>,
    pub(crate) key: u64,
    pub(crate) bar: Option<(i32, u32)>,
}

#[derive(Default)]
pub struct Screens {
    /// A screen (inventory or container) is open.
    pub open: bool,
    pub hasher: ComponentHasher,
    drag: Option<Drag>,
    /// Slots and type of the last drag sent (prediction of phase 2).
    pub drag_sent: Vec<usize>,
    skip_release: bool,
    pub clicks: ClickClock,
    /// Slot under the last press that no button nor the recipe book took.
    last_slot: Option<usize>,
    /// The last press was the second one of a double click.
    double: bool,
    /// Stack of the last slot moved by Shift-click (filter of Shift + double click).
    last_quick_moved: Option<ItemStack>,
    /// Shift + double click in progress: (filter stack, slots still to examine).
    sweep: Option<(ItemStack, std::vec::IntoIter<usize>)>,
    /// Element the keyboard acts on (`slot_focus`).
    pub(crate) focus: Option<Target>,
    /// Last key pressed: when, which one, on which slot.
    last_key: Option<(Instant, winit::keyboard::KeyCode, Option<usize>)>,
    /// That key was the second one of a double press.
    double_key: bool,
    held: HeldItem,
    cache: Vec<Option<Cached>>,
    carried_cache: Option<Cached>,
    titles: Option<(i32, Vec<StyledChar>, Vec<StyledChar>)>,
    /// Advanced tooltips (F3 + H).
    advanced_tooltips: bool,
    /// Recipe book of the screen: (visible, narrow screen) (`creative-inventory.md` § 11.1).
    pub book: (bool, bool),
    /// The mouse is over the chosen tab of that book: a click there is not outside the screen.
    pub over_book_tabs: bool,
    /// Entity of the local player, drawn in the inventory (interface model).
    pub player_model: Option<i32>,
}

/// Item rules drawn from the version data (fuels and smeltings approximated,
/// `inventories.md` § 6.2: the server corrects).
pub struct ItemRules<'a> {
    pub infos: &'a [rc_data::ItemInfo],
    pub names: &'a [String],
    pub ids: &'a crate::stack::ComponentIds,
    pub data: &'a rc_data::VersionData,
}

impl ItemRules<'_> {
    fn name(&self, s: &ItemStack) -> &str {
        let n = usize::try_from(s.item).ok().and_then(|i| self.names.get(i)).map_or("", String::as_str);
        n.strip_prefix("minecraft:").unwrap_or(n)
    }
}

impl Rules for ItemRules<'_> {
    fn max_stack(&self, s: &ItemStack) -> i32 {
        let info = usize::try_from(s.item).ok().and_then(|i| self.infos.get(i));
        let view = crate::stack::StackRef { stack: s, info, ids: self.ids, data: self.data, hold: crate::stack::Hold::NONE };
        rc_assets::item::StackView::max_stack_size(&view).clamp(1, 99)
    }
    fn equip_slot(&self, s: &ItemStack) -> u8 {
        let info = usize::try_from(s.item).ok().and_then(|i| self.infos.get(i));
        crate::stack::equip_code(s, info, self.ids.equippable)
    }
    /// Fuel: the stack carries `cooking_fuel` (patch, else default not removed).
    fn is_fuel(&self, s: &ItemStack) -> bool {
        let Some(c) = self.ids.of("minecraft:cooking_fuel") else { return false };
        let info = usize::try_from(s.item).ok().and_then(|i| self.infos.get(i));
        s.component(c).is_some() || (!s.removed.contains(&c) && info.is_some_and(|i| i.components.contains(&c)))
    }
    fn is_bucket(&self, s: &ItemStack) -> bool {
        self.name(s) == "bucket"
    }
    fn smeltable(&self, s: &ItemStack) -> bool {
        let n = self.name(s);
        n.starts_with("raw_")
            || n.ends_with("_ore")
            || n.ends_with("_log")
            || matches!(
                n,
                "beef"
                    | "porkchop"
                    | "chicken"
                    | "mutton"
                    | "rabbit"
                    | "cod"
                    | "salmon"
                    | "potato"
                    | "kelp"
                    | "sand"
                    | "red_sand"
                    | "cobblestone"
                    | "stone"
                    | "clay_ball"
                    | "clay"
                    | "netherrack"
                    | "cactus"
                    | "wet_sponge"
                    | "ancient_debris"
            )
    }
    fn is_potion(&self, s: &ItemStack) -> bool {
        matches!(self.name(s), "potion" | "splash_potion" | "lingering_potion" | "glass_bottle")
    }
    fn brew_fuel(&self, s: &ItemStack) -> bool {
        self.name(s) == "blaze_powder"
    }
    fn item_name(&self, s: &ItemStack) -> &str {
        self.name(s)
    }
    fn max_damage(&self, s: &ItemStack) -> u32 {
        usize::try_from(s.item).ok().and_then(|i| self.infos.get(i)).map_or(0, |i| i.max_damage)
    }
    fn bundles(&self) -> Option<crate::bundle::Ctx<'_>> {
        Some(crate::bundle::Ctx { ids: self.ids, data: self.data })
    }
    fn enchantments_component(&self) -> Option<u16> {
        self.ids.of("minecraft:enchantments")
    }
    fn map_id_component(&self) -> Option<u16> {
        self.ids.map_id
    }
    fn brew_ingredient(&self, s: &ItemStack) -> bool {
        matches!(
            self.name(s),
            "nether_wart"
                | "redstone"
                | "glowstone_dust"
                | "fermented_spider_eye"
                | "gunpowder"
                | "dragon_breath"
                | "sugar"
                | "rabbit_foot"
                | "glistering_melon_slice"
                | "spider_eye"
                | "pufferfish"
                | "magma_cream"
                | "golden_carrot"
                | "blaze_powder"
                | "ghast_tear"
                | "turtle_helmet"
                | "phantom_membrane"
                | "breeze_rod"
                | "slime_block"
                | "cobweb"
                | "stone"
        )
    }
}

/// Current menu: type, slots, window, state number.
pub(crate) fn current(inv: &PlayerInventory) -> (Kind, &[Option<ItemStack>], i32, i32) {
    match &inv.container {
        Some(c) => (c.kind, &c.slots, c.window, c.state),
        None => (Kind::Player, &inv.menu, 0, inv.state),
    }
}

/// Cells of the crafter grid that are switched off (bit = slot), 0 for any other menu.
pub(crate) fn disabled_cells(inv: &PlayerInventory) -> u16 {
    match &inv.container {
        Some(c) if c.kind == Kind::Special(crate::menu_special::Sp::Crafter) => {
            (0..9).filter(|&i| c.props[i] == 1).fold(0, |m, i| m | 1 << i)
        }
        _ => 0,
    }
}

/// Corner of the screen image and its size (§ 4.1); shifted to the right if the recipe book
/// is visible on a wide enough screen.
pub(crate) fn origin(gui: &Gui, kind: Kind, n: usize, book: (bool, bool)) -> (i32, i32, i32, i32) {
    let (w, h) = menu::image_size(kind, n);
    let gx = if book.0 && !book.1 { 177 + (gui.width as i32 - w - 200) / 2 } else { (gui.width as i32 - w) / 2 };
    (gx, (gui.height as i32 - h) / 2, w, h)
}

/// Slot of the disc a jukebox plays after the one of slot `playing` (-1: none): the next one that
/// `plays`, from the first again after the last.
fn playing_next(playing: i32, plays: impl Fn(usize) -> bool) -> Option<usize> {
    let playing = playing.clamp(-1, 27);
    (1..=27).map(|step| ((playing + step) % 27) as usize).find(|&s| plays(s))
}

/// Position `(mx, my)` from the corner of a screen of size `(w, h)` where a click throws the item
/// held: around the screen, around its `book` too, but not on the tabs of the book.
fn outside_screen((mx, my): (i32, i32), (w, h): (i32, i32), book: bool, over_book_tabs: bool) -> bool {
    let in_book = book && (mx > -147 && mx < 0 && my > 0 && my < h || over_book_tabs);
    (mx < 0 || my < 0 || mx >= w || my >= h) && !in_book
}

/// Mouse button used on a screen with slots, and what the key assignments make of it.
#[derive(Clone, Copy, Debug)]
pub struct ScreenButton<'a> {
    /// `keys::mouse_index`: 0 left, 1 right, 2 middle, 3 and more the side buttons.
    pub index: u8,
    /// "Pick Block" is bound to it.
    pub picks: bool,
    /// Hotbar slots its keys swap the hovered one with (40: the offhand).
    pub swaps: &'a [i8],
}

impl ScreenButton<'_> {
    /// Its number in a click: the side buttons are counted from 4.
    pub fn number(self) -> i8 {
        i8::try_from(if self.index < 3 { self.index } else { self.index.saturating_add(1) }).unwrap_or(i8::MAX)
    }
}

/// Click of one step of a key (`ScreenKeys::steps`) over slot `s`: an empty slot is only swapped.
pub(crate) fn key_on_slot(inv: &PlayerInventory, s: usize, keys: &crate::keys::ScreenKeys) -> Option<Click> {
    let (button, mode) = keys.click(inv.carried.is_some())?;
    (mode == 2 || current(inv).1.get(s)?.is_some()).then_some(Click { slot: s as i16, button, mode })
}

impl Screens {
    pub fn new(hasher: ComponentHasher) -> Screens {
        Screens { hasher, ..Default::default() }
    }

    /// Hovered slot alone (bundle wheel).
    pub(crate) fn hovered_slot(&self, gui: &Gui, inv: &PlayerInventory, mouse: (f32, f32)) -> Option<usize> {
        if !self.open {
            return None;
        }
        self.hovered(gui, inv, mouse).0
    }

    /// Hovered slot (§ 4.2) and cursor outside the image.
    fn hovered(&self, gui: &Gui, inv: &PlayerInventory, mouse: (f32, f32)) -> (Option<usize>, bool) {
        let (kind, slots, _, _) = current(inv);
        let (gx, gy, w, h) = origin(gui, kind, slots.len(), self.book);
        let (mx, my) = (mouse.0.floor() as i32 - gx, mouse.1.floor() as i32 - gy);
        let outside = outside_screen((mx, my), (w, h), self.book.0, self.over_book_tabs);
        // A book shown alone (narrow screen) covers the slots.
        if self.book.0 && self.book.1 {
            return (None, outside);
        }
        let hit = (0..slots.len()).find(|&i| {
            let d = menu::slot_def(kind, i, slots.len());
            mx >= d.x - 1 && mx < d.x + 17 && my >= d.y - 1 && my < d.y + 17
        });
        (hit, outside)
    }

    /// Local opening (player inventory or container screen received).
    pub fn show(&mut self) {
        self.open = true;
        self.drag = None;
        // The release of the button that opened the screen is not a click in it.
        self.skip_release = true;
        self.double = false;
        self.clicks = ClickClock::default();
        self.last_slot = None;
        self.titles = None;
        self.focus = None;
        (self.double_key, self.last_key) = (false, None);
        // A screen opened from the game is the mouse's.
        crate::input_mode::mouse();
    }

    pub fn hide(&mut self) {
        self.open = false;
        self.drag = None;
    }

    /// Advanced tooltips (option `advancedItemTooltips`): the kept tooltips are told apart by it.
    pub fn set_advanced(&mut self, on: bool) {
        ADVANCED.store(on, std::sync::atomic::Ordering::Relaxed);
        self.advanced_tooltips = on;
    }

    /// Button press.
    pub fn press(
        &mut self,
        gui: &Gui,
        inv: &PlayerInventory,
        button: ScreenButton<'_>,
        mouse: (f32, f32),
        shift: bool,
        creative: bool,
    ) -> Vec<Click> {
        let (slot, outside) = self.hovered(gui, inv, mouse);
        self.press_at(inv, button, slot, outside, shift, creative)
    }

    /// Press of `button` over `slot` (or `outside` the screen), already counted by the clock of the
    /// clicks. Double click: a quick press over the slot of the last press that got here. A button that
    /// neither clicks (left, right) nor clones (creative mode) acts like a key on the hovered slot:
    /// every hotbar key bound to it swaps.
    pub(crate) fn press_at(
        &mut self,
        inv: &PlayerInventory,
        button: ScreenButton<'_>,
        slot: Option<usize>,
        outside: bool,
        shift: bool,
        creative: bool,
    ) -> Vec<Click> {
        self.double = self.clicks.quick && slot == self.last_slot;
        self.last_slot = slot;
        self.skip_release = false;
        let clones = creative && button.picks;
        if button.index > 1 && !clones {
            let Some(s) = slot.filter(|_| inv.carried.is_none()) else { return Vec::new() };
            return button.swaps.iter().map(|&to| Click { slot: s as i16, button: to, mode: 2 }).collect();
        }
        if self.drag.is_some() {
            return Vec::new();
        }
        if inv.carried.is_some() {
            if slot.is_some() || outside {
                self.drag = Some(Drag { button: button.index, kind: button.index.min(2), slots: Vec::new() });
            }
            return Vec::new();
        }
        // Shift-click with an empty hand: stack of the slot retained (empty if the slot is).
        if shift
            && !clones
            && let Some(s) = slot
        {
            self.last_quick_moved = current(inv).1.get(s).cloned().flatten();
        }
        let number = button.number();
        let click = match slot {
            Some(s) if clones => Some(Click { slot: s as i16, button: number, mode: 3 }),
            Some(s) => Some(Click { slot: s as i16, button: number, mode: i32::from(shift) }),
            // Cloning nothing changes nothing, but the click is sent all the same.
            None if outside => Some(Click { slot: -999, button: number, mode: if clones { 3 } else { 4 } }),
            None => None,
        };
        self.skip_release = click.is_some();
        click.into_iter().collect()
    }

    /// Cursor moved: slots added to the drag (§ 2.7).
    pub fn motion(&mut self, gui: &Gui, inv: &PlayerInventory, mouse: (f32, f32), rules: &dyn Rules) {
        if self.drag.is_none() {
            return;
        }
        let (Some(s), _) = self.hovered(gui, inv, mouse) else { return };
        self.drag_over(inv, s, rules);
    }

    /// Slot `s` joins the drag if it takes the item held.
    fn drag_over(&mut self, inv: &PlayerInventory, s: usize, rules: &dyn Rules) {
        let Some(drag) = &self.drag else { return };
        if drag.slots.contains(&s) {
            return;
        }
        let (kind, taken, dk) = (current(inv).0, drag.slots.len(), drag.kind);
        let mut carried = inv.carried.clone();
        let mut slots = current(inv).1.to_vec();
        let disabled = disabled_cells(inv);
        let m = Menu { kind, slots: &mut slots, carried: &mut carried, rules, creative: true, trade: None, disabled };
        if m.drag_accepts(s, dk, taken, true)
            && let Some(d) = &mut self.drag
        {
            d.slots.push(s);
        }
    }

    /// Button release.
    pub fn release(
        &mut self,
        gui: &Gui,
        inv: &PlayerInventory,
        button: ScreenButton<'_>,
        mouse: (f32, f32),
        shift: bool,
    ) -> Vec<Click> {
        let (slot, outside) = self.hovered(gui, inv, mouse);
        self.release_at(inv, button, slot, outside, shift)
    }

    pub(crate) fn release_at(
        &mut self,
        inv: &PlayerInventory,
        button: ScreenButton<'_>,
        slot: Option<usize>,
        outside: bool,
        shift: bool,
    ) -> Vec<Click> {
        let (kind, slots) = (current(inv).0, current(inv).1);
        // A press of another button since undoes the double click.
        if self.double
            && self.clicks.quick
            && button.index == 0
            && let Some(s) = slot
            && pick_all_allowed(kind, s, slots.len())
        {
            self.double = false;
            return self.gather(inv, s, shift);
        }
        // Another button than the drag's: the game gives the drag up, nothing is distributed, and
        // the release of the drag's own button does nothing either.
        if self.drag.as_ref().is_some_and(|d| d.button != button.index) {
            self.drag = None;
            self.skip_release = true;
            return Vec::new();
        }
        if std::mem::take(&mut self.skip_release) {
            return Vec::new();
        }
        if let Some(shares) = self.distribute() {
            return shares;
        }
        // An item on the cursor is put down where the button comes up, whatever the press aimed at.
        // On the background of the screen the click still goes to the server, with slot -1.
        if inv.carried.is_none() {
            return Vec::new();
        }
        let target = if outside { -999 } else { slot.map_or(-1, |s| s as i16) };
        if button.picks {
            return vec![Click { slot: target, button: button.number(), mode: 3 }];
        }
        let quick = shift && target != -999;
        if quick {
            self.last_quick_moved = slot.and_then(|s| slots.get(s).cloned().flatten());
        }
        vec![Click { slot: target, button: button.number(), mode: i32::from(quick) }]
    }

    /// Double click or double press on slot `s`: everything like the item held is gathered; with
    /// Shift, Shift-click on each slot of the same part (container or inventory) that carries the
    /// same stack as the last one moved by Shift-click.
    fn gather(&mut self, inv: &PlayerInventory, s: usize, shift: bool) -> Vec<Click> {
        self.drag = None;
        if !shift {
            return vec![Click { slot: s as i16, button: 0, mode: 6 }];
        }
        let Some(last) = &self.last_quick_moved else { return Vec::new() };
        let (kind, n) = (current(inv).0, current(inv).1.len());
        let group = slot_group(kind, s, n);
        let mut part: Vec<usize> = (0..n).filter(|&t| slot_group(kind, t, n) == group && may_pickup(kind, t)).collect();
        part.sort_by_key(|&t| slot_focus::section(kind, t, n));
        // Each slot is re-evaluated just before its click (`next_sweep`), because the
        // previous clicks are predicted at once and change the contents of the slots.
        self.sweep = Some((last.clone(), part.into_iter()));
        Vec::new()
    }

    /// End of a drag that crossed slots: the clicks that share the item held between them.
    fn distribute(&mut self) -> Option<Vec<Click>> {
        let drag = self.drag.take().filter(|d| !d.slots.is_empty())?;
        let k = (drag.kind as i8) << 2;
        let mut out = vec![Click { slot: -999, button: k, mode: 5 }];
        out.extend(drag.slots.iter().map(|&s| Click { slot: s as i16, button: k | 1, mode: 5 }));
        out.push(Click { slot: -999, button: k | 2, mode: 5 });
        self.drag_sent = drag.slots;
        Some(out)
    }

    /// Slot that has the focus while the keyboard drives the screen.
    pub(crate) fn focused_slot(&self) -> Option<usize> {
        match self.focus {
            Some(Target::Slot(s)) if crate::input_mode::keyboard() => Some(s),
            _ => None,
        }
    }

    /// Key `k` pressed at `now` on slot `slot`: true if it is the second press of a double one.
    pub(crate) fn double_press(&mut self, k: FocusKey, slot: Option<usize>, now: Instant) -> bool {
        if !k.repeat {
            self.double_key = self
                .last_key
                .is_some_and(|(t, code, s)| s == slot && code == k.code && now.duration_since(t).as_millis() < 250);
            self.last_key = Some((now, k.code, slot));
        }
        self.double_key
    }

    /// Key pressed, slot `slot` having the focus once the key has moved it. Enter or Space acts like
    /// a mouse button there: Ctrl the right one, Shift the quick move, Alt the copy of the creative
    /// mode; with an item held it starts a drag, to which every key then adds the slot it reaches.
    pub(crate) fn focus_press(
        &mut self,
        inv: &PlayerInventory,
        k: FocusKey,
        slot: Option<usize>,
        creative: bool,
        rules: &dyn Rules,
        now: Instant,
    ) -> Vec<Click> {
        let selects = crate::widgets::selection_key(k.code) && !k.repeat;
        if selects {
            self.skip_release = false;
        }
        self.double_press(k, slot, now);
        let Some(s) = slot else { return Vec::new() };
        let mut clicks = Vec::new();
        if selects && self.drag.is_none() {
            let (button, clones) = (u8::from(k.ctrl), k.alt && creative);
            if inv.carried.is_none() {
                let mode = if clones { 3 } else { i32::from(k.shift) };
                if mode == 1 {
                    self.last_quick_moved = current(inv).1.get(s).cloned().flatten();
                }
                clicks.push(Click { slot: s as i16, button: button as i8, mode });
                self.skip_release = true;
            } else {
                let kind = if k.ctrl { 1 } else { 2 * u8::from(clones) };
                self.drag = Some(Drag { button, kind, slots: Vec::new() });
            }
        }
        if !self.double_key {
            self.drag_over(inv, s, rules);
        }
        clicks
    }

    /// Enter or Space comes up, slot `slot` having the focus.
    pub(crate) fn focus_release(
        &mut self,
        inv: &PlayerInventory,
        slot: Option<usize>,
        shift: bool,
        ctrl: bool,
    ) -> Vec<Click> {
        let (kind, slots) = (current(inv).0, current(inv).1);
        if self.double_key
            && !ctrl
            && let Some(s) = slot
            && pick_all_allowed(kind, s, slots.len())
        {
            self.double_key = false;
            return self.gather(inv, s, shift);
        }
        if std::mem::take(&mut self.skip_release) {
            return Vec::new();
        }
        if let Some(shares) = self.distribute() {
            return shares;
        }
        let Some(s) = slot.filter(|_| inv.carried.is_some()) else { return Vec::new() };
        if shift {
            self.last_quick_moved = slots.get(s).cloned().flatten();
        }
        vec![Click { slot: s as i16, button: i8::from(ctrl), mode: i32::from(shift) }]
    }

    /// Next Shift-click of the Shift + double click: first slot left to examine that carries the
    /// filter stack, according to the CURRENT contents of the slots.
    pub fn next_sweep(&mut self, inv: &PlayerInventory) -> Option<Click> {
        let slots = current(inv).1;
        let (last, left) = self.sweep.as_mut()?;
        match left.find(|&t| slots.get(t).is_some_and(|s| s.as_ref().is_some_and(|st| menu::same(st, last)))) {
            Some(t) => Some(Click { slot: t as i16, button: 0, mode: 1 }),
            None => {
                self.sweep = None;
                None
            }
        }
    }

    /// One step of a key on hover: 1-9 (`digit` 0..8), F (40) swap; Q (Ctrl: whole stack)
    /// drops; "Pick Block" clones.
    pub fn key(
        &self,
        gui: &Gui,
        inv: &PlayerInventory,
        mouse: (f32, f32),
        keys: &crate::keys::ScreenKeys,
    ) -> Option<Click> {
        if let Some(s) = self.focused_slot() {
            // On the focused slot, dropping and cloning click even when it is empty.
            let (button, mode) = keys.click(inv.carried.is_some())?;
            return Some(Click { slot: s as i16, button, mode });
        }
        let (Some(s), _) = self.hovered(gui, inv, mouse) else { return None };
        key_on_slot(inv, s, keys)
    }

    /// Local prediction then sending of the click (§ 2, § 1.6). `after_prediction` runs between
    /// the two, like the game's slot listeners that the prediction fires (the anvil sends the name
    /// of a new item before the click).
    pub fn perform(
        &mut self,
        inv: &mut PlayerInventory,
        rules: &dyn Rules,
        creative: bool,
        link: &rc_client::link::Link,
        c: Click,
        after_prediction: &mut dyn FnMut(&mut PlayerInventory),
    ) {
        let start = inv.container.as_ref().map(|c| c.player_start());
        let disabled = disabled_cells(inv);
        let (kind, window, state) = {
            let (k, _, w, s) = current(inv);
            (k, w, s)
        };
        let carried = &mut inv.carried;
        let (slots, trade): (&mut Vec<Option<ItemStack>>, _) = match &mut inv.container {
            Some(ct) => (&mut ct.slots, Some(&mut ct.extra.trade)),
            None => (&mut inv.menu, None),
        };
        // Bundle moved quickly or swapped: chosen item forgotten, announced before the click.
        if let Some(i) = crate::bundle::unselect_before_click(c.mode, c.slot, slots, |st| {
            crate::bundle::is_bundle_name(rules.item_name(st))
        }) {
            let _ = link.send_bundle_item_selected(i as i32, -1);
        }
        let before = slots.clone();
        let mut m = Menu { kind, slots, carried, rules, creative, trade, disabled };
        if c.mode == 5 {
            if c.button & 3 == 2 {
                let cases = std::mem::take(&mut self.drag_sent);
                m.drag_end(&cases, (c.button >> 2) as u8);
            }
        } else {
            let mut hotbar = |b: i8| match (start, b) {
                (None, 0..=8) => Some(36 + b as usize),
                (None, 40) => Some(45),
                (Some(p), 0..=8) => Some(p + 27 + b as usize),
                _ => None,
            };
            m.click(c.slot, c.button, c.mode, &mut hotbar);
        }
        let changed: Vec<_> = menu::changed(&before, m.slots)
            .into_iter()
            .map(|i| (i as i16, m.slots[i].as_ref().map(|s| self.hasher.stack(s))))
            .collect();
        let held = m.carried.as_ref().map(|s| self.hasher.stack(s));
        if rc_data::env_flag!("RUSTCRAFT_INVLOG") {
            eprintln!("click {c:?} window {window} state {state}: {changed:?}, held {held:?}");
        }
        after_prediction(inv);
        let _ = link.send_container_click(window, state, c.slot, c.button, c.mode, &changed, held.as_ref());
        if start.is_some() {
            inv.sync_from_container();
        }
    }

    /// Drag in progress (for the preview).
    fn drag_preview(&self) -> Option<(&[usize], u8)> {
        self.drag.as_ref().filter(|d| d.slots.len() > 1).map(|d| (&d.slots[..], d.kind))
    }

    /// Drawing of the open screen (§ 4).
    pub fn draw(
        &mut self,
        gui: &mut Gui,
        queue: &wgpu::Queue,
        inv: &PlayerInventory,
        it: &HotbarItems<'_>,
        mouse: Option<(f32, f32)>,
    ) {
        if !self.open {
            return;
        }
        let (kind, slots, window, _) = current(inv);
        if crate::special::hides_container(kind) {
            return;
        }
        let n = slots.len();
        let (gx, gy, w, h) = origin(gui, kind, n, self.book);
        let f = |v: i32| v as f32;
        let (hover, _) = mouse.map_or((None, true), |m| self.hovered(gui, inv, m));
        let rules = ItemRules { infos: it.infos, names: it.names, ids: it.ids, data: it.data };
        // Layer 1: veil, background, progress elements.
        gui.next_layer();
        crate::widgets::ingame_ui_background(gui);
        match kind {
            Kind::Chest(_) | Kind::Jukebox | Kind::Generic => {
                let rows = match kind {
                    Kind::Chest(r) => i32::from(r),
                    Kind::Jukebox => 3,
                    _ => menu::generic_rows(n),
                };
                let name = "container_bg/generic_54";
                gui.sprite_region(name, 256.0, 256.0, 0.0, 0.0, f(gx), f(gy), 176.0, f(18 * rows + 17));
                gui.sprite_region(name, 256.0, 256.0, 0.0, 126.0, f(gx), f(gy + 18 * rows + 17), 176.0, 96.0);
                // Generic screen: absent slots cleared (background colour).
                let c = n.saturating_sub(36) as i32;
                for k in c..rows * 9 {
                    let (x, y) = (gx + 7 + 18 * (k % 9), gy + 17 + 18 * (k / 9));
                    gui.fill(f(x), f(y), f(x + 18), f(y + 18), 0xffc6_c6c6);
                }
            }
            // Special screens: background, titles and own elements (`special.rs`).
            Kind::Special(_) => {
                crate::special::draw_back(gui, queue, inv, it, (gx, gy), mouse, &self.hasher.enchantments)
            }
            _ => {
                let name = match kind {
                    Kind::Player => "container_bg/inventory",
                    Kind::Dispenser => "container_bg/dispenser",
                    Kind::Hopper => "container_bg/hopper",
                    Kind::Crafting => "container_bg/crafting_table",
                    Kind::Furnace(1) => "container_bg/blast_furnace",
                    Kind::Furnace(2) => "container_bg/smoker",
                    Kind::Furnace(_) => "container_bg/furnace",
                    _ => "container_bg/brewing_stand",
                };
                gui.sprite_region(name, 256.0, 256.0, 0.0, 0.0, f(gx), f(gy), f(w), f(h));
                // Local player in the black frame, which follows the mouse (size 30, offset 1/16).
                if matches!(kind, Kind::Player)
                    && let Some(id) = self.player_model
                {
                    let rect = [f(gx + 26), f(gy + 8), f(gx + 75), f(gy + 78)];
                    let mouse = crate::input_mode::real_mouse(mouse).unwrap_or(((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0));
                    let req = crate::special::ModelReq::Entity { id, rect, size: 30.0, offset: 0.0625, mouse };
                    crate::special::request_model(gui, req);
                }
            }
        }
        if let Some(c) = &inv.container {
            let p = &c.props;
            match kind {
                Kind::Furnace(v) => {
                    let v = v.min(2) as usize;
                    if p[0] > 0 {
                        let d = if p[1] == 0 { 200 } else { p[1] };
                        let q = (p[0] as f32 / d as f32).clamp(0.0, 1.0);
                        let k = (13.0 * q).ceil() as i32 + 1;
                        let s = [
                            "container/furnace/lit_progress",
                            "container/blast_furnace/lit_progress",
                            "container/smoker/lit_progress",
                        ][v];
                        gui.sprite_region(s, 14.0, 14.0, 0.0, f(14 - k), f(gx + 56), f(gy + 36 + 14 - k), 14.0, f(k));
                    }
                    if p[2] != 0 && p[3] != 0 {
                        let q = (p[2] as f32 / p[3] as f32).clamp(0.0, 1.0);
                        let l = (24.0 * q).ceil();
                        let s = [
                            "container/furnace/burn_progress",
                            "container/blast_furnace/burn_progress",
                            "container/smoker/burn_progress",
                        ][v];
                        gui.sprite_region(s, 24.0, 16.0, 0.0, 0.0, f(gx + 79), f(gy + 34), l, 16.0);
                    }
                }
                Kind::Brewing => {
                    if p[3] > 0 {
                        let l = ((18.0 * p[1] as f32 / p[3] as f32).ceil() as i32).clamp(0, 18);
                        if l > 0 {
                            let s = "container/brewing_stand/fuel_length";
                            gui.sprite_region(s, 18.0, 4.0, 0.0, 0.0, f(gx + 60), f(gy + 44), f(l), 4.0);
                        }
                    }
                    if p[0] > 0 && p[2] > 0 {
                        let l = (28.0 * (1.0 - p[0] as f32 / p[2] as f32)).floor() as i32;
                        if l > 0 {
                            let s = "container/brewing_stand/brew_progress";
                            gui.sprite_region(s, 9.0, 28.0, 0.0, 0.0, f(gx + 97), f(gy + 16), 9.0, f(l));
                        }
                        let l = [29, 24, 20, 16, 11, 6, 0][((p[0] / 2) % 7) as usize];
                        if l > 0 {
                            let s = "container/brewing_stand/bubbles";
                            gui.sprite_region(
                                s,
                                12.0,
                                29.0,
                                0.0,
                                f(29 - l),
                                f(gx + 63),
                                f(gy + 14 + 29 - l),
                                12.0,
                                f(l),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        // Titles (§ 4.3), redone only when the window changes.
        if self.titles.as_ref().is_none_or(|t| t.0 != window) {
            let title = match &inv.container {
                Some(c) => c.title.clone().unwrap_or_else(|| Component::text("")),
                None => Component::translate("container.crafting", vec![]),
            };
            let chars = |c: &Component| rc_text::styled_chars(&rc_text::flatten(c, &gui.lang));
            let label = chars(&Component::translate("container.inventory", vec![]));
            self.titles = Some((window, chars(&title), label));
        }
        if let Some((_, title, label)) = &self.titles
            && !matches!(kind, Kind::Special(_))
        {
            let tw = rc_text::width(gui, title);
            let tx = match kind {
                Kind::Player => 97,
                Kind::Crafting => 29,
                Kind::Dispenser | Kind::Furnace(_) | Kind::Brewing => (176 - tw) / 2,
                _ => 8,
            };
            gui.text(queue, title, f(gx + tx), f(gy + 6), 0xff40_4040, false, 0);
            if kind != Kind::Player {
                gui.text(queue, label, f(gx + 8), f(gy + h - 94), 0xff40_4040, false, 0);
            }
        }
        // Empty slots, back highlight, drag veils.
        let preview = self.drag_preview().map(|(s, k)| (s.to_vec(), k));
        if let Some(i) = hover {
            let d = menu::slot_def(kind, i, n);
            gui.sprite("container/slot_highlight_back", f(gx + d.x - 4), f(gy + d.y - 4), 24.0, 24.0, 0xffff_ffff);
        }
        for (i, s) in slots.iter().enumerate() {
            let d = menu::slot_def(kind, i, n);
            if s.is_none()
                && let Some(sp) = d.empty_sprite
            {
                gui.sprite(sp, f(gx + d.x), f(gy + d.y), 16.0, 16.0, 0xffff_ffff);
            }
            if preview.as_ref().is_some_and(|(p, _)| p.contains(&i)) {
                gui.fill(f(gx + d.x), f(gy + d.y), f(gx + d.x + 16), f(gy + d.y + 16), 0x80ff_ffff);
            }
        }
        // Items: up-to-date layers first (the atlas is borrowed), then drawing.
        self.cache.resize_with(n, || None);
        let mut drag_counts: Vec<(usize, i32, bool)> = Vec::new();
        let mut remaining = inv.carried.as_ref().map_or(0, |c| c.count);
        if let Some((cases, k)) = &preview {
            let mut carried = inv.carried.clone();
            let mut tmp = slots.to_vec();
            let disabled = disabled_cells(inv);
            let m =
                Menu { kind, slots: &mut tmp, carried: &mut carried, rules: &rules, creative: true, trade: None, disabled };
            for &i in cases {
                if let Some((cnt, capped)) = m.drag_share(i, *k, cases.len()) {
                    let before = slots[i].as_ref().map_or(0, |c| c.count);
                    remaining -= cnt - before;
                    drag_counts.push((i, cnt, capped));
                }
            }
            if *k == 2 {
                remaining = inv.carried.as_ref().map_or(0, |c| rules.max_stack(c));
            }
        }
        if let Some(models) = gui.items.as_ref().map(|a| &a.models) {
            for (i, s) in slots.iter().enumerate() {
                let shown = if drag_counts.iter().any(|d| d.0 == i) { inv.carried.as_ref() } else { s.as_ref() };
                match shown {
                    Some(st) => {
                        let d = menu::slot_def(kind, i, n);
                        let mut hold = crate::stack::menu_hold(inv, i);
                        // What a grid would give is not yet anyone's (inventory, crafting table, crafter).
                        hold.fake = d.craft_result || kind == Kind::Special(crate::menu_special::Sp::Crafter) && i == 45;
                        refresh_held(&mut self.cache[i], st, it, models, d.x + d.y * w, hold);
                    }
                    None => self.cache[i] = None,
                }
            }
            match &inv.carried {
                Some(st) => refresh_held(&mut self.carried_cache, st, it, models, 0, crate::stack::Hold::CARRIED),
                None => self.carried_cache = None,
            }
        }
        if crate::tooltips::log_enabled() {
            for st in slots.iter().flatten() {
                let lines = tooltip_lines(st, it, &self.hasher.enchantments, &gui.lang, self.advanced_tooltips);
                let h = crate::cache_key::cache_key(&(st.item, &st.added));
                crate::tooltips::log_once(&format!("{}#{h:x}", st.item), &lines);
            }
        }
        gui.stratum(Blend::Premultiplied);
        for i in 0..n {
            if let Some(c) = &self.cache[i]
                && !c.layers.is_empty()
            {
                let d = menu::slot_def(kind, i, n);
                gui.item(c.key, &c.layers, f(gx + d.x), f(gy + d.y), 0.0);
            }
        }
        gui.stratum(Blend::Normal);
        for i in 0..n {
            let Some(c) = &self.cache[i] else { continue };
            let d = menu::slot_def(kind, i, n);
            let count = drag_counts.iter().find(|x| x.0 == i).map(|x| (x.1, x.2));
            decorate(gui, queue, c, f(gx + d.x), f(gy + d.y), count.unwrap_or((c.stack.count, false)));
        }
        // Front highlight.
        gui.next_layer();
        if let Some(i) = hover {
            let d = menu::slot_def(kind, i, n);
            gui.sprite("container/slot_highlight_front", f(gx + d.x - 4), f(gy + d.y - 4), 24.0, 24.0, 0xffff_ffff);
        }
        // Carried item (§ 4.5).
        if inv.carried.is_none() {
            self.held = HeldItem::default();
        }
        if let Some(c) = &self.carried_cache
            && let Some((x, y)) = self.held.corner(mouse, Instant::now())
        {
            // A drag that leaves nothing in the hand draws nothing.
            if preview.is_none() || remaining > 0 {
                gui.stratum(Blend::Premultiplied);
                if !c.layers.is_empty() {
                    gui.item(c.key, &c.layers, x, y, 0.0);
                }
                gui.stratum(Blend::Normal);
                let count = if preview.is_some() { remaining } else { c.stack.count };
                decorate(gui, queue, c, x, y, (count, false));
            }
        }
        // Tooltip (§ 4.7).
        // Carried item: only the tooltip of a container (bundle) stays displayed.
        let ctx = crate::bundle::Ctx { ids: it.ids, data: it.data };
        if let (Some(i), Some((mx, my))) = (hover, mouse)
            && let Some(st) = slots[i].as_ref()
            && let Some(contents) = Some(ctx.contents(st))
            && (inv.carried.is_none() || contents.is_some())
        {
            let enchantments = &self.hasher.enchantments;
            let tooltip = shared_cache::item_tooltip(st, it, enchantments, gui, self.advanced_tooltips, false, true);
            let (mx, my) = (mx.floor() as i32, my.floor() as i32);
            let plays = |s: usize| slots[s].as_ref().is_some_and(|st| crate::tooltips::plays_in_a_jukebox(st, it));
            let playing = inv.container.as_ref().map_or(-1, |c| c.props[0]);
            match contents {
                _ if kind == Kind::Jukebox && playing_next(playing, plays) == Some(i) => {
                    let mut lines = tooltip.lines.clone();
                    let next = rc_text::Component::translate("record.playingNext", Vec::new());
                    lines.push(rc_text::styled_chars(&rc_text::flatten(&next, &gui.lang)));
                    let width = lines.iter().map(|l| rc_text::width(gui, l)).max().unwrap_or(0);
                    draw_tooltip_ex(gui, queue, &lines, width, (mx, my), tooltip.title_lines, tooltip.style.as_deref());
                }
                // Container (bundle): grid of the items under the name (`bundle.rs`).
                Some(items) if !tooltip.lines.is_empty() => {
                    let sel = crate::bundle::selected(i);
                    crate::bundle::draw_tooltip(gui, queue, it, &ctx, &tooltip, &items, sel, (mx, my));
                }
                _ => draw_item_tooltip(gui, queue, &tooltip, (mx, my)),
            }
        }
        if hover.is_none_or(|i| slots.get(i).is_none_or(Option::is_none)) {
            crate::special::draw_front(gui, queue, inv, it, (gx, gy), mouse, &self.hasher.enchantments);
        }
    }
}

pub(crate) fn refresh(
    cache: &mut Option<Cached>,
    st: &ItemStack,
    it: &HotbarItems<'_>,
    models: &rc_assets::item::ItemModels,
    seed: i32,
) {
    refresh_held(cache, st, it, models, seed, crate::stack::Hold::NONE);
}

/// Refreshes a stack shown without belonging to anyone ([`crate::stack::Hold::fake`]).
pub(crate) fn refresh_fake(
    cache: &mut Option<Cached>,
    st: &ItemStack,
    it: &HotbarItems<'_>,
    models: &rc_assets::item::ItemModels,
) {
    refresh_held(cache, st, it, models, 0, crate::stack::Hold::FAKE);
}

/// Refreshes a placed stack (menu slot, cursor): also redone when its place or the chosen
/// item of its bundle change.
pub(crate) fn refresh_held(
    cache: &mut Option<Cached>,
    st: &ItemStack,
    it: &HotbarItems<'_>,
    models: &rc_assets::item::ItemModels,
    seed: i32,
    hold: crate::stack::Hold,
) {
    let held = (hold, hold.menu_slot.map_or(-1, |s| crate::bundle::selected(usize::from(s))));
    if cache.as_ref().is_some_and(|c| c.tick == it.env.tick && c.hold == held && c.stack == *st) {
        return;
    }
    let info = usize::try_from(st.item).ok().and_then(|i| it.infos.get(i));
    let name = usize::try_from(st.item).ok().and_then(|i| it.names.get(i)).map_or("", String::as_str);
    let view = crate::stack::StackRef { stack: st, info, ids: it.ids, data: it.data, hold };
    let (stack, mut layers, mut identity) = reused(cache.take(), st);
    if let Some(model) = view.model() {
        let nobody = crate::stack::NoHolder(it.env, "gui");
        let env: &dyn rc_assets::item::EvalEnv = if hold.fake { &nobody } else { it.env };
        models.layers(name, &model, &view, env, seed, &mut layers, &mut identity);
    }
    let key = crate::cache_key::item_layers_key(&identity);
    *cache = Some(Cached { stack, tick: it.env.tick, hold: held, layers, identity, key, bar: view.durability_bar() });
}

/// What a new rendering of `st` takes over from the previous one: the stack kept, copied again only
/// if it changed (a new tick alone does not), and the two buffers, emptied.
fn reused(previous: Option<Cached>, st: &ItemStack) -> (ItemStack, Vec<rc_assets::item::Layer>, Vec<u64>) {
    let Some(mut c) = previous else { return (st.clone(), Vec::new(), Vec::new()) };
    if c.stack != *st {
        c.stack = st.clone();
    }
    c.layers.clear();
    c.identity.clear();
    (c.stack, c.layers, c.identity)
}

/// Texts of [`count_text`], by count and capped or not.
type CountTexts = HashMap<(i32, bool), Rc<[StyledChar]>>;

/// Most counts kept by [`count_text`]: every count of a stack, plain and capped, fits.
const MAX_COUNT_TEXTS: usize = 256;

/// Styled text of a count drawn on a stack, yellow when it is capped (drag). Kept once made: the
/// same counts are drawn on every frame, and the text depends on nothing else.
fn count_text(count: i32, capped: bool) -> Rc<[StyledChar]> {
    thread_local! {
        static TEXTS: RefCell<CountTexts> = RefCell::default();
    }
    TEXTS.with_borrow_mut(|texts| {
        if texts.len() >= MAX_COUNT_TEXTS && !texts.contains_key(&(count, capped)) {
            texts.clear();
        }
        let make = || crate::gui::plain(&if capped { format!("§e{count}") } else { count.to_string() }).into();
        texts.entry((count, capped)).or_insert_with(make).clone()
    })
}

/// Durability bar and count (`hud.md` § 3.5); capped count written in yellow.
pub(crate) fn decorate(gui: &mut Gui, queue: &wgpu::Queue, c: &Cached, x: f32, y: f32, (count, capped): (i32, bool)) {
    if let Some((w, color)) = c.bar {
        gui.fill(x + 2.0, y + 13.0, x + 15.0, y + 15.0, 0xff00_0000);
        gui.fill(x + 2.0, y + 13.0, x + 2.0 + w as f32, y + 14.0, 0xff00_0000 | color);
    }
    crate::hud::cooldown_veil(gui, &c.stack, x, y);
    if count != 1 {
        let chars = count_text(count, capped);
        let tw = rc_text::width(gui, &chars);
        gui.text(queue, &chars, x + 17.0 - tw as f32, y + 9.0, 0xffff_ffff, true, 0);
    }
}

/// Enchantments of maximum level 1: no Roman numeral.
pub(crate) const SINGLE_LEVEL: [&str; 9] = [
    "aqua_affinity",
    "channeling",
    "flame",
    "infinity",
    "mending",
    "multishot",
    "silk_touch",
    "binding_curse",
    "vanishing_curse",
];

/// Advanced tooltips (F3 + H), also read by the screens outside containers (creative, book).
static ADVANCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn advanced() -> bool {
    ADVANCED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Tooltip lines: coloured name, enchantments, lore (§ 4.7, simplified).
pub(crate) fn tooltip_lines(
    st: &ItemStack,
    it: &HotbarItems<'_>,
    enchantments: &[String],
    lang: &rc_text::Lang,
    advanced: bool,
) -> Vec<Vec<StyledChar>> {
    tooltip_components(st, it, enchantments, advanced, Audience::current())
        .iter()
        .map(|c| rc_text::styled_chars(&rc_text::flatten(c, lang)))
        .collect()
}

/// What a search index (creative inventory, recipe book) was built from, compared whole: a change
/// of any part rebuilds the index, like the game rebuilds its search trees after a language change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SearchIndexKey {
    /// Identity of the translation table (`Lang::generation`): the lines are translated text.
    pub language: u64,
    /// Rebuilds of the indexed list (creative lists, recipe book packets).
    pub listed_content: u64,
    /// Generation of the registries and tags received from the server (0 where unused).
    pub server_data: u64,
}

/// Tooltip lines for a search index (creative, recipe book), like the game:
/// plain text of each line (item in the text → its fallback text), valid § codes
/// removed, no blanks at the edges, lowercase; empty lines discarded. The game builds its search
/// trees with the normal tooltip, never the advanced one (F3+H), and for nobody: the index depends on
/// neither that setting, the player nor the world.
pub(crate) fn tooltip_search_lines(
    st: &ItemStack,
    it: &HotbarItems<'_>,
    enchantments: &[String],
    lang: &rc_text::Lang,
) -> Vec<String> {
    tooltip_components(st, it, enchantments, false, Audience::NOBODY)
        .iter()
        .map(|c| search_line(c, lang))
        .filter(|l| !l.is_empty())
        .collect()
}

fn search_line(c: &Component, lang: &rc_text::Lang) -> String {
    rc_text::strip_codes(&rc_text::plain_string(c, lang)).trim().to_lowercase()
}

#[cfg(test)]
#[test]
fn search_line_indexes_object_fallback() {
    // Item name carrying an `object` component: the search finds "diamond" (fallback
    // text), not the drawn carrier character.
    use rc_proto::nbt::Nbt;
    let s = |v: &str| Nbt::String(v.into());
    let name = rc_text::from_nbt(&Nbt::Compound(vec![
        ("text".into(), s(" §6Épée ")),
        ("extra".into(), Nbt::List(vec![Nbt::Compound(vec![("type".into(), s("object")), ("sprite".into(), s("item/diamond"))])])),
    ]))
    .unwrap();
    assert_eq!(search_line(&name, &rc_text::Lang::default()), "épée [item/diamond]");
}

fn tooltip_components(
    st: &ItemStack,
    it: &HotbarItems<'_>,
    enchantments: &[String],
    advanced: bool,
    audience: Audience,
) -> Vec<Component> {
    use crate::stack::DataComponent;
    use rc_proto::Reader;
    use rc_proto::varint::read_varint;
    let info = usize::try_from(st.item).ok().and_then(|i| it.infos.get(i));
    let view = crate::stack::StackRef { stack: st, info, ids: it.ids, data: it.data, hold: crate::stack::Hold::NONE };
    // Tooltip entirely hidden (`tooltip_display.hide_tooltip`): only the operator
    // warning remains.
    if crate::tooltips::hidden(&view) {
        return crate::tooltips::hidden_lines(&view, audience);
    }
    let mut out = vec![view.display_name()];
    // Map (`maps.md` § 9): in place of the `map_id` component, before the enchantments.
    if let Some(id) = crate::maps::map_id(it.ids, st) {
        let post = view.patch_of(DataComponent::MapPostProcessing).and_then(|b| read_varint(&mut Reader::new(b)).ok());
        let named = view.patch_of(DataComponent::CustomName).is_some();
        out.extend(crate::maps::tooltip(id, post, named, advanced));
    }
    // Potion, enchantments, dye, caption, attributes, unbreakable, advanced lines.
    crate::tooltips::details(&view, enchantments, &SINGLE_LEVEL, advanced, audience, &mut out);
    out
}

/// Result slot of a screen that refuses grouped pickup (crafting, stonecutter,
/// smithing table, cartography table).
fn result_slot(kind: Kind, i: usize, n: usize) -> bool {
    use crate::menu_special::Sp;
    menu::slot_def(kind, i, n).craft_result
        || matches!((kind, i), (Kind::Special(Sp::Cartography), 2) | (Kind::Special(Sp::Stonecutter), 1))
        || matches!((kind, i), (Kind::Special(Sp::Smithing), 3))
}

/// The double click can pick up from this slot (the merchant refuses it everywhere).
fn pick_all_allowed(kind: Kind, i: usize, n: usize) -> bool {
    !matches!(kind, Kind::Special(crate::menu_special::Sp::Merchant)) && !result_slot(kind, i, n)
}

fn may_pickup(kind: Kind, i: usize) -> bool {
    !matches!(kind, Kind::Special(s) if crate::menu_special::locked(s, i))
}

/// Part of the menu the slot belongs to: 0 player inventory (armor and off
/// hand included), 1 result, 2 container or grid.
fn slot_group(kind: Kind, i: usize, n: usize) -> u8 {
    let start = match kind {
        Kind::Player => {
            return if i == 0 {
                1
            } else if i <= 4 {
                2
            } else {
                0
            };
        }
        Kind::Special(s) => crate::menu_special::player_start(s, n),
        _ => n.saturating_sub(36),
    };
    if (start..start + 36).contains(&i) {
        0
    } else if result_slot(kind, i, n) || matches!(kind, Kind::Special(crate::menu_special::Sp::Crafter) if i == 45) {
        1
    } else {
        2
    }
}

/// Item tooltip (§ 4.7) beside the point `at`: 2 px gap under the lines of the name.
pub(crate) fn draw_item_tooltip(
    gui: &mut Gui,
    queue: &wgpu::Queue,
    tooltip: &shared_cache::ItemTooltip,
    at: (i32, i32),
) {
    let style = tooltip.style.as_deref();
    draw_tooltip_ex(gui, queue, &tooltip.lines, tooltip.width, at, tooltip.title_lines, style);
}

/// Text tooltip (screen hints): lines at a pitch of 10, no gap under the first.
pub(crate) fn draw_text_tooltip(
    gui: &mut Gui,
    queue: &wgpu::Queue,
    lines: &[Vec<StyledChar>],
    w: i32,
    mx: i32,
    my: i32,
) {
    draw_tooltip_ex(gui, queue, lines, w, (mx, my), 0, None);
}

/// Tooltip style of a stack (`tooltip_style` component, resource id).
pub(crate) fn tooltip_style(view: &crate::stack::StackRef<'_>) -> Option<String> {
    use rc_proto::Reader;
    let b = view.patch_of(crate::stack::DataComponent::TooltipStyle)?;
    rc_proto::read_str(&mut Reader::new(b), 32767).ok().map(str::to_owned)
}

/// Inner height of the tooltip: 10 per line, −2 at the end; the lines of the item name
/// (`title_lines`, 0 for a plain text) keep their 2 px gap as soon as others follow.
pub(crate) fn tooltip_height(n: usize, title_lines: usize) -> i32 {
    10 * n as i32 + if (1..n).contains(&title_lines) { 0 } else { -2 }
}

/// Background and frame sprites: `tooltip/<path>_background` / `_frame` of the style.
pub(crate) fn tooltip_sprites(style: Option<&str>) -> (String, String) {
    match style {
        None => ("tooltip/background".to_owned(), "tooltip/frame".to_owned()),
        Some(s) => {
            let (ns, path) = s.split_once(':').unwrap_or(("minecraft", s));
            let pre = if ns == "minecraft" { String::new() } else { format!("{ns}:") };
            (format!("{pre}tooltip/{path}_background"), format!("{pre}tooltip/{path}_frame"))
        }
    }
}

/// Common tooltip positioner: text at (+12, −12) from the anchor, folded to the left if it
/// overflows on the right (4 px from the edge at least), raised if it overflows at the bottom.
/// Under the keyboard the tooltip hangs from the focused element instead of the mouse.
pub(crate) fn tooltip_origin((mx, my): (i32, i32), (w, h): (i32, i32), (sw, sh): (i32, i32)) -> (i32, i32) {
    if let Some(rect) = crate::input_mode::focus_rect() {
        return crate::widgets::tooltip_under(rect, (w, h), (sw, sh));
    }
    let mut x = mx + 12;
    let mut y = my - 12;
    if x + w > sw {
        x = (x - 24 - w).max(4);
    }
    if y + h + 3 > sh {
        y = sh - h - 3;
    }
    (x, y)
}

pub(crate) fn draw_tooltip_ex(
    gui: &mut Gui,
    queue: &wgpu::Queue,
    lines: &[Vec<StyledChar>],
    w: i32,
    (mx, my): (i32, i32),
    title_lines: usize,
    style: Option<&str>,
) {
    if lines.is_empty() {
        return;
    }
    let h = tooltip_height(lines.len(), title_lines);
    let (x, y) = tooltip_origin((mx, my), (w, h), (gui.width as i32, gui.height as i32));
    gui.tooltip_layer();
    let r = |v: i32| v as f32;
    let (bg, frame) = tooltip_sprites(style);
    gui.sprite(&bg, r(x - 12), r(y - 12), r(w + 24), r(h + 24), 0xffff_ffff);
    gui.sprite(&frame, r(x - 12), r(y - 12), r(w + 24), r(h + 24), 0xffff_ffff);
    let mut ty = y;
    for (k, l) in lines.iter().enumerate() {
        gui.text(queue, l, r(x), r(ty), 0xffff_ffff, true, 0);
        ty += 10 + if k + 1 == title_lines { 2 } else { 0 };
    }
}

/// Fixture of the search index tests (creative inventory, recipe book): one diamond sword (item 0)
/// and two translation tables holding the same number of keys, English then French.
#[cfg(test)]
pub(crate) struct SwordInTwoLanguages {
    pub data: rc_data::VersionData,
    pub names: Vec<String>,
    pub english: rc_text::Lang,
    pub french: rc_text::Lang,
    infos: Vec<rc_data::ItemInfo>,
    inventory: PlayerInventory,
    ids: crate::stack::ComponentIds,
    env: crate::stack::HudEnv,
}

#[cfg(test)]
impl SwordInTwoLanguages {
    pub fn new(data: rc_data::VersionData) -> Self {
        const ENGLISH: &[u8] = br#"{"item.minecraft.diamond_sword": "Diamond Sword"}"#;
        let french = r#"{"item.minecraft.diamond_sword": "Épée en diamant"}"#;
        let fixture = SwordInTwoLanguages {
            data,
            names: vec!["minecraft:diamond_sword".to_owned()],
            english: rc_text::Lang::load(ENGLISH, None, None),
            french: rc_text::Lang::load(ENGLISH, Some(french.as_bytes()), None),
            infos: vec![rc_data::ItemInfo { name_key: "item.minecraft.diamond_sword".into(), ..Default::default() }],
            inventory: PlayerInventory::default(),
            ids: crate::stack::ComponentIds::default(),
            env: crate::stack::HudEnv::empty(),
        };
        // The case the former key (number of translations) could not tell apart.
        assert_eq!(fixture.english.map.len(), fixture.french.map.len());
        fixture
    }

    pub fn sword() -> ItemStack {
        ItemStack { item: 0, count: 1, added: Vec::new(), removed: Vec::new() }
    }

    pub fn items(&self) -> HotbarItems<'_> {
        HotbarItems {
            inv: &self.inventory,
            ids: &self.ids,
            data: &self.data,
            infos: &self.infos,
            names: &self.names,
            env: &self.env,
            pt: 0.0,
        }
    }
}

#[cfg(test)]
mod click_tests;

#[cfg(test)]
mod tooltip_tests {
    use super::{tooltip_height, tooltip_sprites};

    /// Furnace prediction: fuel = the `cooking_fuel` component (wool yes, stone slab and nether
    /// stem no); the empty bucket is only accepted by the slot.
    #[test]
    fn furnace_fuel_from_component() {
        use crate::menu::Rules;
        use rc_packets::item::ItemStack;
        let data = rc_testdata::version_data().expect("version data missing (extraction)");
        let names = data.registry("minecraft:item").expect("item registry").entries.clone();
        let ids = crate::stack::ComponentIds::new(&data);
        let r = super::ItemRules { infos: &data.items, names: &names, ids: &ids, data: &data };
        let st = |n: &str| {
            let item = names.iter().position(|x| x == &format!("minecraft:{n}")).expect(n) as i32;
            ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() }
        };
        for (n, fuel) in [("white_wool", true), ("oak_slab", true), ("stone_slab", false), ("crimson_stem", false)] {
            assert_eq!(r.is_fuel(&st(n)), fuel, "{n}");
        }
        assert!(!r.is_fuel(&st("bucket")) && r.is_bucket(&st("bucket")));
        // Component removed from the stack: no longer a fuel.
        let mut coal = st("coal");
        coal.removed.push(ids.of("minecraft:cooking_fuel").unwrap());
        assert!(!r.is_fuel(&coal));
    }

    /// A new tick alone keeps the stack copied at the previous rendering (its components are not
    /// copied again) and the buffers; another content replaces the copy.
    #[test]
    fn a_new_tick_keeps_the_memoised_stack() {
        use super::{Cached, reused};
        use rc_packets::item::ItemStack;
        let stack = |count| ItemStack { item: 1, count, added: vec![(1, vec![7u8; 16].into())], removed: Vec::new() };
        let (copy, layers, mut identity) = reused(None, &stack(3));
        let components = copy.added[0].1.as_ptr();
        identity.extend([1, 2, 3]);
        let hold = (crate::stack::Hold::NONE, -1);
        let cached =
            |stack, layers, identity| Some(Cached { stack, tick: 1, hold, layers, identity, key: 0, bar: None });
        let (copy, layers, identity) = reused(cached(copy, layers, identity), &stack(3));
        assert_eq!(copy.added[0].1.as_ptr(), components, "same stack: not copied again");
        assert!(identity.is_empty() && identity.capacity() >= 3, "buffer emptied, not dropped");
        let (copy, ..) = reused(cached(copy, layers, identity), &stack(4));
        assert_eq!(copy, stack(4));
    }

    /// Count texts are those styled afresh, plain or yellow, and made once.
    #[test]
    fn count_texts_are_made_once() {
        use super::count_text;
        for count in [0, 2, 64, 99, -1, i32::MAX] {
            assert_eq!(*count_text(count, false), *crate::gui::plain(&count.to_string()));
            assert_eq!(*count_text(count, true), *crate::gui::plain(&format!("§e{count}")));
        }
        assert!(std::rc::Rc::ptr_eq(&count_text(64, false), &count_text(64, false)));
        // More counts than kept: the text asked for is still the right one.
        for count in 0..1000 {
            assert_eq!(count_text(count, false).len(), count.to_string().len());
        }
    }

    #[test]
    fn heights_match_reference() {
        // Item: 1 line = 8, then 10 per line (the 2 px gap is in the drawing).
        assert_eq!(tooltip_height(1, 1), 8);
        assert_eq!(tooltip_height(2, 1), 20);
        assert_eq!(tooltip_height(4, 1), 40);
        // Name folded in two: no gap when nothing follows it.
        assert_eq!(tooltip_height(2, 2), 18);
        assert_eq!(tooltip_height(3, 2), 30);
        // Text: 10 per line minus 2.
        assert_eq!(tooltip_height(1, 0), 8);
        assert_eq!(tooltip_height(3, 0), 28);
    }

    #[test]
    fn pick_all_groups() {
        use super::{Kind, pick_all_allowed, slot_group};
        use crate::menu_special::Sp;
        // Inventory: result, grid, then armor + main inventory + hotbar + off hand together.
        assert_eq!([0, 3, 5, 9, 44, 45].map(|i| slot_group(Kind::Player, i, 46)), [1, 2, 0, 0, 0, 0]);
        assert!(!pick_all_allowed(Kind::Player, 0, 46) && pick_all_allowed(Kind::Player, 9, 46));
        // Single chest: 27 container slots then 36 of the player.
        assert_eq!([0, 26, 27, 62].map(|i| slot_group(Kind::Chest(3), i, 63)), [2, 2, 0, 0]);
        // Merchant: never; stonecutter: not the result.
        assert!(!pick_all_allowed(Kind::Special(Sp::Merchant), 10, 39));
        assert!(!pick_all_allowed(Kind::Special(Sp::Stonecutter), 1, 38));
        assert!(pick_all_allowed(Kind::Special(Sp::Stonecutter), 0, 38));
    }

    #[test]
    fn style_sprites() {
        assert_eq!(tooltip_sprites(None).0, "tooltip/background");
        assert_eq!(
            tooltip_sprites(Some("minecraft:fancy")),
            ("tooltip/fancy_background".into(), "tooltip/fancy_frame".into())
        );
        assert_eq!(tooltip_sprites(Some("fancy")).1, "tooltip/fancy_frame");
        assert_eq!(tooltip_sprites(Some("pack:a/b")).0, "pack:tooltip/a/b_background");
    }
}
