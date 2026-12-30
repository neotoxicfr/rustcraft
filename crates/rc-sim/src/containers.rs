//! Blocks with a menu (`server-gameplay.md` § 4.3-4.4, `inventories.md` § 3, 5): crafting table, chests
//! (single, double, Ender), barrels, Shulker boxes, dispensers, hoppers,
//! furnaces. Contents read and rewritten in the block entities of the chunk (Anvil format); furnaces
//! tick every tick, menu open or not.

use std::collections::BTreeMap;

use rc_client::Event;
use rc_data::PropKey;
use rc_proto::nbt::Nbt;

use crate::blocks::rules::BlockReader;
use crate::items::{components_eq, same};
use crate::menus::{Kind, Menu};
use crate::nbtio::{int, list, set};
use crate::player::Stack;
use crate::recipes::CookKind;
use crate::server::Server;

/// Furnace (furnace 0, blast furnace 1, smoker 2) being simulated.
#[derive(Debug, Clone)]
pub struct Furnace {
    pub kind: u8,
    pub items: [Option<Stack>; 3],
    pub lit_remaining: i32,
    pub lit_total: i32,
    pub timer: i32,
    pub total: i32,
    pub speed: f32,
    pub used: BTreeMap<String, i32>,
    pub dirty: bool,
}

pub(crate) fn furnace_kind(id: &str) -> Option<u8> {
    match id {
        "minecraft:furnace" => Some(0),
        "minecraft:blast_furnace" => Some(1),
        "minecraft:smoker" => Some(2),
        _ => None,
    }
}

/// A source's slots replace an open menu's copy: same size and not equal (`pull_menu`'s rule).
fn slots_differ(source: &[Option<Stack>], own: &[Option<Stack>]) -> bool {
    source.len() == own.len() && source != own
}

fn cook_kind(k: u8) -> CookKind {
    match k {
        0 => CookKind::Smelting,
        1 => CookKind::Blasting,
        _ => CookKind::Smoking,
    }
}

/// `Items` of a block entity → slots.
pub fn read_items(be: &Nbt, size: usize) -> Vec<Option<Stack>> {
    let mut out = vec![None; size];
    for it in list(be.get("Items")) {
        if let (Some(s), Some(st)) = (int(it, "Slot"), Stack::from_nbt(it))
            && (0..size as i64).contains(&s)
        {
            out[s as usize] = Some(st);
        }
    }
    out
}

/// Slot `i` of `Items` as `read_items` gives it, decoding only that slot's entries: the last
/// valid entry wins, as in the full read (a later entry for the same slot overwrites it).
pub fn read_item_at(be: &Nbt, i: usize, size: usize) -> Option<Stack> {
    if i >= size {
        return None;
    }
    list(be.get("Items")).iter().rev().filter(|it| int(it, "Slot") == Some(i as i64)).find_map(Stack::from_nbt)
}

pub fn write_items(be: &mut Nbt, items: &[Option<Stack>]) {
    let l: Vec<Nbt> =
        items.iter().enumerate().filter_map(|(i, s)| s.as_ref().map(|s| s.to_nbt(Some(i as i8)))).collect();
    set(be, "Items", Nbt::List(l));
}

impl Furnace {
    fn from_nbt(kind: u8, be: &Nbt) -> Furnace {
        let items = read_items(be, 3);
        let mut used = BTreeMap::new();
        if let Some(Nbt::Compound(f)) = be.get("RecipesUsed") {
            for (k, v) in f {
                used.insert(crate::resource_id::full_id(k).into_owned(), v.as_i64().unwrap_or(0) as i32);
            }
        }
        Furnace {
            kind,
            items: [items[0].clone(), items[1].clone(), items[2].clone()],
            lit_remaining: int(be, "lit_time_remaining").unwrap_or(0) as i32,
            lit_total: int(be, "lit_total_time").unwrap_or(0) as i32,
            timer: int(be, "cooking_time_spent").unwrap_or(0) as i32,
            total: int(be, "cooking_total_time").unwrap_or(0) as i32,
            speed: crate::nbtio::float(be, "speed_multiplier").unwrap_or(1.0),
            used,
            dirty: false,
        }
    }

    pub(crate) fn write(&self, be: &mut Nbt) {
        set(be, "cooking_time_spent", Nbt::Int(self.timer));
        set(be, "cooking_total_time", Nbt::Int(self.total));
        set(be, "lit_time_remaining", Nbt::Int(self.lit_remaining));
        set(be, "lit_total_time", Nbt::Int(self.lit_total));
        set(be, "speed_multiplier", Nbt::Float(self.speed));
        write_items(be, &self.items);
        let used = self.used.iter().map(|(k, v)| (k.clone(), Nbt::Int(*v))).collect();
        set(be, "RecipesUsed", Nbt::Compound(used));
    }

    pub fn data(&self) -> [i32; 4] {
        [self.lit_remaining, self.lit_total, self.timer, self.total]
    }

    /// Ingredient slot rewritten (slot 0): a new item (slot empty before,
    /// or different item) recomputes the total time and resets cooking to zero; a stack that
    /// grows or empties changes nothing.
    pub fn set_input(&mut self, new: Option<Stack>, recipes: &crate::recipes::Recipes, items: &crate::items::Items) {
        let changed = match (&self.items[0], &new) {
            (_, None) => false,
            (Some(a), Some(b)) => !same(a, b),
            (None, Some(_)) => true,
        };
        if changed {
            self.total = self.total_time_for(new.as_ref(), recipes, items);
            self.timer = 0;
        }
        self.items[0] = new;
    }

    /// Cooking time of an ingredient: its recipe's time at this furnace's speed, 200 without a
    /// recipe (an empty slot included).
    fn total_time_for(&self, input: Option<&Stack>, recipes: &crate::recipes::Recipes, items: &crate::items::Items) -> i32 {
        input
            .and_then(|s| recipes.cooking(items, cook_kind(self.kind), s))
            .map_or(200, |(_, c)| total_time(c.time, self.speed))
    }

    /// The game's container write of slot `i` (commands): unlike a stack that grows or is
    /// taken, a write of anything but the same item into the ingredient slot (an empty write
    /// included) restarts cooking. Returns whether the furnace marked itself changed, which
    /// only that restart does (comparators are not told about the fuel or result slots).
    pub(crate) fn set_slot(
        &mut self,
        i: usize,
        new: Option<Stack>,
        recipes: &crate::recipes::Recipes,
        items: &crate::items::Items,
    ) -> bool {
        let same_item = matches!((&self.items[i], &new), (Some(a), Some(b)) if same(a, b));
        let restart = i == 0 && !same_item;
        self.items[i] = new;
        if restart {
            self.total = self.total_time_for(self.items[0].as_ref(), recipes, items);
            self.timer = 0;
        }
        self.dirty = true;
        restart
    }
}

/// State with `key = value` found by rebuilding its palette entry (block name and every property
/// as text) and reading it back: the path before the property index, kept behind
/// `RUSTCRAFT_OPT_PROPERTY_CHANGE_BY_STRIDE=0` and as the reference of its equivalence test.
pub(crate) fn state_with_prop_rebuilt(
    data: &rc_data::VersionData,
    states: &crate::states::States,
    state: u32,
    key: &str,
    value: &str,
) -> Option<u32> {
    let b = data.block_of(state)?;
    let props: Vec<(String, Nbt)> = data
        .state_properties(state)
        .map(|(k, v)| (k.to_owned(), Nbt::String(if k == key { value.to_owned() } else { v.to_owned() })))
        .collect();
    let entry =
        Nbt::Compound(vec![("id".into(), Nbt::String(b.name.clone())), ("properties".into(), Nbt::Compound(props))]);
    states.state_of(data, &entry)
}

impl Server {
    fn block_name(&self, p: [i32; 3]) -> Option<String> {
        let s = self.state_at(p)?;
        self.data.block_of(s).map(|b| b.name.clone())
    }

    /// Text value of property `key` of the block at `p` (`None`: unloaded or absent).
    pub(crate) fn prop(&self, p: [i32; 3], key: PropKey) -> Option<&str> {
        let s = self.state_at(p)?;
        self.view().get(s, key)
    }

    /// Block entity at a position.
    pub(crate) fn block_entity(&self, p: [i32; 3]) -> Option<&Nbt> {
        self.be_get(p)
    }

    /// Modifiable block entity (created if missing); the chunk becomes to-be-saved.
    pub(crate) fn block_entity_mut(&mut self, p: [i32; 3], id: &str) -> Option<&mut Nbt> {
        let c = self.chunks.get_mut(&(p[0] >> 4, p[2] >> 4))?.as_mut()?;
        c.dirty = true;
        let at = |b: &Nbt| {
            int(b, "x") == Some(i64::from(p[0]))
                && int(b, "y") == Some(i64::from(p[1]))
                && int(b, "z") == Some(i64::from(p[2]))
        };
        let i = match c.block_entities.iter().position(at) {
            Some(i) => i,
            None => {
                c.block_entities.push(Nbt::Compound(vec![
                    ("id".into(), Nbt::String(id.to_owned())),
                    ("x".into(), Nbt::Int(p[0])),
                    ("y".into(), Nbt::Int(p[1])),
                    ("z".into(), Nbt::Int(p[2])),
                ]));
                c.block_entities.len() - 1
            }
        };
        c.block_entities.get_mut(i)
    }

