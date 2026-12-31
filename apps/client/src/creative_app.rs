//! Wiring of the creative inventory into the application (`creative-inventory.md` § 1):
//! opening in place of the inventory in instant-build mode, mode switches, input.

use rc_data::CreativeKind;
use winit::event::{ElementState, WindowEvent};
use winit::keyboard::KeyCode;

use rc_packets::item::ItemStack;

use crate::App;
use crate::creative::{Params, Received};
use crate::creative_screen::{CreativeScreen, Hit, Release, SearchNames};
use crate::hotbars::HotbarSources;
use crate::screens::{FocusKey, ScreenButton};

/// Shift + click on slot `i` of the hotbar in a grid tab: the slot is cleared, by the left and right
/// buttons only, like every click handled by the menu.
pub(crate) fn hotbar_shift_click(menu: &mut [Option<ItemStack>], i: usize, button: u8) {
    if button < 2 {
        menu[i] = None;
    }
}

impl App {
    /// Infinite materials ("instant build" ability).
    pub(crate) fn instabuild(&self) -> bool {
        self.world_sounds.instabuild
    }

    /// The operator tab is shown (§ 3.3).
    fn operator_items(&self) -> bool {
        self.options.b("operatorItemsTab") && self.instabuild() && self.debug.op_level >= 2
    }

    pub(crate) fn creative_params(&self) -> Params {
        Params {
            features: self.exact.features.clone(),
            permission: self.operator_items(),
            generation: self.creative_rec.generation,
        }
    }

    /// Inventory key: creative screen with infinite materials, otherwise survival inventory.
    pub(crate) fn open_inventory(&mut self) {
        if self.instabuild() {
            self.open_creative();
        } else {
            self.screens.show();
        }
    }

    pub(crate) fn open_creative(&mut self) {
        self.screens.hide();
        self.screens.clicks = Default::default();
        self.screens.focus = None;
        crate::input_mode::mouse();
        let rows = self.hotbar_rows();
        let params = self.creative_params();
        self.creative_ui.open_remembered_tab(&self.data, &self.creative_rec, params, &rows);
    }

    /// Closing: `container_close` (window 0); the carried item disappears (§ 14, point 3).
    pub(crate) fn close_creative(&mut self) {
        if !self.creative_ui.open {
            return;
        }
        let _ = self.session.link.send_container_close(0);
        self.bundle_close();
        self.creative_ui.open = false;
        self.creative_ui.bar_drag = false;
        self.inventory.carried = None;
        self.mouse_to_game();
    }

    /// Window resized: the open screen is laid out again like the game's (`bundle::screen_init`);
    /// the creative screen reloads its grid at the same row (saved hotbars read again) and sets its
    /// search text again (cursor at the end, no selection).
    pub(crate) fn screen_resized(&mut self) {
        self.bed.leave_focused = false;
        if !(self.screens.open || self.creative_ui.open) {
            return;
        }
        self.bundle_resize();
        if self.creative_ui.open {
            let rows = self.hotbar_rows();
            self.creative_ui.laid_out_again(&self.data, &rows);
        }
    }

    /// Tick: survival ↔ creative switch according to the abilities, rebuilding of the lists (§ 1, § 3.1).
    pub(crate) fn creative_tick(&mut self) {
        self.creative_ui.drops = (self.creative_ui.drops - 1).max(0);
        if let Some(spec) = rc_data::env_str!("RUSTCRAFT_HOTBARTEST") {
            self.hotbar_test(spec);
        }
        if self.creative_ui.open {
            if !self.instabuild() {
                self.creative_ui.open = false;
                self.inventory.carried = None;
                self.screens.show();
                return;
            }
            self.update_creative_lists();
            if self.creative_ui.test.1 {
                self.creative_clicks_test();
            }
        } else if self.screens.open && self.inventory.container.is_none() && self.instabuild() {
            self.open_creative();
        }
        if let Some(spec) = rc_data::env_str!("RUSTCRAFT_CREATIVETEST") {
            self.creative_test(spec);
        }
    }

    /// Keyboard-less demo: `RUSTCRAFT_CREATIVETEST=<tab>[:<search>]` opens the creative screen
    /// on the named tab (`minecraft:combat`, `search:diamond`…) after connecting.
    fn creative_test(&mut self, spec: &str) {
        if !self.positioned || self.creative_ui.open || self.creative_ui.test.1 {
            return;
        }
        self.creative_ui.test.0 += 1;
        if self.creative_ui.test.0 < 200 || !self.instabuild() {
            return;
        }
        self.creative_ui.test.1 = true;
        self.open_creative();
        let (tab, query) = spec.split_once(':').map_or((spec, ""), |(a, b)| (a, b));
        let name = if tab.contains(':') { tab.to_owned() } else { format!("minecraft:{tab}") };
        let rows = self.hotbar_rows();
        if let Some(k) = self.data.creative.tabs.iter().position(|t| t.name == name) {
            self.creative_ui.select(&self.data, k, &rows);
        }
        if !query.is_empty() {
            self.creative_ui.search.insert(query);
            self.creative_search_changed();
        }
    }