    /// Right click: bed or menu block; true if the action is consumed.
    pub(crate) fn use_block_or_bed(&mut self, pos: [i32; 3]) -> bool {
        if self.block_name(pos).is_some_and(|n| n.ends_with("_bed")) {
            return self.game_mode != 3 && self.use_bed(pos);
        }
        self.use_block(pos)
    }

    /// Right click on a menu block: true if the action is consumed.
    pub(crate) fn use_block(&mut self, pos: [i32; 3]) -> bool {
        let Some(name) = self.block_name(pos) else { return false };
        let short = name.trim_start_matches("minecraft:").to_owned();
        let title = |key: &str| Some(rc_text::Component::translate(key, Vec::new()));
        let mut custom = self.block_entity(pos).and_then(|b| b.get("CustomName")).and_then(rc_text::from_nbt);
        // Chests (trapped and copper included): block above, halves, double title.
        let chest = matches!(short.as_str(), "chest" | "trapped_chest") || short.ends_with("copper_chest");
        // Openings refused before any menu (no window id consumed, no lock or
        // loot): chest under a conductive block or a sitting cat, Ender chest under a
        // conductive block, closed Shulker box whose open lid would hit something.
        let blocked = if chest {
            self.chest_blocked(pos)
        } else if short == "ender_chest" {
            self.conducts([pos[0], pos[1] + 1, pos[2]])
        } else {
            // The spectator opens the box through its block entity, without a lid test.
            short.ends_with("shulker_box") && self.game_mode != 3 && !self.shulker_can_open(pos)
        };
        // A spectator's click finds no menu there, nor in any Ender chest: nothing happens.
        if blocked || self.game_mode == 3 && short == "ender_chest" {
            return self.game_mode != 3;
        }
        let window = {
            self.life.counter = self.life.counter % 100 + 1;
            self.life.counter
        };
        // Container lock (except chests, checked after the block above).
        if !chest
            && lockable(&short)
            && !self.lock_allows(&[pos], custom.clone().or_else(|| title(default_title(&short))))
        {
            // The beacon counts the interaction even when locked.
            if short == "beacon" {
                self.award_custom("interact_with_beacon", 1);
            }
            return true;
        }
        // S7: loot of the other sealed containers.
        if !chest
            && crate::lootchest::loot_size(&name).or_else(|| short.ends_with("shulker_box").then_some(27)).is_some()
            && self.loot_before_open(&[pos])
        {
            return true;
        }
        let (menu, t) = match short.as_str() {
            "crafting_table" => (Menu::crafting(window), title("container.crafting")),
            _ if chest => {
                // Lock: each half must open (own name of a half, otherwise "double
                // chest").
                let halves = self.chest_pair(pos).map_or_else(|| vec![pos], |(a, b)| vec![a, b]);
                let named = halves
                    .iter()
                    .find_map(|&h| self.block_entity(h).and_then(|b| b.get("CustomName")).and_then(rc_text::from_nbt));
                let key = if halves.len() == 2 { "container.chestDouble" } else { "container.chest" };
                let pair_title = named.or_else(|| title(key));
                if !self.lock_allows(&halves, pair_title.clone()) {
                    return true;
                }
                // S7: loot of sealed chests (both halves of a double chest).
                if self.loot_before_open(&halves) {
                    return true;
                }
                match self.chest_pair(pos) {
                    Some((first, second)) => {
                        let mut items = self.container_items(first, 27);
                        items.extend(self.container_items(second, 27));
                        let mut m = Menu::container(window, 5, items, false);
                        m.block = Some(first);
                        m.block2 = Some(second);
                        // The pair's name (the right half's, else the left half's), never the
                        // clicked half's own.
                        custom = None;
                        (m, pair_title)
                    }
                    None => {
                        // Above a jukebox: the same slots, and the place of the disc played last.
                        let below = crate::blocks::below(pos);
                        let on_jukebox = self.view().kind(self.get(below)) == crate::blocks::table::Kind::Jukebox
                            && self.block_entity(below).is_some();
                        let menu_type = if on_jukebox { crate::blocks::jukebox::MENU_TYPE } else { 2 };
                        let mut m = Menu::container(window, menu_type, self.container_items(pos, 27), false);
                        if on_jukebox {
                            m.set_data(vec![self.jukebox_playlist_position(below)]);
                        }
                        (m, title("container.chest"))
                    }
                }
            }
            "barrel" => (Menu::container(window, 2, self.container_items(pos, 27), false), title("container.barrel")),
            "ender_chest" => {
                // The open chest is retained: the menu closes if it disappears or moves away.
                let mut m = Menu::container(window, 2, self.life.vit.ender.clone(), false);
                m.ender = true;
                m.block = Some(pos);
                (m, title("container.enderchest"))
            }
            s if s.ends_with("shulker_box") => {
                (Menu::container(window, 21, self.container_items(pos, 27), true), title("container.shulkerBox"))
            }
            "dispenser" => {
                (Menu::container(window, 6, self.container_items(pos, 9), false), title("container.dispenser"))
            }
            "dropper" => (Menu::container(window, 6, self.container_items(pos, 9), false), title("container.dropper")),
            "hopper" => (Menu::container(window, 17, self.container_items(pos, 5), false), title("container.hopper")),
            "furnace" | "blast_furnace" | "smoker" => {
                let kind = furnace_kind(&name).unwrap_or(0);
                self.ensure_furnace(pos, kind);
                let f = self.life.furnaces.get(&pos).cloned();
                let mut m = Menu::furnace(window, kind, f.as_ref().map(|f| f.items.to_vec()).unwrap_or_default());
                if let Some(f) = f {
                    m.data = f.data().to_vec();
                }
                let key = match kind {
                    0 => "container.furnace",
                    1 => "container.blast_furnace",
                    _ => "container.smoker",
                };
                (m, title(key))
            }
            // G5-F11: beacon and crafter; without a block entity, the click is taken without a menu.
            "beacon" => match self.beacon_menu(pos, window) {
                Some(m) => (m, title("container.beacon")),
                None => return true,
            },
            "crafter" => match self.crafter_menu(pos, window) {
                Some(m) => (m, title("container.crafter")),
                None => return true,
            },
            // S7: brewing stand, enchanting table, anvil, grindstone, smithing table, stonecutter.
            _ => match self.station_menu(&short, pos, window) {
                Some(x) => x,
                None => return false,
            },
        };
        let mut menu = menu;
        if menu.block.is_none() {
            menu.block = Some(pos);
        }
        // Container with a lid: opener counted (sound, lid, event) once the screen is open; a
        // spectator does not count. The container is remembered either way: its closing counts
        // a departure unless the player is a spectator by then, as in the game.
        let lidded = short.ends_with("chest") || short == "barrel" || short.ends_with("shulker_box");
        self.open_menu(menu, custom.or(t));
        if lidded && self.life.menu.is_some() {
            if self.game_mode != 3 {
                self.container_openers(pos, crate::mobs::mob::Ent::Player, 1);
            }
            self.life.opened = Some(pos);
        }
        true
    }

    /// Shulker box at `p` openable: lid already moving or open, or half-block
    /// in front of its face (where the lid rises, shrunk by 1e-6) free of any block collision
    /// and of solid entities (a free-room test made for no entity: the border does not count).
    pub(crate) fn shulker_can_open(&self, p: [i32; 3]) -> bool {
        if self.bs.shulkers.get(&p).is_some_and(|e| e.1 != 0) {
            return true;
        }
        let step: [i32; 3] = match self.prop(p, PropKey::Facing) {
            Some("down") => [0, -1, 0],
            Some("north") => [0, 0, -1],
            Some("south") => [0, 0, 1],
            Some("west") => [-1, 0, 0],
            Some("east") => [1, 0, 0],
            _ => [0, 1, 0],
        };
        // Unit box at the bottom center of the block, extended by half a block towards the face, then
        // stripped of its original part.
        let base = [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5];
        let mut min = [-0.5, 0.0, -0.5];
        let mut max = [0.5, 1.0, 0.5];
        for a in 0..3 {
            match step[a] {
                1 => (min[a], max[a]) = (max[a], max[a] + 0.5),
                -1 => (min[a], max[a]) = (min[a] - 0.5, min[a]),
                _ => {}
            }
        }
        let e = 1.0e-6;
        let b = rc_physics::Aabb {
            min: std::array::from_fn(|a| base[a] + min[a] + e),
            max: std::array::from_fn(|a| base[a] + max[a] - e),
        };
        self.room_free(crate::solid_entities::RoomFor::NoEntity, &b)
    }

    /// Chest (single, trapped, copper) that does not open and that the comparator reads as empty:
    /// conductive block or sitting cat above it, or above its paired half (same
    /// block, opposite half, same orientation).
    pub(crate) fn chest_blocked(&self, p: [i32; 3]) -> bool {
        if self.chest_blocked_at(p) {
            return true;
        }
        let v = self.view();
        let s = self.get(p);
        let ty = v.get(s, PropKey::Type).unwrap_or("single");
        if ty == "single" {
            return false;
        }
        let f = v.facing(s);
        let d = if ty == "left" { f.clockwise() } else { f.counter_clockwise() };
        let q = crate::blocks::rel(p, d);
        let t = self.get(q);
        let tt = v.get(t, PropKey::Type).unwrap_or("single");
        v.block(t) == v.block(s) && tt != "single" && tt != ty && v.facing(t) == f && self.chest_blocked_at(q)
    }