    /// Hotbar demo: `RUSTCRAFT_HOTBARTEST=c3,x3` (save then load of
    /// hotbar 3), one action every 40 ticks after connecting.
    fn hotbar_test(&mut self, spec: &str) {
        if !self.positioned {
            return;
        }
        self.creative_ui.test.2 += 1;
        let t = self.creative_ui.test.2;
        if t < 240 || !t.is_multiple_of(40) {
            return;
        }
        let Some(step) = spec.split(',').nth((t / 40 - 6) as usize) else { return };
        let (k, d) = step.split_at(1);
        let Ok(i) = d.parse::<usize>() else { return };
        let key = if k == "c" {
            crate::keys::SAVE_TOOLBAR
        } else if k == "x" {
            crate::keys::LOAD_TOOLBAR
        } else {
            return;
        };
        if k == "x" {
            // Hotbar emptied first to see the loading.
            for c in 36..45 {
                self.inventory.menu[c] = None;
                self.send_slot(c as i16, None);
            }
        }
        self.binds.force(key, true);
        eprintln!("hotbar demo: {step} → {}", self.hotbar_activator(i.saturating_sub(1)));
        self.binds.force(key, false);
    }

    /// Demo clicks: `RUSTCRAFT_CREATIVECLICKS=g3:0:0,m36:0:0,o:0:0,t:0:1`
    /// (grid, menu slot 0, outside the image, trash), one every 10 ticks after opening.
    fn creative_clicks_test(&mut self) {
        let Some(spec) = rc_data::env_str!("RUSTCRAFT_CREATIVECLICKS") else { return };
        self.creative_ui.test.3 += 1;
        let t = self.creative_ui.test.3;
        if !t.is_multiple_of(10) {
            return;
        }
        let Some(step) = spec.split(',').nth((t / 10 - 1) as usize) else { return };
        let v: Vec<&str> = step.split(':').collect();
        let [h, b, m] = v[..] else { return };
        let (Ok(b), Ok(m)) = (b.parse::<u8>(), m.parse::<i32>()) else { return };
        let hit = match h.split_at(1) {
            ("g", i) => i.parse().ok().map(Hit::Grid),
            ("m", i) => i.parse().ok().map(Hit::Menu),
            ("t", _) => Some(Hit::Trash),
            _ => None,
        };
        eprintln!("creative demo: {hit:?} button {b} mode {m}");
        self.creative_click(hit, hit.is_none(), b, m);
        eprintln!(
            "  carried {:?}, hotbar {:?}",
            self.inventory.carried.as_ref().map(|c| (c.item, c.count)),
            self.inventory.menu[36..45].iter().map(|s| s.as_ref().map(|c| (c.item, c.count))).collect::<Vec<_>>()
        );
    }

    /// Runs `f` on the creative screen with what its search index is made from (nothing before the
    /// window exists).
    fn with_search_names(
        &mut self,
        f: impl FnOnce(&mut CreativeScreen, &rc_data::VersionData, &Received, Option<&SearchNames<'_>>),
    ) {
        let env = self.hud_env();
        let names = self.renderer.as_ref().map(|r| SearchNames {
            lang: &r.gui.lang,
            items: crate::hud::HotbarItems {
                inv: &self.inventory,
                ids: &self.component_ids,
                data: &self.data,
                infos: &self.data.items,
                names: &self.item_names,
                env: &env,
                pt: 0.0,
            },
            enchantments: &self.screens.hasher.enchantments,
        });
        f(&mut self.creative_ui, &self.data, &self.creative_rec, names.as_ref());
    }

    fn creative_search_changed(&mut self) {
        self.with_search_names(|screen, data, rec, names| {
            if let Some(n) = names {
                screen.ensure_index(n.lang, &n.items, n.enchantments, rec);
            }
            screen.search_changed(data);
        });
    }

    /// Input while the creative screen is open; false if the event must continue its course.
    pub(crate) fn creative_event(&mut self, e: &WindowEvent) -> bool {
        // Text validated by the IME: typing in the search (search tab only).
        if let Some(t) = crate::ime::commit(e) {
            if self.creative_ui.kind(&self.data) != CreativeKind::Search {
                return false;
            }
            let before = self.creative_ui.search.text.clone();
            if let Some(t) = crate::widgets::chat_typed(t) {
                self.creative_ui.search.insert(&t);
            }
            if self.creative_ui.search.text != before {
                self.creative_search_changed();
            }
            return true;
        }
        match e {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((position.x, position.y));
                if let (Some(r), Some(m)) = (&self.renderer, self.gui_mouse()) {
                    self.creative_ui.bar_motion(&r.gui, m);
                    // Over a slot or with a stack on the cursor, the motion is the slots'.
                    if self.creative_ui.search_drag
                        && self.inventory.carried.is_none()
                        && self.creative_ui.hovered(&r.gui, &self.data, m).is_none()
                    {
                        self.creative_ui.search_motion(crate::creative_screen::origin(&r.gui), m);
                    }
                    self.creative_motion(m);
                }
                false
            }
            // The hovered bundle first (like the container screens), then the grid's scrolling.
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = crate::keys::wheel_offsets(delta);
                if !self.bundle_wheel(x, y) {
                    self.creative_ui.wheel(&self.data, y);
                }
                true
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let Some(b) = crate::keys::mouse_index(*button) else { return true };
                let (Some(r), Some(m)) = (&self.renderer, self.gui_mouse()) else { return true };
                self.creative_ui.search_drag = false;
                if *state == ElementState::Pressed {
                    if b == 0
                        && let Some(k) = self.creative_ui.tab_at(&r.gui, &self.data, m)
                    {
                        self.creative_select(k);
                        return true;
                    }
                    if b == 0 && self.creative_ui.bar_press(&r.gui, &self.data, m) {
                        return true;
                    }
                    let corner = crate::creative_screen::origin(&r.gui);
                    let (shift, double) = (self.mods.shift_key(), self.screens.clicks.quick);
                    if b == 0
                        && self.creative_ui.kind(&self.data) == CreativeKind::Search
                        && self.creative_ui.search_press(corner, m, shift, double)
                    {
                        return true;
                    }
                    self.creative_press(b, m);
                } else {
                    self.creative_ui.bar_drag &= b != 0;
                    // Whatever was pressed, the search takes the focus back.
                    if b == 0 && !self.creative_ui.outside(&r.gui, &self.data, m) {
                        self.creative_ui.editing = true;
                    }
                    self.creative_release(b, m);
                }
                true
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return true;
                }
                let Some(k) = crate::widgets::edit_key(event, self.mods) else { return true };
                let search = self.creative_ui.typing(&self.data);
                if k == KeyCode::Escape {
                    self.close_creative();
                    return true;
                }
                if !search {
                    // Game keys (close, chat, drop, digits): physical code, even
                    // with Ctrl (Ctrl + Drop drops the whole stack).
                    let Some(k) = crate::widgets::physical_key(event) else { return true };
                    let inp = crate::keys::Input::Key(k);
                    if self.binds.is(crate::keys::INVENTORY, inp) {
                        self.close_creative();
                        return true;
                    }
                    // "Chat" key: search tab, typing ignored (§ 4.3).
                    let searching = self.creative_ui.kind(&self.data) == CreativeKind::Search;
                    if !searching && self.binds.is(crate::keys::CHAT, inp) {
                        if let Some(s) = self.data.creative.tabs.iter().position(|t| t.kind == CreativeKind::Search) {
                            self.creative_show(s);
                            self.creative_ui.editing = true;
                        }
                        return true;
                    }
                    self.creative_key(k);
                    return true;
                }
                if self.creative_search_key(k) {
                    return true;
                }
                let (_, changed) = self.creative_ui.search.key(k, self.mods);
                let mut changed = changed;
                if let Some(t) = crate::widgets::typed_text(event, self.mods).and_then(crate::widgets::chat_typed) {
                    let before = self.creative_ui.search.text.clone();
                    self.creative_ui.search.insert(&t);
                    changed |= self.creative_ui.search.text != before;
                }
                if changed {
                    self.creative_search_changed();
                }
                true
            }
            _ => false,
        }
    }

    /// Tab `k` clicked, or reached by the keyboard; nothing if it is already shown.
    pub(crate) fn creative_select(&mut self, k: usize) {
        if self.creative_ui.tab != k {
            self.play_ui(crate::widgets::CLICK_SOUND, 1.0);
            self.creative_show(k);
        }
    }

    fn creative_show(&mut self, k: usize) {
        let rows = self.hotbar_rows();
        self.creative_ui.select(&self.data, k, &rows);
        if self.creative_ui.kind(&self.data) == CreativeKind::Search {
            self.creative_search_changed();
        }
    }

    // --- Creative clicks (§ 7): local prediction then `set_creative_mode_slot`. ---

    fn creative_rules(&self) -> crate::screens::ItemRules<'_> {
        crate::screens::ItemRules {
            infos: &self.data.items,
            names: &self.item_names,
            ids: &self.component_ids,
            data: &self.data,
        }
    }

    pub(crate) fn max_stack(&self, s: &ItemStack) -> i32 {
        crate::menu::Rules::max_stack(&self.creative_rules(), s)
    }

    /// Locked paper (`creative_slot_lock`): cannot be taken (§ 3.4).
    fn locked(&self, s: &ItemStack) -> bool {
        crate::stack::component_type_id(&self.data, "minecraft:creative_slot_lock")
            .is_some_and(|id| s.added.iter().any(|c| c.0 == id))
    }

    fn send_slot(&self, slot: i16, s: Option<&ItemStack>) {
        if self.instabuild() {
            if rc_data::env_flag!("RUSTCRAFT_INVLOG") {
                eprintln!("creative: slot {slot} ← {s:?}");
            }
            let _ = self.session.link.send_set_creative_slot(slot, s);
        }
    }

    /// Drop (slot −1) if the local limiter allows it (§ 7.1).
    fn creative_throw(&mut self, s: ItemStack) {
        if self.creative_ui.drops < 1280 && self.instabuild() {
            self.send_slot(-1, Some(&s));
            self.creative_ui.drops += 20;
        }
    }

    /// Menu 0 broadcast: one packet per changed slot (§ 7.1).
    fn creative_broadcast(&self, before: &[Option<ItemStack>]) {
        for i in crate::menu::changed(before, &self.inventory.menu) {
            if (1..46).contains(&i) {
                self.send_slot(i as i16, self.inventory.menu[i].as_ref());
            }
        }
    }

    fn with_count(s: &ItemStack, n: i32) -> ItemStack {
        ItemStack { count: n, ..s.clone() }
    }

    fn carried_minus_one(&mut self) {
        if let Some(c) = &mut self.inventory.carried {
            c.count -= 1;
            if c.count <= 0 {
                self.inventory.carried = None;
            }
        }
    }

    /// Logical click on the player's menu 0 (survival logic, creative mode for cloning).
    fn menu_click(&mut self, slot: i16, button: i8, mode: i32) {
        let rules = crate::screens::ItemRules {
            infos: &self.data.items,
            names: &self.item_names,
            ids: &self.component_ids,
            data: &self.data,
        };
        let inv = &mut self.inventory;
        let mut m = crate::menu::Menu {
            kind: crate::menu::Kind::Player,
            slots: &mut inv.menu,
            carried: &mut inv.carried,
            rules: &rules,
            creative: true,
            trade: None,
            disabled: 0,
        };
        let mut hotbar = |b: i8| match b {
            0..=8 => Some(36 + b as usize),
            40 => Some(45),
            _ => None,
        };
        m.click(slot, button, mode, &mut hotbar);
    }

    /// Click translated into (target slot, button, mode) (§ 7.2, § 7.3).
    pub(crate) fn creative_click(&mut self, hit: Option<Hit>, outside: bool, button: u8, mode: i32) {
        let before = self.inventory.menu.clone();
        let inventory_tab = self.creative_ui.kind(&self.data) == CreativeKind::Inventory;
        let names = &self.item_names;
        let is_bundle = |s: &ItemStack| {
            usize::try_from(s.item).ok().and_then(|i| names.get(i)).is_some_and(|n| crate::bundle::is_bundle_name(n))
        };
        if let Some(index) = unselect_creative(&self.creative_ui, &self.inventory.menu, hit, mode, inventory_tab, is_bundle) {
            let _ = self.session.link.send_bundle_item_selected(index, -1);
        }
        match hit {
            None => {
                if !outside {
                    return;
                }
                let Some(c) = self.inventory.carried.clone() else { return };
                let n = thrown_outside(inventory_tab, button, mode, c.count);
                if n > 0 {
                    self.inventory.carried = (c.count > n).then(|| Self::with_count(&c, c.count - n));
                    self.creative_throw(Self::with_count(&c, n));
                }
                return;
            }
            Some(Hit::Trash) => {
                if mode == 1 {
                    for i in 0..self.inventory.menu.len() {
                        self.inventory.menu[i] = None;
                        self.send_slot(i as i16, None);
                    }
                } else {
                    self.inventory.carried = None;
                }
                return;
            }
            Some(Hit::Grid(i)) => {
                let st = self.creative_ui.click_grid(i);
                if st.as_ref().is_some_and(|s| self.locked(s)) {
                    return;
                }
                let max = |s: &ItemStack| self.max_stack(s);
                match (mode, st) {
                    (2, Some(s)) => {
                        let t = if button == 40 { 45 } else { 36 + usize::from(button.min(8)) };
                        self.inventory.menu[t] = Some(Self::with_count(&s, max(&s)));
                    }
                    (3, Some(s)) if self.inventory.carried.is_none() => {
                        self.inventory.carried = Some(Self::with_count(&s, max(&s)));
                    }
                    (4, Some(s)) => {
                        let n = if button == 1 { max(&s) } else { 1 };
                        self.creative_throw(Self::with_count(&s, n));
                    }
                    (0 | 1, st) => {
                        let shift = mode == 1;
                        let same =
                            matches!((&self.inventory.carried, &st), (Some(c), Some(s)) if crate::creative::same(c, s));
                        if same {
                            let m = max(st.as_ref().expect("same stack"));
                            if button == 0 {
                                if let Some(c) = &mut self.inventory.carried {
                                    c.count = if shift { m } else { (c.count + 1).min(m) };
                                }
                            } else {
                                self.carried_minus_one();
                            }
                        } else if let (None, Some(s)) = (&self.inventory.carried, &st) {
                            let n = if shift { max(s) } else { s.count };
                            self.inventory.carried = Some(Self::with_count(s, n));
                        } else if button == 0 {
                            self.inventory.carried = None;
                        } else {
                            self.carried_minus_one();
                        }
                    }
                    _ => {}
                }
            }
            Some(Hit::Menu(i)) => {
                if mode == 4 {
                    // Thrown with an item held too, unlike in the container screens.
                    if let Some(s) = self.inventory.menu[i].clone() {
                        let n = if button == 1 { if inventory_tab { self.max_stack(&s) } else { s.count } } else { 1 }
                            .min(s.count);
                        self.inventory.menu[i] = (s.count > n).then(|| Self::with_count(&s, s.count - n));
                        self.creative_throw(Self::with_count(&s, n));
                    }
                } else if mode == 6 && !inventory_tab {
                    // A grid tab only has the hotbar: nothing is gathered from the rest.
                    let rest = self.inventory.menu[..36].iter_mut().map(Option::take).collect::<Vec<_>>();
                    let off_hand = self.inventory.menu[45].take();
                    self.menu_click(i as i16, 0, 6);
                    self.inventory.menu[45] = off_hand;
                    for (slot, st) in self.inventory.menu.iter_mut().zip(rest) {
                        *slot = st;
                    }
                } else if mode == 1 && !inventory_tab {
                    hotbar_shift_click(&mut self.inventory.menu, i, button);
                } else {
                    self.menu_click(i as i16, button as i8, mode);
                }
            }
        }
        self.creative_broadcast(&before);
    }

    /// End of a drag over menu 0 slots (§ 6.5, § 7.2).
    fn creative_drag_end(&mut self, slots: &[usize], kind: u8) {
        let before = self.inventory.menu.clone();
        let rules = crate::screens::ItemRules {
            infos: &self.data.items,
            names: &self.item_names,
            ids: &self.component_ids,
            data: &self.data,
        };
        let inv = &mut self.inventory;
        let mut m = crate::menu::Menu {
            kind: crate::menu::Kind::Player,
            slots: &mut inv.menu,
            carried: &mut inv.carried,
            rules: &rules,
            creative: true,
            trade: None,
            disabled: 0,
        };
        m.drag_end(slots, kind);
        if self.creative_ui.kind(&self.data) == CreativeKind::Inventory {
            self.creative_broadcast(&before);
        } else {
            for i in 36..45 {
                self.send_slot(i as i16, self.inventory.menu[i].as_ref());
            }
        }
    }

    fn creative_press(&mut self, index: u8, m: (f32, f32)) {
        let input = crate::keys::Input::Mouse(index);
        let swaps = self.binds.screen_swaps(input);
        let button = ScreenButton { index, picks: self.binds.is(crate::keys::PICK, input), swaps: &swaps };
        self.creative_press_with(button, m, self.screens.clicks.quick);
    }

    fn creative_press_with(&mut self, button: ScreenButton<'_>, m: (f32, f32), quick: bool) {
        let Some(r) = &self.renderer else { return };
        let ScreenButton { index, swaps, .. } = button;
        let hit = self.creative_ui.hovered(&r.gui, &self.data, m);
        let outside = self.creative_ui.outside(&r.gui, &self.data, m);
        let (holds, shift) = (self.inventory.carried.is_some(), self.mods.shift_key());
        if let Some(mode) = self.creative_ui.press_at(button, (hit, outside), holds, shift, quick) {
            self.creative_mouse_click(hit, outside, button.number() as u8, mode);
        } else if index > 1 && !button.picks && !holds && hit.is_some() {
            // Neither a click nor a clone: like the hotbar keys bound to this button.
            for &to in swaps {
                self.creative_click(hit, false, to as u8, 2);
            }
        }
    }

    /// A click of the mouse; the stack of a Shift-click is kept for a Shift + double click.
    fn creative_mouse_click(&mut self, hit: Option<Hit>, outside: bool, button: u8, mode: i32) {
        if mode == 1 {
            self.creative_ui.last_quick_moved = self.creative_stack(hit);
        }
        self.creative_click(hit, outside, button, mode);
    }

    /// Stack of a slot under the mouse.
    fn creative_stack(&self, hit: Option<Hit>) -> Option<ItemStack> {
        self.creative_ui.stack_at(&self.inventory, hit?)
    }

    /// Double click ending on slot `i` of the inventory: the stack on the cursor is filled from the
    /// slots of the tab; with Shift, every slot of the tab that holds the same stack as the one last
    /// Shift-clicked is Shift-clicked too.
    fn creative_double_click(&mut self, i: usize) {
        if !self.mods.shift_key() {
            return self.creative_click(Some(Hit::Menu(i)), false, 0, 6);
        }
        let Some(last) = self.creative_ui.last_quick_moved.clone() else { return };
        let inventory_tab = self.creative_ui.kind(&self.data) == CreativeKind::Inventory;
        for t in if inventory_tab { 5..46 } else { 36..45 } {
            // Read again at each slot: the previous Shift-clicks move the stacks.
            if self.inventory.menu[t].as_ref().is_some_and(|s| crate::creative::same(s, &last)) {
                self.creative_click(Some(Hit::Menu(t)), false, 0, 1);
            }
        }
    }

    fn creative_release(&mut self, index: u8, m: (f32, f32)) {
        let picks = self.binds.is(crate::keys::PICK, crate::keys::Input::Mouse(index));
        // Any press since undoes the double click, even one that a tab or the scroll bar took.
        self.creative_ui.double &= self.screens.clicks.quick;
        self.creative_release_with(ScreenButton { index, picks, swaps: &[] }, Some(m));
    }

    fn creative_release_with(&mut self, button: ScreenButton<'_>, m: Option<(f32, f32)>) {
        let Some(r) = &self.renderer else { return };
        let hit = m.and_then(|m| self.creative_ui.hovered(&r.gui, &self.data, m));
        let outside = m.is_some_and(|m| self.creative_ui.outside(&r.gui, &self.data, m));
        let (holds, shift) = (self.inventory.carried.is_some(), self.mods.shift_key());
        match self.creative_ui.release_at(button, (hit, outside), holds, shift) {
            Release::Nothing => {}
            Release::Click(mode) => self.creative_mouse_click(hit, outside, button.number() as u8, mode),
            Release::Gather(i) => self.creative_double_click(i),
            Release::Drag(slots) => self.creative_drag_end(&slots, button.index.min(2)),
        }
    }

    /// Key pressed with the keyboard on the slot in the middle of which `m` is: Enter and Space act
    /// like a button of the mouse there (`Screens::focus_press`), any other key only continues a drag.
    pub(crate) fn creative_focus_press(&mut self, k: FocusKey, slot: usize, m: (f32, f32)) {
        let quick = self.screens.double_press(k, Some(slot), std::time::Instant::now());
        if crate::widgets::selection_key(k.code) && !k.repeat {
            self.creative_press_with(key_button(k.ctrl, k.alt), m, quick);
        }
        if !quick {
            self.creative_motion(m);
        }
    }

    /// Enter or Space comes up there; the end of a drag does not depend on the keys held with it.
    pub(crate) fn creative_focus_release(&mut self, m: Option<(f32, f32)>) {
        let dragged = self.creative_ui.drag.as_ref().map(|d| d.0);
        let button = dragged.map_or_else(|| key_button(self.mods.control_key(), false), |b| key_button(b == 1, b == 2));
        self.creative_release_with(button, m);
    }

    fn creative_motion(&mut self, m: (f32, f32)) {
        let Some(r) = &self.renderer else { return };
        let Some(Hit::Menu(i)) = self.creative_ui.hovered(&r.gui, &self.data, m) else { return };
        let Some((b, slots)) = &self.creative_ui.drag else { return };
        if slots.contains(&i) {
            return;
        }
        let (kind, taken) = (b.min(&2).to_owned(), slots.len());
        let rules = self.creative_rules();
        let mut carried = self.inventory.carried.clone();
        let mut menu = self.inventory.menu.clone();
        let mm = crate::menu::Menu {
            kind: crate::menu::Kind::Player,
            slots: &mut menu,
            carried: &mut carried,
            rules: &rules,
            creative: true,
            trade: None,
            disabled: 0,
        };
        if mm.drag_accepts(i, kind, taken, true)
            && let Some((_, s)) = &mut self.creative_ui.drag
        {
            s.push(i);
        }
    }

    /// Keys while hovering outside the search: 1-9 / F swap, Q drops (Ctrl: whole stack), "Pick
    /// Block" clones.
    fn creative_key(&mut self, k: KeyCode) {
        // The second step sees the slots as the first one left them.
        for keys in self.screen_key_actions(k).steps() {
            self.screen_key_step(&keys);
        }
    }

    pub(crate) fn creative_key_step(&mut self, m: (f32, f32), keys: &crate::keys::ScreenKeys) {
        let Some(r) = &self.renderer else { return };
        let Some(hit) = self.creative_ui.hovered(&r.gui, &self.data, m) else { return };
        if let Some((button, mode)) = self.creative_ui.key_on(&self.inventory, hit, keys) {
            self.creative_click(Some(hit), false, button as u8, mode);
        }
    }

    /// Search tab: a digit key bound to a swap does it first if the hovered slot is not an
    /// empty grid slot (§ 4.3); true if the keystroke is consumed.
    fn creative_search_key(&mut self, k: KeyCode) -> bool {
        let Some(to) = self.binds.search_swap(k) else { return false };
        let (Some(m), Some(r)) = (self.acting_mouse(), &self.renderer) else { return false };
        let Some(hit) = self.creative_ui.hovered(&r.gui, &self.data, m) else { return false };
        let empty_grid = matches!(hit, Hit::Grid(i) if self.creative_ui.grid_stack(i).is_none());
        if empty_grid || self.inventory.carried.is_some() {
            return false;
        }
        self.creative_click(Some(hit), false, to as u8, 2);
        true
    }

    // --- Saved hotbars (§ 8). ---

    fn key_text(&self, option: &str) -> String {
        hotbar_sources(&self.data, &self.creative_rec, &self.options, self.renderer.as_ref()).key_text(option)
    }

    /// Contents of the hotbars tab: 9 rows of 9 (§ 3.4).
    fn hotbar_rows(&mut self) -> Vec<Option<ItemStack>> {
        let sources = hotbar_sources(&self.data, &self.creative_rec, &self.options, self.renderer.as_ref());
        if crate::hotbars::rows_on_demand() {
            self.hotbars.kept_tab_rows(&sources).to_vec()
        } else {
            self.hotbars.make_tab_rows(&sources)
        }
    }

    /// Tick of the open creative screen: lists rebuilt if their parameters changed (§ 3.1), the
    /// hotbars tab showing the saved rows. The rows are made only when that tab shows them or the
    /// lists are rebuilt, and are kept while what they read stays.
    fn update_creative_lists(&mut self) {
        let up_to_date = built_for(
            self.creative_ui.lists.params.as_ref(),
            &self.exact.features,
            self.operator_items(),
            self.creative_rec.generation,
        );
        if !crate::hotbars::rows_on_demand() {
            let rows = self.hotbar_rows();
            if !up_to_date {
                self.rebuild_creative_lists(&rows);
            }
            if self.creative_ui.kind(&self.data) == CreativeKind::Hotbar {
                self.creative_ui.show_stacks(&rows);
            }
            return;
        }
        if !up_to_date {
            let rows = self.hotbar_rows();
            self.rebuild_creative_lists(&rows);
        }
        if self.creative_ui.kind(&self.data) == CreativeKind::Hotbar {
            let sources = hotbar_sources(&self.data, &self.creative_rec, &self.options, self.renderer.as_ref());
            self.creative_ui.show_stacks(self.hotbars.kept_tab_rows(&sources));
        }
    }

    fn rebuild_creative_lists(&mut self, rows: &[Option<ItemStack>]) {
        let params = self.creative_params();
        self.with_search_names(|screen, data, rec, names| screen.update_lists(data, rec, params, rows, names));
    }

    /// Hotbar slot key in game (§ 8.1): X + digit loads, C + digit saves;
    /// true if the key was used.
    pub(crate) fn hotbar_activator(&mut self, i: usize) -> bool {
        if !self.instabuild() || self.env.game_mode == 3 {
            return false;
        }
        if self.binds.down(crate::keys::LOAD_TOOLBAR) {
            let sources = hotbar_sources(&self.data, &self.creative_rec, &self.options, self.renderer.as_ref());
            let row = self.hotbars.row(i, &sources.names());
            for (c, s) in row.into_iter().enumerate() {
                self.inventory.menu[36 + c] = s;
                self.send_slot(36 + c as i16, self.inventory.menu[36 + c].as_ref());
            }
            return true;
        }
        if self.binds.down(crate::keys::SAVE_TOOLBAR) {
            let row: Vec<Option<ItemStack>> = self.inventory.menu[36..45].to_vec();
            let sources = hotbar_sources(&self.data, &self.creative_rec, &self.options, self.renderer.as_ref());
            // Like the game, a file that cannot be written is only logged: the row is kept for the
            // session and the message below is shown all the same.
            if let Err(e) = self.hotbars.save(i, &row, &sources.names()) {
                eprintln!("hotbar.nbt: {e}");
            }
            let msg = rc_text::Component::translate(
                "inventory.hotbarSaved",
                vec![
                    rc_text::Arg::Text(self.key_text("key.loadToolbarActivator")),
                    rc_text::Arg::Text(self.key_text(&format!("key.hotbar.{}", i + 1))),
                ],
            );
            self.chat.action_bar(msg);
            return true;
        }
        false
    }
}