    /// A single half: conductive block above, or cat in the sitting pose (order to
    /// sit or sitting on the chest) whose box intersects the cube above.
    pub(crate) fn chest_blocked_at(&self, q: [i32; 3]) -> bool {
        let up = [q[0], q[1] + 1, q[2]];
        if self.conducts(up) {
            return true;
        }
        let area = rc_physics::Aabb {
            min: [f64::from(q[0]), f64::from(q[1] + 1), f64::from(q[2])],
            max: [f64::from(q[0] + 1), f64::from(q[1] + 2), f64::from(q[2] + 1)],
        };
        // Index per species: only cats are traversed (same result as the whole list).
        self.mobs
            .of_kind(crate::mobs::species::Kind::Cat)
            .any(|m| !m.removed && (m.sitting || m.cat_sit_pose) && m.touches(&area))
    }

    /// Double chest: (top half of the menu, bottom half).
    fn chest_pair(&self, pos: [i32; 3]) -> Option<([i32; 3], [i32; 3])> {
        let other = self.chest_partner(self.get(pos), pos)?;
        // The "right" half comes first.
        if self.prop(pos, PropKey::Type) == Some("right") { Some((pos, other)) } else { Some((other, pos)) }
    }

    fn container_items(&self, pos: [i32; 3], size: usize) -> Vec<Option<Stack>> {
        self.block_entity(pos).map_or_else(|| vec![None; size], |b| read_items(b, size))
    }

    /// Opening: the old menu is closed, `open_screen` then full contents.
    pub(crate) fn open_menu(&mut self, menu: Menu, title: Option<rc_text::Component>) {
        if self.life.menu.is_some() {
            self.close_menu(true);
        }
        let _ = self.send(Event::OpenScreen { window: menu.window, kind: menu.menu_type(), title: title.map(Box::new) });
        self.life.menu = Some(menu);
        if let Some(m) = &mut self.life.menu {
            m.send_all(&self.slots);
        }
        self.flush_menus();
    }

    /// Menu still valid: block of the right type and player within range + 4.
    pub(crate) fn menu_valid(&self) -> bool {
        let Some(m) = &self.life.menu else { return true };
        if m.merchant.is_some() {
            return self.merchant_valid(); // F05
        }
        if let Some(id) = m.cart {
            return self.cart_menu_valid(id); // G5-F06: minecart with chest or hopper
        }
        if let Kind::Mount { entity, size } = m.kind {
            return self.mount_menu_valid(entity, size);
        }
        let Some(p) = m.block else { return true };
        let ok_block = match m.kind {
            Kind::Crafting => self.block_name(p).as_deref() == Some("minecraft:crafting_table"),
            // G6-F01: lectern still there with a readable book.
            Kind::Container { menu_type: crate::blocks::lectern::MENU_TYPE, .. } => self.lectern_menu_valid(p),
            Kind::Furnace(k) => self.block_name(p).and_then(|n| furnace_kind(&n)) == Some(k),
            Kind::Container { .. } if m.ender => self.block_name(p).as_deref() == Some("minecraft:ender_chest"),
            Kind::Container { .. } => self.block_entity(p).is_some(),
            Kind::Inventory | Kind::Mount { .. } | Kind::Merchant => true,
            Kind::Station(st) => self.station_block_ok(st, p), // S7
            // G5-F11: beacon still there; crafter with its block entity.
            Kind::Beacon => self.block_name(p).as_deref() == Some("minecraft:beacon"),
            Kind::Crafter => {
                self.block_name(p).as_deref() == Some("minecraft:crafter") && self.block_entity(p).is_some()
            }
        };
        // Interaction range (attribute) + 4, from the eyes.
        ok_block && self.within_block_range(p, 4.0)
    }

    /// Lock (`lock`) of the containers `positions`: the main hand must satisfy each
    /// predicate (the spectator passes). Refusal: "locked" message (container name) and sound
    /// at the center; the spectator of a double chest gets neither. True if opened.
    fn lock_allows(&mut self, positions: &[[i32; 3]], name: Option<rc_text::Component>) -> bool {
        if self.game_mode == 3 {
            return true;
        }
        let held = self.slots.get(36 + self.held as usize).cloned().flatten();
        let open = positions.iter().all(|&p| match self.block_entity(p).and_then(|b| b.get("lock")) {
            None => true,
            Some(lock) => {
                let pred = crate::commands::cmds_s9b::nbt_to_json(lock);
                self.p_item(&pred, held.as_ref())
            }
        });
        if !open {
            let n = positions.len() as f64;
            let at = std::array::from_fn(|a| positions.iter().map(|p| f64::from(p[a]) + 0.5).sum::<f64>() / n);
            let args = name.map(rc_text::Arg::Component).into_iter().collect();
            let _ = self.send(Event::ActionBar(Box::new(rc_text::Component::translate("container.isLocked", args))));
            self.play_sound("minecraft:block.chest.locked", 4, at, 1.0, 1.0);
        }
        open
    }

    /// Own contents of the open menu copied back to its owner (block entity, furnace, Ender).
    pub(crate) fn sync_container_back(&mut self) {
        let Some(m) = &mut self.life.menu else { return };
        if !m.own_dirty {
            return;
        }
        m.own_dirty = false;
        let own = m.own.clone();
        let (kind, block, block2, ender, cart) = (m.kind, m.block, m.block2, m.ender, m.cart);
        match kind {
            Kind::Container { .. } if cart.is_some() => {
                if let Some(c) = cart.and_then(|id| self.cart_mut(id)) {
                    let n = c.items.len().min(own.len());
                    c.items[..n].clone_from_slice(&own[..n]);
                }
            }
            // G6-F01: lectern book taken by a click in its slot.
            Kind::Container { menu_type: crate::blocks::lectern::MENU_TYPE, .. } => {
                if let Some(b) = block
                    && own.first().is_some_and(Option::is_none)
                {
                    let _ = self.lectern_take_book(b);
                }
            }
            Kind::Container { size, .. } => {
                if ender {
                    self.life.vit.ender = own;
                    return;
                }
                // Written to the existing block entity (never created here: a block broken with the menu open
                // must not be reborn as a block entity), then the "to be saved" mark: comparators.
                let halves = [(block, 0, size.min(27)), (block2, 27, own.len())];
                for (b, from, to) in halves {
                    let Some(b) = b else { continue };
                    let part = &own[from.min(own.len())..to.min(own.len())];
                    if let Some(be) = self.be_get_mut(b) {
                        write_items(be, part);
                        self.container_changed(b);
                    }
                }
            }
            Kind::Furnace(_) => {
                let Some(p) = block else { return };
                let recipes = &self.life.recipes;
                let items = &self.life.items;
                if let Some(f) = self.life.furnaces.get_mut(&p) {
                    f.set_input(own[0].clone(), recipes, items);
                    (f.items[1], f.items[2]) = (own[1].clone(), own[2].clone());
                    f.dirty = true;
                }
                self.container_changed(p);
            }
            Kind::Station(crate::stations::St::Brewing) => {
                if let Some(p) = block {
                    self.brewer_sync_back(p, &own); // S7
                    self.container_changed(p);
                }
            }
            // G5-F11: crafter grid (the shown result is not in the block entity).
            Kind::Crafter => {
                if let Some(p) = block
                    && let Some(be) = self.be_get_mut(p)
                {
                    write_items(be, &own[..9.min(own.len())]);
                    self.container_changed(p);
                }
            }
            // F04: saddle, body and chest copied back to the mount.
            Kind::Mount { entity, .. } => self.mount_menu_back(entity, &own),
            _ => {}
        }
    }

    /// Closing: contents changed by the menu and not copied back yet are written (the menu is
    /// already removed). Without such a change nothing is: closing changes no container in the game,
    /// and the copy may be older than its source (a hopper ticks after the last re-reading), which
    /// it would overwrite, duplicating or losing items.
    pub(crate) fn write_container(&mut self, m: &Menu) {
        if !m.own_dirty || m.own.is_empty() || matches!(m.kind, Kind::Crafting | Kind::Inventory) {
            return;
        }
        // A mount has every click already: this copy may date from before another player's click.
        if matches!(m.kind, Kind::Mount { .. }) {
            return;
        }
        let saved = self.life.menu.replace(Menu::container(m.window, 0, Vec::new(), false));
        if let Some(cur) = &mut self.life.menu {
            cur.kind = m.kind;
            cur.own = m.own.clone();
            cur.block = m.block;
            cur.block2 = m.block2;
            cur.ender = m.ender;
            cur.cart = m.cart;
            cur.own_dirty = true;
        }
        self.sync_container_back();
        self.life.menu = saved;
    }

    /// Furnace at `pos` simulated from the creation of its block entity (type read from the block).
    pub(crate) fn ensure_furnace_at(&mut self, pos: [i32; 3]) {
        if let Some(k) = self.block_name(pos).as_deref().and_then(furnace_kind) {
            self.ensure_furnace(pos, k);
        }
    }

    /// Open menu realigned on the source of its contents (block entity, furnace, brewing stand, Ender
    /// chest, minecart or boat) before each click and each send: a change coming from elsewhere (hopper,
    /// dispenser, command) shows up on the client, and the next click starts from the real contents
    /// instead of overwriting the source with a stale copy.
    pub(crate) fn pull_menu(&mut self) {
        // In place: the source is compared with the menu where it lies and decoded only when it
        // differs (every tick otherwise decodes each stored stack of the open container).
        let in_place = crate::menus::MenuSwitches::current().pull_without_decoding;
        // G5-F11: live data of the beacon (levels, effects) and of the crafter (disabled slots,
        // signal); crafter grid re-read (hoppers), shown result recomputed.
        if let Some((kind, Some(p))) = self.life.menu.as_ref().map(|m| (m.kind, m.block)) {
            match kind {
                Kind::Beacon => {
                    let d = self.beacon_data(p);
                    if let Some(m) = &mut self.life.menu {
                        if in_place {
                            m.data.clear();
                            m.data.extend_from_slice(&d);
                        } else {
                            m.data = d.to_vec();
                        }
                    }
                }
                Kind::Crafter => {
                    let d = self.crafter_data(p);
                    let dirty = self.life.menu.as_ref().is_some_and(|m| m.own_dirty);
                    let may_differ = !in_place || self.crafter_grid_may_differ(p);
                    let grid = (!dirty && may_differ).then(|| self.source_stacks(p)).filter(|g| g.len() == 9);
                    let stale = grid.as_ref().zip(self.life.menu.as_ref()).is_some_and(|(g, m)| m.own[..9] != g[..]);
                    let result = grid.as_ref().filter(|_| stale).map(|g| self.crafter_result(g));
                    if let Some(m) = &mut self.life.menu {
                        m.data = d;
                        if let (Some(g), Some(r)) = (grid, result) {
                            m.own[..9].clone_from_slice(&g);
                            m.own[9] = r;
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        // Menu change not yet copied back to the source: the menu's copy is authoritative.
        let Some(m) = self.life.menu.as_ref().filter(|m| !m.own_dirty) else { return };
        if let (Kind::Container { menu_type: crate::blocks::lectern::MENU_TYPE, .. }, Some(p)) = (m.kind, m.block) {
            self.lectern_pull(p);
            return;
        }
        let fresh: Option<Vec<Option<Stack>>> = match m.kind {
            // An Ender chest equal to the menu (or of another size, never taken) is not copied.
            Kind::Container { .. } if m.ender && in_place && !slots_differ(&self.life.vit.ender, &m.own) => None,
            Kind::Container { .. } if m.ender => Some(self.life.vit.ender.clone()),
            // Chest or hopper minecart, chest boat: the vehicle's slots are the source.
            Kind::Container { .. } if m.cart.is_some() => m
                .cart
                .and_then(|id| self.cart_ref(id))
                .map(|c| &c.items[..])
                .filter(|live| !in_place || slots_differ(live, &m.own))
                .map(<[Option<Stack>]>::to_vec),
            Kind::Container { .. } => match (m.block, m.block2) {
                (Some(a), b) if in_place && self.container_source_changed(a, b, &m.own) == Some(false) => None,
                (Some(a), Some(b)) => {
                    let mut v = self.source_stacks(a);
                    v.extend(self.source_stacks(b));
                    Some(v)
                }
                (Some(a), None) => Some(self.source_stacks(a)),
                _ => None,
            },
            Kind::Furnace(_) | Kind::Station(crate::stations::St::Brewing) => m
                .block
                .and_then(|p| self.live_items(p))
                .filter(|live| !in_place || slots_differ(live, &m.own))
                .map(<[Option<Stack>]>::to_vec),
            Kind::Mount { entity, .. } => self.mount_menu_source(entity, &m.own),
            _ => None,
        };
        if let Some(v) = fresh
            && let Some(m) = &mut self.life.menu
            && v.len() == m.own.len()
            && v != m.own
        {
            m.own = v;
        }
    }

    /// Whether the stored contents of the open container (`a`, then the second half `b` of a
    /// double chest) differ from the menu's copy `own`, told without decoding: `Some(false)` when
    /// nothing is to be re-read (equal, or a size the menu cannot take, which `pull_menu` would
    /// refuse as well), `None` when only the decoding can tell.
    fn container_source_changed(&self, a: [i32; 3], b: Option<[i32; 3]>, own: &[Option<Stack>]) -> Option<bool> {
        let (len_a, same_a) = self.stored_slots_match(a, own);
        let (len_b, same_b) = match b {
            Some(b) => self.stored_slots_match(b, own.get(len_a..).unwrap_or_default()),
            None => (0, Some(true)),
        };
        if len_a + len_b != own.len() {
            return Some(false);
        }
        match (same_a, same_b) {
            (Some(true), Some(true)) => Some(false),
            (Some(false), _) | (_, Some(false)) => Some(true),
            _ => None,
        }
    }

    /// The crafter's stored grid may differ from the open menu's (`false`: equal, or not a grid
    /// of 9, which `pull_menu` would not take), told without decoding.
    fn crafter_grid_may_differ(&self, p: [i32; 3]) -> bool {
        let Some(own) = self.life.menu.as_ref().and_then(|m| m.own.get(..9)) else { return true };
        let (len, same) = self.stored_slots_match(p, own);
        len == 9 && same != Some(true)
    }

    /// Contents of a container with a block entity, as stacks (empty if the block entity has disappeared).
    fn source_stacks(&self, p: [i32; 3]) -> Vec<Option<Stack>> {
        if self.block_entity(p).is_none() {
            return Vec::new();
        }
        self.slots(p).iter().map(|it| it.as_ref().and_then(Stack::from_nbt)).collect()
    }

    /// Furnaces of the chunk loaded to be simulated.
    pub(crate) fn ensure_furnace(&mut self, pos: [i32; 3], kind: u8) {
        // G3-F13: ticks in the common block-entity list (insertion order with the hoppers).
        self.ticker_register(pos, crate::blocks::level::BeTick::Furnace);
        if self.life.furnaces.contains_key(&pos) {
            return;
        }
        let f = match self.block_entity(pos) {
            Some(be) => Furnace::from_nbt(kind, be),
            None => Furnace::from_nbt(kind, &Nbt::Compound(Vec::new())),
        };
        self.life.furnaces.insert(pos, f);
    }

    /// Data of the open furnace or brewing stand menu after the block-entity phase (its contents
    /// are re-read by `pull_menu`); sent by the next menu broadcast, like the game.
    pub(crate) fn station_menu_data(&mut self) {
        let Some(m) = &mut self.life.menu else { return };
        let Some(p) = m.block else { return };
        match m.kind {
            Kind::Furnace(_) => {
                if let Some(f) = self.life.furnaces.get(&p) {
                    m.data = f.data().to_vec();
                }
            }
            Kind::Station(crate::stations::St::Brewing) => {
                if let Some(b) = self.life.brewers.get(&p) {
                    m.data = b.data().to_vec();
                }
            }
            Kind::Container { menu_type: crate::blocks::jukebox::MENU_TYPE, .. } => {
                let below = crate::blocks::below(p);
                if self.view().kind(self.get(below)) == crate::blocks::table::Kind::Jukebox {
                    let at = self.jukebox_playlist_position(below);
                    if let Some(m) = &mut self.life.menu {
                        m.data[0] = at;
                    }
                }
            }
            _ => {}
        }
    }

    /// Furnace tick (block entity phase, common list).
    pub(crate) fn furnace_tick(&mut self, p: [i32; 3]) {
        let Some(mut f) = self.life.furnaces.remove(&p) else { return };
        let mut changed = false;
        let was_lit = f.lit_remaining > 0;
        let mut lit = false;
        if was_lit {
            f.lit_remaining -= 1;
            lit = f.lit_remaining > 0;
        }
        let has_ing = f.items[0].is_some();
        let has_fuel = f.items[1].is_some();
        if lit || (has_fuel && has_ing) {
            if let Some(ing) = &f.items[0] {
                // Read by borrowing (every tick of every burning furnace): the ingredient, the
                // recipe and its result stay where they are; the result stack is built only when
                // an item is done.
                let items = &self.life.items;
                let found = self.life.recipes.cooking(items, cook_kind(f.kind), ing).map(|(ri, c)| {
                    let r = &c.result;
                    let max = items.max_stack_of(&r.id, r.components.as_ref()).min(99);
                    let can_burn = match &f.items[2] {
                        None => true,
                        Some(out) => {
                            out.id == r.id && components_eq(&out.components, &r.components) && out.count + r.count <= max
                        }
                    };
                    (ri, c.time, r.count, can_burn)
                });
                if let Some((ri, time, result_count, can_burn)) = found {
                    if can_burn {
                        if !lit {
                            let fuel = f.items[1].clone();
                            let (burn, speed) = self.fuel_values(fuel.as_ref(), f.kind);
                            f.lit_remaining = burn;
                            f.lit_total = burn;
                            f.speed = speed;
                            if f.total > 0 && f.timer < f.total {
                                let ratio = f.timer as f32 / f.total as f32;
                                f.total = total_time(time, f.speed);
                                f.timer = (ratio * f.total as f32).ceil() as i32;
                            }
                            if burn > 0 {
                                if let Some(mut fuel) = fuel {
                                    let rem = self.life.items.remainder(&fuel.id);
                                    fuel.count -= 1;
                                    f.items[1] = if fuel.count > 0 {
                                        if let Some(r) = rem {
                                            self.spawn_item_at([f64::from(p[0]), f64::from(p[1]), f64::from(p[2])], r);
                                        }
                                        Some(fuel)
                                    } else {
                                        rem
                                    };
                                }
                                lit = true;
                                changed = true;
                            }
                        }
                        if lit {
                            f.timer += 1;
                            if f.timer >= f.total {
                                f.timer = 0;
                                f.total = total_time(time, f.speed);
                                match &mut f.items[2] {
                                    Some(r) => r.count += result_count,
                                    slot @ None => *slot = self.cooked_result(ri),
                                }
                                if f.items[0].as_ref().is_some_and(|i| i.id == "minecraft:wet_sponge")
                                    && f.items[1].as_ref().is_some_and(|s| s.id == "minecraft:bucket")
                                {
                                    f.items[1] =
                                        Some(Stack { id: "minecraft:water_bucket".into(), count: 1, components: None });
                                }
                                if let Some(i) = &mut f.items[0] {
                                    i.count -= 1;
                                    if i.count <= 0 {
                                        f.items[0] = None;
                                    }
                                }
                                let id = self.life.recipes.list[ri].id.clone();
                                *f.used.entry(id).or_insert(0) += 1;
                                changed = true;
                            }
                        } else {
                            f.timer = 0;
                        }
                    } else {
                        f.timer = 0;
                    }
                }
            } else {
                f.timer = 0;
            }
        } else if f.timer > 0 {
            f.timer = (f.timer - 2).clamp(0, f.total.max(0));
        }
        if was_lit != lit {
            changed = true;
            if let Some(s) = self.state_at(p)
                && let Some(new) = self.with_prop(s, PropKey::Lit, if lit { "true" } else { "false" })
            {
                self.set_update(p, new); // flags 3 like the game
            }
        }
        if changed {
            f.dirty = true;
        }
        self.life.furnaces.insert(p, f);
        // The "to be saved" mark of the tick: neighbouring comparators.
        if changed {
            self.container_changed(p);
        }
    }

    /// Result stack of the cooking recipe at index `ri` of the book.
    fn cooked_result(&self, ri: usize) -> Option<Stack> {
        match &self.life.recipes.list.get(ri)?.body {
            crate::recipes::Body::Cook(c) => Some(c.result.stack()),
            _ => None,
        }
    }

    /// State with one property changed, as a palette entry rebuilt with that value gives it: a
    /// value the property lacks becomes its default value, a property the block lacks leaves
    /// the state as is (`None`: unknown state). Moved by the property's stride without
    /// building the entry (`RUSTCRAFT_OPT_PROPERTY_CHANGE_BY_STRIDE=0`: rebuilt).
    pub(crate) fn with_prop(&self, state: u32, key: PropKey, value: &str) -> Option<u32> {
        if self.bs.t.switches.change_by_stride {
            return self.view().set_or_default(state, key, value);
        }
        state_with_prop_rebuilt(&self.data, &self.states, state, key.name(), value)
    }

    /// [`Self::with_prop`] with an integer value, never formatted on the stride path.
    pub(crate) fn with_prop_int(&self, state: u32, key: PropKey, value: i32) -> Option<u32> {
        if self.bs.t.switches.change_by_stride {
            return self.view().set_int_or_default(state, key, value);
        }
        state_with_prop_rebuilt(&self.data, &self.states, state, key.name(), &value.to_string())
    }

    /// Burn time and multiplier of the fuel (`cooking_fuel` component).
    fn fuel_values(&mut self, fuel: Option<&Stack>, kind: u8) -> (i32, f32) {
        let Some(fuel) = fuel else { return (0, 1.0) };
        let Some(c) = self.life.items.stack_component(fuel, "minecraft:cooking_fuel") else { return (0, 1.0) };
        let block = match kind {
            0 => "minecraft:furnace",
            1 => "minecraft:blast_furnace",
            _ => "minecraft:smoker",
        };
        let tags = &self.block_tags;
        let data = &self.data;
        let tag_fn = |tag: &str, name: &str| {
            let id = data.blocks.iter().position(|b| b.name == name).map(|i| i as u32);
            id.is_some_and(|id| tags.get(tag).is_some_and(|v| v.binary_search(&id).is_ok()))
        };
        let loot = crate::loot::Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &tag_fn };
        let ctx = crate::loot::Ctx { block: Some((block, crate::loot::BlockProps::NONE)), ..Default::default() };
        let mut rng = self.life.rng;
        let burn = loot.int(&c["burn_time"], &ctx, &mut rng);
        let speed =
            if c["speed_multiplier"].is_null() { 1.0 } else { loot.float(&c["speed_multiplier"], &ctx, &mut rng) };
        self.life.rng = rng;
        (burn, speed)
    }

    /// Recipes cooked since the last result taken, credited to the player who takes one: their
    /// experience, their unlocking, then `recipe_crafted` for each, with what the furnace holds.
    pub(crate) fn furnace_xp(&mut self) {
        let Some(menu) = self.life.menu.as_ref() else { return };
        let Some(p) = menu.block else { return };
        let held: Vec<Stack> = menu.own.iter().take(3).flatten().cloned().collect();
        let Some(f) = self.life.furnaces.get_mut(&p) else { return };
        let used = std::mem::take(&mut f.used);
        f.dirty = true;
        let ids = self.pop_cooking_xp(&used, self.pos);
        self.award_recipes(&ids);
        for id in &ids {
            self.trig_recipe_crafted("minecraft:recipe_crafted", id, &held);
        }
    }

    /// Experience of the recipes cooked in a furnace, thrown at `at`: each recipe on its own rounds its
    /// total, the fraction being the chance of one more point, then makes its orbs. Gives those known.
    fn pop_cooking_xp(&mut self, used: &BTreeMap<String, i32>, at: [f64; 3]) -> Vec<String> {
        let mut ids = Vec::new();
        for (id, n) in used {
            let Some(i) = self.life.recipes.index(id) else { continue };
            ids.push(id.clone());
            let crate::recipes::Body::Cook(c) = &self.life.recipes.list[i].body else { continue };
            let x = *n as f32 * c.xp;
            let mut reward = x.floor() as i32;
            let frac = x - x.floor();
            if frac != 0.0 && self.life.rng.next_float() < frac {
                reward += 1;
            }
            self.spawn_orbs(at, reward);
        }
        ids
    }

    /// Furnaces rewritten into their block entity (before saving): the modified ones, and every
    /// furnace of a chunk the save writes. Like the game, which writes a chunk only once something
    /// marked it, but then stores the live state of its furnaces: the cooking timer and the fuel move
    /// on every tick without marking anything, so that progress reaches the file with the chunk's
    /// next save for another reason (a block changed, another furnace or a brewing stand marked), and
    /// is not saved otherwise.
    pub(crate) fn flush_furnaces(&mut self) {
        let column = |p: &[i32; 3]| (p[0] >> 4, p[2] >> 4);
        // Chunks this flush and the brewing stands' one are about to mark.
        let marked: hashbrown::HashSet<(i32, i32)> = (self.life.furnaces.iter())
            .filter(|(_, f)| f.dirty)
            .map(|(p, _)| column(p))
            .chain(self.life.brewers.iter().filter(|(_, b)| b.dirty).map(|(p, _)| column(p)))
            .collect();
        let chunks = &self.chunks;
        let saved = |p: &[i32; 3]| {
            marked.contains(&column(p)) || chunks.get(&column(p)).and_then(Option::as_ref).is_some_and(|c| c.dirty)
        };
        let dirty: Vec<([i32; 3], Furnace)> = self
            .life
            .furnaces
            .iter_mut()
            .filter(|(p, f)| f.dirty || saved(p))
            .map(|(p, f)| {
                f.dirty = false;
                (*p, f.clone())
            })
            .collect();
        for (p, f) in dirty {
            let id = match f.kind {
                0 => "minecraft:furnace",
                1 => "minecraft:blast_furnace",
                _ => "minecraft:smoker",
            };
            if let Some(be) = self.block_entity_mut(p, id) {
                f.write(be);
            }
        }
    }

    /// Block entity removed with its side effects (`set_block` without `SKIP_BE_SIDE_EFFECTS`:
    /// player, explosion, `destroy` modes, mobs): furnace or brewing stand forgotten, container
    /// contents thrown, and consumed.
    pub(crate) fn container_broken(&mut self, p: [i32; 3]) {
        if self.brewer_broken(p) {
            return; // S7
        }
        // S7: loot container never opened (not a suspicious block: its loot is not contents). A crafter
        // does not draw its own there: it stays sealed.
        let lootable = self
            .block_entity(p)
            .and_then(|b| b.get("id"))
            .and_then(Nbt::as_str)
            .is_some_and(|id| {
                id != "minecraft:crafter" && crate::lootchest::loot_size(id).is_some() || id == "minecraft:decorated_pot"
            });
        if lootable {
            self.unpack_loot(p, false);
        }
        // A furnace its chunk has not woken yet (no live state) is read from its data.
        let furnace = self.life.furnaces.remove(&p).or_else(|| {
            let be = self.block_entity(p)?;
            Some(Furnace::from_nbt(furnace_kind(be.get("id").and_then(Nbt::as_str)?)?, be))
        });
        if let Some(f) = furnace {
            // The stored contents are consumed too: a second call must not throw them again.
            if let Some(be) = self.be_get_mut(p) {
                crate::nbtio::remove(be, "Items");
                crate::nbtio::remove(be, "RecipesUsed");
            }
            let at = [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])];
            self.drop_slots(at, f.items.into());
            self.pop_cooking_xp(&f.used, at.map(|c| c + 0.5));
            return;
        }
        let Some(be) = self.block_entity(p) else { return };
        let id = be.get("id").and_then(Nbt::as_str).unwrap_or("");
        if id.ends_with("shulker_box") {
            return;
        }
        let size = match id {
            "minecraft:chiseled_bookshelf" => 6,
            // Not woken yet: `brewer_broken` had nothing to throw.
            "minecraft:brewing_stand" => 5,
            "minecraft:campfire" => 4,
            "minecraft:shelf" => 3,
            _ => match crate::lootchest::loot_size(id) {
                Some(size) => size,
                None => return,
            },
        };
        let slots = read_items(be, size);
        if let Some(be) = self.be_get_mut(p) {
            crate::nbtio::remove(be, "Items");
        }
        let at = [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])];
        self.drop_slots(at, slots);
    }