/// Button of the mouse Enter and Space stand for on a slot: Ctrl gives the right one, Alt the copy.
fn key_button(ctrl: bool, alt: bool) -> ScreenButton<'static> {
    let index = if alt { 2 } else { u8::from(ctrl) };
    ScreenButton { index, picks: alt, swaps: &[] }
}

/// The lists were built with these parameters: [`crate::creative::CreativeLists::is_built_for`]
/// on borrowed ones, for the check made on every tick of the open screen.
fn built_for(built: Option<&Params>, features: &[String], permission: bool, generation: u64) -> bool {
    built.is_some_and(|Params { features: f, permission: p, generation: g }| {
        f == features && *p == permission && *g == generation
    })
}

/// What the saved hotbars read from the application. Takes the fields one by one, not the
/// application, so that its hotbars stay free to borrow beside it.
fn hotbar_sources<'a>(
    data: &'a rc_data::VersionData,
    received: &'a crate::creative::Received,
    options: &'a crate::options::Options,
    renderer: Option<&'a crate::render::Renderer>,
) -> HotbarSources<'a> {
    HotbarSources {
        data,
        received,
        options,
        language: renderer.map(|r| &*r.gui.lang),
        indexed: crate::item_ids::indexed_name_lookups(),
    }
}

/// Bundle moved quickly or swapped in the creative screen (mode 1 or 2): its stack forgets its
/// chosen item and −1 is announced before the click, with the slot's index in the creative screen
/// (returned), like the container screens (`bundle::unselect_before_click`).
pub(crate) fn unselect_creative(
    ui: &crate::creative_screen::CreativeScreen,
    menu: &[Option<ItemStack>],
    hit: Option<Hit>,
    mode: i32,
    inventory_tab: bool,
    is_bundle: impl Fn(&ItemStack) -> bool,
) -> Option<i32> {
    let h = hit?;
    let index = creative_slot_index(h, inventory_tab)?;
    let st = match h {
        Hit::Grid(i) => ui.grid_stack(i),
        Hit::Menu(i) => menu.get(i).and_then(Option::as_ref),
        Hit::Trash => None,
    };
    crate::bundle::unselect_on_click(mode, ui.stack_key(h), st.is_some_and(is_bundle)).then_some(index)
}