    /// Opener who arrives (`delta` = 1) or leaves (−1) on a container with a lid: chest
    /// (both halves of a double chest), trapped chest, copper chest, barrel, Ender
    /// chest, Shulker box. The first opener and the departure of the last play the sound (for
    /// everyone, the opening player included) and emit `container_open` or `container_close`.
    pub(crate) fn container_openers(&mut self, p: [i32; 3], by: crate::mobs::mob::Ent, delta: i32) {
        let name = self.block_name(p).unwrap_or_default();
        let short = name.trim_start_matches("minecraft:");
        let halves = if short.ends_with("chest") && short != "ender_chest" {
            self.chest_pair(p).map_or_else(|| vec![p], |(a, b)| vec![a, b])
        } else {
            vec![p]
        };
        for h in halves {
            self.container_opener_one(h, by, delta);
        }
    }

    fn container_opener_one(&mut self, p: [i32; 3], by: crate::mobs::mob::Ent, delta: i32) {
        let st = self.st(p);
        let name = self.state_name(st).trim_start_matches("minecraft:").to_owned();
        let lidded = name.ends_with("chest") || name == "barrel" || name.ends_with("shulker_box");
        if !lidded {
            return;
        }
        let prev = self.life.openers.get(&p).copied().unwrap_or(0);
        let shulker = name.ends_with("shulker_box");
        let (cur, lid) = opener_count_moved(prev, delta, shulker);
        self.set_opener_count(p, cur);
        let rechecked = rechecks_openers(&name);
        if rechecked && delta > 0 {
            let reach = self.opener_reach_of(by);
            let widest = self.life.opener_reach.entry(p).or_insert(0.0);
            *widest = widest.max(reach);
        } else if cur == 0 {
            self.life.opener_reach.remove(&p);
        }
        // The first opener books the recount that closes the lid once nobody really holds it.
        self.lid_count_changed(p, st, &name, (prev, cur), lid, Some(by));
    }

    /// True when a player or a golem really has the container at `p` open (the recount's search,
    /// with the reach counted so far), whatever the stored count says.
    pub(crate) fn container_has_users(&self, p: [i32; 3]) -> bool {
        let reach = self.life.opener_reach.get(&p).copied().unwrap_or(0.0);
        self.count_container_users(p, reach).0 > 0
    }

    /// Scheduled tick of a chest, barrel or Ender chest, booked while its lid is up: its real
    /// users are counted again (players whose menu shows it, golems busy with it), so an opener
    /// that left without closing (a golem pushed away mid-exchange, a player turned spectator)
    /// no longer holds the lid open. The recount plays the opening or closing without a source,
    /// signals the count again and books the next recount while someone remains.
    pub(crate) fn recheck_container_openers(&mut self, p: [i32; 3]) {
        let st = self.st(p);
        let name = self.state_name(st).trim_start_matches("minecraft:").to_owned();
        if !rechecks_openers(&name) {
            return;
        }
        let prev = self.life.openers.get(&p).copied().unwrap_or(0);
        let reach = self.life.opener_reach.get(&p).copied().unwrap_or(0.0);
        let (count, widest) = self.count_container_users(p, reach);
        self.set_opener_count(p, count);
        if count == 0 {
            self.life.opener_reach.remove(&p);
        } else {
            self.life.opener_reach.insert(p, widest);
        }
        let lid = recount_lid_move(prev, count);
        self.lid_count_changed(p, st, &name, (prev, count), lid, None);
        if count > 0 {
            self.schedule_tick(p, self.view().block(st), OPENERS_RECHECK_DELAY);
        }
    }

    /// Whether the block of state `st` recounts its openers on its scheduled tick.
    pub(crate) fn rechecks_openers_state(&self, st: u32) -> bool {
        rechecks_openers(self.state_name(st).trim_start_matches("minecraft:"))
    }

    fn set_opener_count(&mut self, p: [i32; 3], count: i32) {
        if count == 0 {
            self.life.openers.remove(&p);
        } else {
            self.life.openers.insert(p, count);
        }
    }

    /// Reach an opener brings to the recount's search: the player's block reach, 3 for a golem.
    fn opener_reach_of(&self, by: crate::mobs::mob::Ent) -> f64 {
        match by {
            crate::mobs::mob::Ent::Player => self.player_attribute("minecraft:block_interaction_range"),
            _ => GOLEM_CONTAINER_REACH,
        }
    }

    /// The players and golems that really have the container at `p` open, and the largest reach
    /// among them. `reach`: the largest reach counted so far (the golems' search box).
    fn count_container_users(&self, p: [i32; 3], reach: f64) -> (i32, f64) {
        let mut count = 0;
        let mut widest = 0.0f64;
        // Players: their menu shows this container (both halves for a double chest), spectators
        // left out. No distance test: the menu closes beyond the player's reach plus 4, so a
        // player still holding it always stands inside the search box.
        let shows = |m: Option<&crate::menus::Menu>| m.is_some_and(|m| m.block == Some(p) || m.block2 == Some(p));
        if self.player_stands_here() && self.game_mode != 3 && shows(self.life.menu.as_ref()) {
            count += 1;
            widest = widest.max(self.player_attribute("minecraft:block_interaction_range"));
        }
        for (_, c) in self.kept_players() {
            if self.stands_here(&c.client_world) && c.game_mode != 3 && shows(c.menu.as_ref()) {
                count += 1;
                // A guest's attributes are not installed: its base reach for its game mode.
                widest = widest.max(if c.game_mode == 1 { 5.0 } else { 4.5 });
            }
        }
        // Golems whose opened chest is this block or the other half of its double chest, their
        // box inside the block's box widened by the reach plus 4.
        let r = reach + 4.0;
        let fp = p.map(f64::from);
        let area = rc_physics::Aabb { min: fp.map(|v| v - r), max: fp.map(|v| v + 1.0 + r) };
        for m in self.mobs.list.iter() {
            let Some(c) = m.golem.opened_chest else { continue };
            let holds = c == p || self.chest_other_half(self.st(c), c) == Some(p);
            if holds && m.bbox().intersects(&area) {
                count += 1;
                widest = widest.max(GOLEM_CONTAINER_REACH);
            }
        }
        (count, widest)
    }