/// How many of the `held` items a click outside the creative screen throws. The inventory tab goes by
/// the kind of click: "Pick Block" throws nothing, any other button everything. A tab with a grid goes
/// by the button alone, "Pick Block" or not: left everything, right one, the others nothing.
pub(crate) fn thrown_outside(inventory_tab: bool, button: u8, mode: i32, held: i32) -> i32 {
    match (inventory_tab, button) {
        (true, _) if mode == 3 => 0,
        (true, _) | (false, 0) => held,
        (false, 1) => 1,
        _ => 0,
    }
}

/// Index of a slot in the creative screen's menu, as the game announces it to the server:
/// grid 0..44, hotbar 45..53; the inventory tab recreates its slots without giving them an index
/// (all 0, game quirk reproduced). Trash: never (always empty).
pub(crate) fn creative_slot_index(hit: Hit, inventory_tab: bool) -> Option<i32> {
    match hit {
        Hit::Grid(i) => i32::try_from(i).ok(),
        Hit::Menu(_) if inventory_tab => Some(0),
        Hit::Menu(i) => i32::try_from(i).ok().filter(|i| (36..45).contains(i)).map(|i| i + 9),
        Hit::Trash => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Hit, creative_slot_index as idx};

    #[test]
    fn creative_bundle_unselect_slot_index() {
        assert_eq!(idx(Hit::Grid(7), false), Some(7));
        assert_eq!(idx(Hit::Menu(36), false), Some(45));
        assert_eq!(idx(Hit::Menu(44), false), Some(53));
        assert_eq!(idx(Hit::Menu(12), true), Some(0));
        assert_eq!(idx(Hit::Menu(45), true), Some(0));
        assert_eq!(idx(Hit::Trash, true), None);
    }

    /// The check of every tick, on borrowed parameters, agrees with the lists' own check when each
    /// parameter changes alone, and before the first build.
    #[test]
    fn borrowed_parameters_are_checked_like_the_owned_ones() {
        use crate::creative::{CreativeLists, Params};
        let vanilla = || vec!["minecraft:vanilla".to_owned()];
        let trades = || vec!["minecraft:vanilla".to_owned(), "minecraft:trade_rebalance".to_owned()];
        let built = Params { features: vanilla(), permission: true, generation: 4 };
        let mut lists = CreativeLists { params: Some(built.clone()), ..Default::default() };
        let mut same = 0;
        for features in [vanilla(), trades(), Vec::new()] {
            for permission in [false, true] {
                for generation in [3, 4] {
                    let p = Params { features: features.clone(), permission, generation };
                    let borrowed = super::built_for(lists.params.as_ref(), &features, permission, generation);
                    assert_eq!(borrowed, lists.is_built_for(&p), "{features:?} {permission} {generation}");
                    same += usize::from(borrowed);
                }
            }
        }
        assert_eq!(same, 1);
        lists.params = None;
        assert!(!super::built_for(None, &built.features, true, 4) && !lists.is_built_for(&built));
    }

    /// L10: a quick move or a number-key swap on a bundle forgets its stack's chosen item before the
    /// click (announced with the creative index), like the container screens: the bundle brought
    /// into the slot by the swap shows none, and the next wheel notch starts from −1.
    #[test]
    fn creative_click_unselects_the_bundle() {
        use crate::bundle::{CREATIVE_GRID as G, selected, set_selected};
        use rc_packets::item::ItemStack;
        let st = |item| Some(ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() });
        // 90 grid stacks scrolled one row down: slot 3 shows the bundle at place 12.
        let mut ui = crate::creative_screen::CreativeScreen::default();
        ui.show_stacks(&(0..90).map(|k| st(if k == 12 { 7 } else { 3 })).collect::<Vec<_>>());
        ui.scroll = 0.2;
        let mut menu = vec![None; 46];
        menu[20] = st(7);
        let is_bundle = |s: &ItemStack| s.item == 7;
        let u = super::unselect_creative;
        set_selected(20, 2);
        assert_eq!(u(&ui, &menu, Some(Hit::Menu(20)), 0, true, is_bundle), None, "simple click");
        assert_eq!(selected(20), 2);
        assert_eq!(u(&ui, &menu, Some(Hit::Menu(20)), 2, true, is_bundle), Some(0), "inventory tab index");
        assert_eq!(selected(20), -1, "choice forgotten with the swap");
        set_selected(G + 12, 1);
        assert_eq!(u(&ui, &menu, Some(Hit::Grid(3)), 1, false, is_bundle), Some(3));
        assert_eq!(selected(G + 12), -1);
        assert_eq!(u(&ui, &menu, Some(Hit::Grid(4)), 2, false, is_bundle), None, "not a bundle");
        assert_eq!(u(&ui, &menu, None, 2, false, is_bundle), None);
    }
}