    /// Lid of the container at `p` after its opener count went from `counts.0` to `counts.1`
    /// (`source`: the opener who arrived or left, `None` for the recount): sound, block state and
    /// game event when `lid` opens or closes it, then the count signalled to the clients. An
    /// arrival that opens a recounted container books its first recount.
    fn lid_count_changed(
        &mut self,
        p: [i32; 3],
        st: u32,
        name: &str,
        (prev, cur): (i32, i32),
        lid: LidMove,
        source: Option<crate::mobs::mob::Ent>,
    ) {
        let book_recheck = source.is_some() && lid == LidMove::Opens && rechecks_openers(name);
        let block = self.view().block(st);
        let edge = lid != LidMove::Stays;
        let open = lid == LidMove::Opens;
        let center = [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.5];
        let event = if open { "minecraft:container_open" } else { "minecraft:container_close" };
        let verb = if open { "open" } else { "close" };
        if name.ends_with("shulker_box") {
            // Lid first, then event and sound for the first or the last.
            self.block_event(p, block, 1, cur);
            if edge {
                self.game_event_block(event, p, source, None);
                let pitch = self.mobs.rng.next_float() * 0.1 + 0.9;
                self.world_sound(&format!("minecraft:block.shulker_box.{verb}"), 4, center, 0.5, pitch);
            }
            return;
        }
        if edge {
            if name == "barrel" {
                let f = match self.prop(p, PropKey::Facing) {
                    Some("down") => [0.0, -0.5, 0.0],
                    Some("up") => [0.0, 0.5, 0.0],
                    Some("north") => [0.0, 0.0, -0.5],
                    Some("south") => [0.0, 0.0, 0.5],
                    Some("west") => [-0.5, 0.0, 0.0],
                    _ => [0.5, 0.0, 0.0],
                };
                let at = [center[0] + f[0], center[1] + f[1], center[2] + f[2]];
                let pitch = self.mobs.rng.next_float() * 0.1 + 0.9;
                self.world_sound(&format!("minecraft:block.barrel.{verb}"), 4, at, 0.5, pitch);
                if let Some(ns) = self.with_prop(st, PropKey::Open, if open { "true" } else { "false" }) {
                    self.set_update(p, ns);
                }
            } else if name == "ender_chest" {
                let pitch = self.mobs.rng.next_float() * 0.1 + 0.9;
                self.world_sound(&format!("minecraft:block.ender_chest.{verb}"), 4, center, 0.5, pitch);
            } else {
                // Chest: sound at the center of the pair, played by the half that is not "left".
                let ty = self.prop(p, PropKey::Type).unwrap_or_default();
                if ty != "left" {
                    let mut at = center;
                    if ty == "right"
                        && let Some((a, b)) = self.chest_pair(p)
                    {
                        let o = if a == p { b } else { a };
                        at[0] += f64::from(o[0] - p[0]) * 0.5;
                        at[2] += f64::from(o[2] - p[2]) * 0.5;
                    }
                    let set = if !name.contains("copper") {
                        "chest"
                    } else if name.contains("weathered") {
                        "copper_chest_weathered"
                    } else if name.contains("oxidized") {
                        "copper_chest_oxidized"
                    } else {
                        "copper_chest"
                    };
                    let pitch = self.mobs.rng.next_float() * 0.1 + 0.9;
                    self.world_sound(&format!("minecraft:block.{set}.{verb}"), 4, at, 0.5, pitch);
                }
            }
            self.game_event_block(event, p, source, None);
        }
        // Booked between the game event and the signal, where the game books it.
        if book_recheck {
            self.schedule_tick(p, block, OPENERS_RECHECK_DELAY);
        }
        if name.ends_with("chest") {
            self.block_event(p, block, 1, cur);
            if name == "trapped_chest" && prev != cur {
                // Trapped chest signal: neighbours warned, one orientation for both series
                // (redstone experiments), facing away from the chest's front.
                let front = self.view().facing(st).opposite();
                let orientation = self.experimental_orientation(Some(front), Some(crate::blocks::Dir::Up));
                self.update_neighbors_oriented(p, block, orientation);
                self.update_neighbors_oriented([p[0], p[1] - 1, p[2]], block, orientation);
            }
        }
    }
}

/// Ticks between two recounts of a container's openers.
const OPENERS_RECHECK_DELAY: i32 = 5;

/// What a change of a container's opener count does to its lid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LidMove {
    Opens,
    Closes,
    Stays,
}

/// Opener count after an arrival (`delta` = 1) or a departure (−1), and what the lid does.
/// Quirk of 26.3 (docs/quirks-to-reproduce.md): the count is never held at 0, so a departure the
/// arrival did not count (a player who opened as a spectator) takes it to −1; the next arrival
/// then only brings it back to 0, without opening the lid. A Shulker box starts again from 0 on an
/// arrival, and closes on every departure that leaves it at 0 or below.
fn opener_count_moved(prev: i32, delta: i32, shulker: bool) -> (i32, LidMove) {
    if shulker {
        let cur = if delta > 0 { prev.max(0) + 1 } else { prev - 1 };
        let lid = match delta > 0 {
            true if cur == 1 => LidMove::Opens,
            false if cur <= 0 => LidMove::Closes,
            _ => LidMove::Stays,
        };
        return (cur, lid);
    }
    let cur = prev + delta;
    let lid = match delta > 0 {
        true if prev == 0 => LidMove::Opens,
        false if cur == 0 => LidMove::Closes,
        _ => LidMove::Stays,
    };
    (cur, lid)
}

/// What the lid does when a recount finds `count` users where `prev` were counted: it opens
/// only from 0, and closes whenever nobody is found while the count said otherwise (−1 included).
fn recount_lid_move(prev: i32, count: i32) -> LidMove {
    if count == prev {
        LidMove::Stays
    } else if count == 0 {
        LidMove::Closes
    } else if prev == 0 {
        LidMove::Opens
    } else {
        LidMove::Stays
    }
}

/// How far a copper golem reaches the chest it works with.
const GOLEM_CONTAINER_REACH: f64 = 3.0;

/// Containers that recount their openers on a scheduled tick (`short`: block name without its
/// namespace): chests of every kind, barrels, Ender chests. A Shulker box only counts arrivals and
/// departures.
fn rechecks_openers(short: &str) -> bool {
    short.ends_with("chest") || short == "barrel"
}

/// Containers with a lock.
fn lockable(short: &str) -> bool {
    matches!(
        short,
        "chest"
            | "trapped_chest"
            | "barrel"
            | "dispenser"
            | "dropper"
            | "hopper"
            | "furnace"
            | "blast_furnace"
            | "smoker"
            | "brewing_stand"
            | "crafter"
            | "beacon"
    ) || short.ends_with("shulker_box")
        || short.ends_with("copper_chest")
}

/// Default name of a container, translation key.
fn default_title(short: &str) -> &'static str {
    match short {
        "barrel" => "container.barrel",
        "dispenser" => "container.dispenser",
        "dropper" => "container.dropper",
        "hopper" => "container.hopper",
        "furnace" => "container.furnace",
        "blast_furnace" => "container.blast_furnace",
        "smoker" => "container.smoker",
        "brewing_stand" => "container.brewing",
        "crafter" => "container.crafter",
        "beacon" => "container.beacon",
        s if s.ends_with("shulker_box") => "container.shulkerBox",
        _ => "container.chest",
    }
}

/// Total cooking time.
pub fn total_time(cooking: i32, speed: f32) -> i32 {
    if speed > 0.0 { (cooking as f32 / speed).ceil() as i32 } else { cooking }
}

#[cfg(test)]
mod tests {
    use crate::bench_kit::cmd;
    use crate::blocks::probe::Probe;
    use crate::player::Stack;
    use crate::tests_g3f13::open;

    /// Burning furnace at `q`: 5 raw iron, 2 coal, an iron ingot already out, 200 ticks per item.
    fn burning_furnace(p: &mut Probe, q: [i32; 3]) {
        cmd(
            p,
            &format!(
                "setblock {} {} {} minecraft:furnace{{cooking_total_time:200,Items:[\
                 {{Slot:0b,id:\"minecraft:raw_iron\",count:5}},{{Slot:1b,id:\"minecraft:coal\",count:2}},\
                 {{Slot:2b,id:\"minecraft:iron_ingot\",count:1}}]}}",
                q[0], q[1], q[2]
            ),
        );
    }

    fn thrown(p: &Probe, id: &str) -> i32 {
        p.s.life.drops.iter().filter(|d| d.stack.id == id).map(|d| d.stack.count).sum()
    }

    /// The player's break of a furnace and of a brewing stand throws their contents once: the
    /// contents first, then the removal, which finds nothing left (before: the removal threw the
    /// stored `Items` a second time).
    #[test]
    fn broken_furnace_and_brewing_stand_throw_their_contents_once() {
        let (mut p, _dir) = open("contents-once");
        cmd(&mut p, "setblock 6 -60 4 minecraft:furnace{Items:[{Slot:0b,id:\"minecraft:raw_iron\",count:5}]}");
        cmd(&mut p, "setblock 8 -60 4 minecraft:brewing_stand{Items:[{Slot:3b,id:\"minecraft:nether_wart\",count:4}]}");
        let air = p.s.air();
        for at in [[6, -60, 4], [8, -60, 4]] {
            p.s.container_broken(at);
            p.s.set_block(at, air, crate::blocks::flag::ALL);
        }
        let counts = (thrown(&p, "minecraft:raw_iron"), thrown(&p, "minecraft:nether_wart"));
        assert_eq!(counts, (5, 4), "furnace, then brewing stand contents");
    }

    /// A burning furnace's progress reaches its block entity whenever its chunk is saved: for a
    /// block changed there, or for another furnace marked in it. Like the game, which writes a
    /// chunk only once something marked it but then stores its furnaces' live state; a chunk that
    /// nothing marked is not written, its furnace's progress included.
    #[test]
    fn furnace_progress_is_saved_with_its_chunk() {
        let (mut p, _dir) = open("furnace-progress");
        let (a, b) = ([6, -60, 4], [9, -60, 4]);
        burning_furnace(&mut p, a);
        burning_furnace(&mut p, b);
        let ticks = |p: &mut Probe, n: usize| {
            for _ in 0..n {
                p.s.furnace_tick(a);
                p.s.furnace_tick(b);
            }
        };
        let stored = |p: &Probe| p.s.block_entity(a).and_then(|be| crate::nbtio::int(be, "cooking_time_spent"));
        let chunk_dirty = |p: &Probe| p.s.chunks.values().flatten().any(|c| c.dirty);
        let clear = |p: &mut Probe| p.s.chunks.values_mut().flatten().for_each(|c| c.dirty = false);
        // Lit on the first tick (a change that marks), saved.
        ticks(&mut p, 1);
        p.s.flush_furnaces();
        clear(&mut p);
        assert_eq!(stored(&p), Some(1));
        // Cooking alone marks nothing: not saved.
        ticks(&mut p, 10);
        p.s.flush_furnaces();
        assert!(!chunk_dirty(&p), "a furnace's progress alone marked its chunk");
        assert_eq!(stored(&p), Some(1));
        // A block changed in the chunk: saved with the furnace's progress.
        cmd(&mut p, "setblock 7 -60 4 minecraft:stone");
        p.s.flush_furnaces();
        assert_eq!(stored(&p), Some(11), "chunk saved with a stale furnace");
        clear(&mut p);
        // Another furnace of the chunk marked: same.
        ticks(&mut p, 5);
        if let Some(f) = p.s.life.furnaces.get_mut(&b) {
            f.dirty = true;
        }
        p.s.flush_furnaces();
        assert_eq!(stored(&p), Some(16), "chunk saved by another furnace with a stale one");
    }

    /// A burning furnace's tick allocates nothing while an item cooks (before: the ingredient,
    /// the recipe and its result were copied on every tick).
    #[test]
    fn cooking_tick_does_not_allocate() {
        let (mut p, _dir) = open("furnace-allocations");
        let a = [6, -60, 4];
        burning_furnace(&mut p, a);
        // Lit, then one steady tick.
        p.s.furnace_tick(a);
        p.s.furnace_tick(a);
        let before = crate::test_alloc::allocations();
        for _ in 0..20 {
            p.s.furnace_tick(a);
        }
        assert_eq!(crate::test_alloc::allocations() - before, 0, "allocations over 20 cooking ticks");
        let f = &p.s.life.furnaces[&a];
        assert_eq!((f.timer, f.items[2].as_ref().map(|s| s.count)), (22, Some(1)), "still cooking the first item");
    }

    /// The open menu of a chest minecart follows its contents changed from elsewhere (hopper,
    /// dispenser, command): re-read before each click and send, then written back unchanged
    /// (before: never re-read, the next click wrote the stale copy back into the minecart).
    #[test]
    fn minecart_menu_follows_contents_changed_elsewhere() {
        let (mut p, _dir) = open("cart-menu");
        cmd(&mut p, "summon minecraft:chest_minecart 3.5 -60 0.5 {NoGravity:1b,Items:[{Slot:0b,id:\"minecraft:dirt\",count:5}]}");
        let id = p.s.carts.list.iter().flatten().find(|c| !c.removed).map(|c| c.id).expect("chest minecart");
        assert!(p.s.cart_interact(id, 0));
        assert_eq!(p.s.life.menu.as_ref().and_then(|m| m.cart), Some(id), "menu open");
        let stone = Stack { id: "minecraft:stone".into(), count: 2, components: None };
        if let Some(c) = p.s.cart_mut(id) {
            c.items[0] = None;
            c.items[1] = Some(stone.clone());
        }
        p.s.pull_menu();
        let own = p.s.life.menu.as_ref().map(|m| m.own[..2].to_vec());
        assert_eq!(own, Some(vec![None, Some(stone.clone())]), "menu copy re-read");
        if let Some(m) = &mut p.s.life.menu {
            m.own_dirty = true;
        }
        p.s.sync_container_back();
        let items = p.s.cart_ref(id).map(|c| c.items[..2].to_vec());
        assert_eq!(items, Some(vec![None, Some(stone)]), "the change from elsewhere kept");
    }

    /// Closing the menu of a chest minecart keeps what changed in it since the last re-reading (a
    /// hopper ticks after the menus are sent; before: the stale copy was written back, the item
    /// taken came back and the item brought was lost), and still writes a change of the menu that
    /// was not copied back yet.
    #[test]
    fn closing_a_minecart_menu_keeps_changes_made_elsewhere() {
        let (mut p, _dir) = open("cart-menu-close");
        cmd(&mut p, "summon minecraft:chest_minecart 3.5 -60 0.5 {NoGravity:1b,Items:[{Slot:0b,id:\"minecraft:dirt\",count:5}]}");
        let id = p.s.carts.list.iter().flatten().find(|c| !c.removed).map(|c| c.id).expect("chest minecart");
        let stone = Stack { id: "minecraft:stone".into(), count: 2, components: None };
        assert!(p.s.cart_interact(id, 0));
        let c = p.s.cart_mut(id).expect("chest minecart");
        c.items[0] = None;
        c.items[1] = Some(stone.clone());
        p.s.close_menu(false);
        assert!(p.s.life.menu.is_none(), "menu closed");
        let items = p.s.cart_ref(id).map(|c| c.items[..2].to_vec());
        assert_eq!(items, Some(vec![None, Some(stone.clone())]), "the change from elsewhere kept");

        assert!(p.s.cart_interact(id, 0));
        let m = p.s.life.menu.as_mut().expect("menu open again");
        m.own[2] = m.own[1].take();
        m.own_dirty = true;
        p.s.close_menu(false);
        let items = p.s.cart_ref(id).map(|c| c.items[..3].to_vec());
        assert_eq!(items, Some(vec![None, None, Some(stone)]), "the menu's own change written");
    }

    /// Same as `closing_a_minecart_menu_keeps_changes_made_elsewhere` for the containers that are
    /// blocks: a chest (block entity) and a furnace (live slots).
    #[test]
    fn closing_a_block_menu_keeps_changes_made_elsewhere() {
        let (mut p, _dir) = open("block-menu-close");
        for (at, block) in [([1, -60, 2], "chest"), ([2, -60, 2], "furnace")] {
            let [x, y, z] = at;
            cmd(&mut p, &format!("setblock {x} {y} {z} minecraft:{block}"));
            cmd(&mut p, &format!("item replace block {x} {y} {z} container.0 with minecraft:raw_iron 5"));
            assert!(p.s.use_block(at), "{block}: no menu");
            // Changed at the source like a hopper does (a command would re-read the menu).
            let four = Some(Stack { id: "minecraft:raw_iron".into(), count: 4, components: None });
            if let Some(f) = p.s.life.furnaces.get_mut(&at) {
                f.items[0] = four;
            } else {
                super::write_items(p.s.be_get_mut(at).expect("block entity"), &[four]);
            }
            let shown = p.s.life.menu.as_ref().and_then(|m| m.own[0].as_ref().map(|s| s.count));
            assert_eq!(shown, Some(5), "{block}: the menu's copy is the older one");
            p.s.close_menu(false);
            assert!(p.s.life.menu.is_none(), "{block}: menu closed");
            let left = match p.s.live_items(at) {
                Some(live) => live[0].as_ref().map(|s| s.count),
                None => p.s.source_stacks(at)[0].as_ref().map(|s| s.count),
            };
            assert_eq!(left, Some(4), "{block}: the item taken elsewhere came back");
        }
    }

    /// A click in the recipe book of a furnace starts from what the furnace holds now, not from
    /// the menu's copy (hoppers and cooking run after the menus are sent): an ingot taken
    /// meanwhile does not come back, an ingredient brought is not lost, and a furnace already
    /// broken, its contents thrown, gives nothing to the player.
    #[test]
    fn furnace_recipe_book_acts_on_the_current_contents() {
        let (mut p, _dir) = open("furnace-book-source");
        let recipe = "minecraft:iron_ingot_from_smelting_raw_iron";
        p.s.life.known.insert(recipe.to_owned());
        let i = p.s.life.recipes.index(recipe).expect("smelting recipe");
        let shown = p.s.life.recipes.displays(i).start;
        let (raw, ingot) = ("minecraft:raw_iron", "minecraft:iron_ingot");
        let stack = |id: &str, count| Some(Stack { id: id.into(), count, components: None });
        let open_furnace = |p: &mut Probe, x: i32, items: [Option<Stack>; 3]| {
            let at = [x, -60, 2];
            cmd(p, &format!("setblock {x} -60 2 minecraft:furnace"));
            p.s.ensure_furnace_at(at);
            p.s.life.furnaces.get_mut(&at).expect("furnace").items = items;
            assert!(p.s.use_block(at), "no menu");
            at
        };
        // (Player, furnace, thrown on the ground.)
        let held = |p: &Probe, at: [i32; 3], id: &str| {
            let sum = |l: &[Option<Stack>]| l.iter().flatten().filter(|s| s.id == id).map(|s| s.count).sum::<i32>();
            (sum(&p.s.slots), p.s.life.furnaces.get(&at).map_or(0, |f| sum(&f.items)), thrown(p, id))
        };
        // Sources changed directly, like a hopper does (a command would re-read the menu).
        let at = open_furnace(&mut p, 1, [None, None, stack(ingot, 1)]);
        p.s.life.furnaces.get_mut(&at).expect("furnace").items[2] = None;
        p.s.place_recipe(p.s.current_window(), shown, false);
        let taken = held(&p, at, ingot);

        let at = open_furnace(&mut p, 2, [None, None, None]);
        p.s.life.furnaces.get_mut(&at).expect("furnace").items[0] = stack(raw, 5);
        p.s.place_recipe(p.s.current_window(), shown, false);
        let brought = held(&p, at, raw);

        let at = open_furnace(&mut p, 0, [None, None, stack(ingot, 3)]);
        p.s.container_broken(at);
        let air = p.s.air();
        p.s.set_block(at, air, crate::blocks::flag::ALL);
        assert!(p.s.life.menu.is_some(), "menu closed before the click");
        p.s.place_recipe(p.s.current_window(), shown, false);
        let broken = held(&p, at, ingot);

        assert_eq!(
            (taken, brought, broken),
            ((0, 0, 0), (0, 5, 0), (0, 0, 3)),
            "ingot taken, raw iron brought, furnace broken"
        );
    }
}
