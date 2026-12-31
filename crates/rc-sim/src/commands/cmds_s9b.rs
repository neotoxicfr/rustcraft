//! Commands rewritten or completed by S9 (`commands.md` § 6.4): `loot` (all sources
//! and targets), `item` (replace, fill, override, modify; slot ranges), `attribute`
//! (modifiers, computed value, base reset).

use std::sync::Arc;

use rc_proto::nbt::Nbt;
use serde_json::Value;

use super::cmds_basic::Track;
use super::cmds_data::{equipment_index, slot_ids};
use super::ents::E;
use super::slot_sources::{After, SlotArg, Supply};
use super::src::{Fail, Src};
use super::text;
use super::{Parsed, R, Seg, args};
use crate::mobs::gear::{bag_get, bag_mut, bag_size};
use crate::player::equipment_slot;
use crate::mobs::mob::Mob;
use crate::mobs::mounts::chested;
use crate::player::Stack;
use crate::progress::pred::{Ctx as PCtx, Dmg, Who};
use crate::server::Server;
use crate::tr;

/// Fields of free data: the game also reads them from their text, the only JSON that keeps the
/// number types a command wrote (`{a:1}` is an int, the JSON number 1 a byte).
fn is_free_data(key: &str) -> bool {
    let key = key.strip_prefix("minecraft:").unwrap_or(key);
    matches!(key, "custom_data" | "entity_data" | "block_entity_data" | "bucket_entity_data" | "nbt" | "tag")
}

/// NBT (SNBT of a command) → codec JSON (bytes 0/1 read as booleans, free data kept as its text).
pub fn nbt_to_json(n: &Nbt) -> Value {
    match n {
        Nbt::Byte(b) if *b == 0 || *b == 1 => Value::Bool(*b == 1),
        Nbt::Byte(b) => Value::from(*b),
        Nbt::Short(v) => Value::from(*v),
        Nbt::Int(v) => Value::from(*v),
        Nbt::Long(v) => Value::from(*v),
        Nbt::Float(v) => serde_json::Number::from_f64(f64::from(*v)).map_or(Value::Null, Value::Number),
        Nbt::Double(v) => serde_json::Number::from_f64(*v).map_or(Value::Null, Value::Number),
        Nbt::String(s) => Value::String(s.clone()),
        Nbt::List(l) => Value::Array(l.iter().map(nbt_to_json).collect()),
        Nbt::ByteArray(a) => Value::Array(a.iter().map(|x| Value::from(*x)).collect()),
        Nbt::IntArray(a) => Value::Array(a.iter().map(|x| Value::from(*x)).collect()),
        Nbt::LongArray(a) => Value::Array(a.iter().map(|x| Value::from(*x)).collect()),
        Nbt::Compound(f) => {
            let value = |k: &str, v: &Nbt| match v {
                Nbt::Compound(_) if is_free_data(k) => Value::String(super::snbt::to_snbt(v)),
                v => nbt_to_json(v),
            };
            Value::Object(f.iter().map(|(k, v)| (k.clone(), value(k, v))).collect())
        }
        #[allow(unreachable_patterns)]
        _ => Value::Null,
    }
}

/// Slot designated by a range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slot {
    /// Index in the player's menu 0.
    Player(usize),
    /// A player's equipment slot (held hand, other hand, armor) reached through the equipment,
    /// index in the player's menu 0: a write equips the stack, with its sound and game event.
    PlayerEquipment(usize),
    Ender(usize),
    /// Stack on the player's cursor, in its open menu.
    Cursor,
    /// Equipment of a mob (network order: main hand, off hand, feet, legs, chest, head, body, saddle).
    Mob(i32, usize),
    /// Bag of a villager, a wandering trader, a piglin or a pillager.
    MobBag(i32, usize),
    /// The chest a donkey, a mule or a llama carries, seen as one item.
    MountChest(i32),
    /// Slot of that chest.
    Mount(i32, usize),
    /// Slot of a chest or hopper minecart, a chest boat or raft.
    Cart(i32, usize),
    /// Slot of a container.
    Block([i32; 3], usize),
    /// Item on the ground (its stack).
    Drop(i32),
    /// What an arrow or a trident is picked up as, what a fireball looks like.
    Proj(i32),
    /// Stack stored in the NBT of another entity: field, then optional subfield (frame:
    /// `Item`; armor stand: `equipment.<slot>`).
    Nbt(E, &'static str, Option<&'static str>),
}

/// Target of an item command.
#[derive(Debug, Clone)]
pub enum Holder {
    Ents(Vec<E>),
    Block([i32; 3]),
}

/// One container's slots decoded once for the reads of a command (`RUSTCRAFT_OPT_SLOTVIEW`),
/// where `container_item` decodes them again at every read. A write by the command reads its
/// slot again from the container (the container's own write rules decide what it holds).
#[derive(Default)]
pub(crate) struct SlotView {
    at: Option<[i32; 3]>,
    items: Vec<Option<Stack>>,
}

/// Equipment field of an armor stand for each equipment slot (order of
/// `equipment_index`: main hand, other hand, feet, legs, chest, head, body, saddle).
const EQUIP_KEYS: [&str; 8] = ["mainhand", "offhand", "feet", "legs", "chest", "head", "body", "saddle"];

impl Server {
    /// Slots of an entity for a slot name: identifiers from the game's slot table
    /// (`slot_ids`), then what each kind of entity stores under each identifier. A slot that
    /// the entity does not have is omitted.
    pub(crate) fn entity_slot_range(&self, e: E, name: &str) -> Vec<Slot> {
        self.entity_slots(e, slot_ids(name))
    }

    /// Slots of an entity for slot identifiers of the game's table (one that the entity does
    /// not have is omitted).
    pub(crate) fn entity_slots(&self, e: E, ids: impl IntoIterator<Item = i32>) -> Vec<Slot> {
        let ids = ids.into_iter();
        match e {
            E::Player => ids.filter_map(|id| player_slot(self.held, id)).collect(),
            // Read through `slot_get_of`, written with that player installed (`slot_set_of`).
            E::OtherPlayer(p) => match self.other_player(p) {
                Some(c) => ids.filter_map(|id| player_slot(c.held, id)).collect(),
                None => Vec::new(),
            },
            E::Mob(m) => match self.mobs.mob_ref_any(m) {
                Some(mob) => ids.filter_map(|id| mob_slot(mob, id)).collect(),
                None => Vec::new(),
            },
            E::Item(i) => ids.filter(|&id| id == 0).map(|_| Slot::Drop(i)).collect(),
            E::Other(i) if let Some(c) = self.cart_ref(i) => {
                let size = c.kind.container_size() as i32;
                ids.filter(|id| (0..size).contains(id)).map(|id| Slot::Cart(i, id as usize)).collect()
            }
            E::Other(i) if self.proj_item(i).is_some() => {
                ids.filter(|&id| id == 0).map(|_| Slot::Proj(i)).collect()
            }
            E::Other(_) => match self.ent_type(e).as_str() {
                "minecraft:item_frame" | "minecraft:glow_item_frame" => {
                    ids.filter(|&id| id == 0).map(|_| Slot::Nbt(e, "Item", None)).collect()
                }
                "minecraft:item_display" => ids.filter(|&id| id == 0).map(|_| Slot::Nbt(e, "item", None)).collect(),
                // Living entities in the game: same equipment slots as a mob.
                "minecraft:armor_stand" | "minecraft:mannequin" => {
                    ids.filter_map(equipment_index).map(|k| Slot::Nbt(e, "equipment", Some(EQUIP_KEYS[k]))).collect()
                }
                _ => Vec::new(),
            },
            E::Orb(_) => Vec::new(),
        }
    }

    /// Slots of a container: identifiers of the slot table below its size.
    pub(crate) fn block_slot_range(&self, p: [i32; 3], name: &str) -> Vec<Slot> {
        let size = self.command_container_size(p);
        slot_ids(name)
            .into_iter()
            .filter(|&i| i >= 0 && (i as usize) < size)
            .map(|i| Slot::Block(p, i as usize))
            .collect()
    }

    fn command_container_size(&self, p: [i32; 3]) -> usize {
        container_size(self.be_get(p).and_then(|b| b.get("id")).and_then(Nbt::as_str).unwrap_or(""))
    }

    /// Block entity that is an item container for the commands.
    fn is_container(&self, p: [i32; 3]) -> bool {
        self.be_get(p).is_some_and(|be| is_container_id(be.get("id").and_then(Nbt::as_str).unwrap_or("")))
    }

    /// The game's placement test of slot `i` of the container at `p` for the commands (no
    /// face): that of the hoppers' containers (furnace, brewing stand, jukebox, crafter), Shulker
    /// boxes accepting boxes outside a face; the chiseled bookshelf takes one book per empty
    /// slot, the shelf a stack below its size.
    fn container_accepts(&self, p: [i32; 3], i: usize, item: &Stack) -> bool {
        let id = self.be_get(p).and_then(|b| b.get("id")).and_then(Nbt::as_str).unwrap_or("");
        let cur = || self.slot_get(Slot::Block(p, i));
        match id.trim_start_matches("minecraft:") {
            "chiseled_bookshelf" => self.life.items.has_tag("minecraft:bookshelf_books", &item.id) && cur().is_none(),
            "shelf" => cur().is_none_or(|c| c.count < self.life.items.max_stack(item).min(99)),
            _ => self.command_can_place(p, i, item),
        }
    }

    /// Slot read by a command (`item`, `execute if items`, `loot insert`): like the game's
    /// container read, a sealed loot container (block or vehicle) draws its loot first.
    pub(crate) fn command_slot_get(&mut self, s: Slot) -> Option<Stack> {
        match s {
            Slot::Block(p, _) => {
                self.unseal_for_access(p);
            }
            Slot::Cart(id, _) => self.unseal_cart(id),
            _ => {}
        }
        self.slot_get(s)
    }

    /// The sealed loot of vehicle `id` drawn into its slots, without a player.
    fn unseal_cart(&mut self, id: i32) {
        if self.cart_ref(id).is_some_and(|c| c.loot.is_some())
            && let Some((i, mut c)) = self.cart_take(id)
        {
            self.cart_unpack_loot(&mut c, false);
            self.cart_put(i, c);
        }
    }

    /// [`Server::slot_get`] for a slot `entity_slots` gave for entity `e`: another player's is
    /// read in its kept state.
    pub(crate) fn slot_get_of(&self, e: Option<E>, s: Slot) -> Option<Stack> {
        let Some(E::OtherPlayer(id)) = e else { return self.slot_get(s) };
        let c = self.other_player(id)?;
        match s {
            Slot::Player(i) | Slot::PlayerEquipment(i) => c.slots.get(i).cloned().flatten(),
            Slot::Ender(i) => c.vit.ender.get(i).cloned().flatten(),
            Slot::Cursor => c.menu.as_ref().unwrap_or(&c.inv_menu).carried.clone(),
            _ => None,
        }
    }

    /// [`Server::command_slot_read`] of a slot of entity `e` (`None`: of a block).
    pub(super) fn command_slot_read_of(&mut self, e: Option<E>, s: Slot, view: &mut SlotView) -> Option<Stack> {
        match e {
            Some(E::OtherPlayer(_)) => self.slot_get_of(e, s),
            _ => self.command_slot_read(s, view),
        }
    }

    /// [`Server::command_slot_write`] of a slot of entity `e` (`None`: of a block): another
    /// player's is written with that player installed.
    pub(super) fn command_slot_write_of(&mut self, e: Option<E>, s: Slot, v: Option<Stack>, view: &mut SlotView) -> bool {
        match e {
            Some(p @ E::OtherPlayer(_)) => self.on_player(p, |sv| sv.slot_set(s, v)).unwrap_or(false),
            _ => self.command_slot_write(s, v, view),
        }
    }

    /// The stack of a slot of entity `e` (`None`: of a block) after a change of what it holds: it
    /// never left the slot, so nothing is accepted, equipped or put in a frame.
    pub(super) fn command_slot_rewrite(&mut self, e: Option<E>, s: Slot, v: Stack, view: &mut SlotView) {
        match s {
            Slot::PlayerEquipment(i) => {
                self.command_slot_write_of(e, Slot::Player(i), Some(v), view);
            }
            Slot::Mob(id, i) => {
                if let Some(m) = self.mobs.get_mut(id) {
                    m.equipment[i] = Some(v);
                    m.needs_sync = true;
                }
            }
            Slot::Nbt(of, k, sub) => self.write_entity_compound_slot(of, k, sub, Some(&v)),
            _ => {
                self.command_slot_write_of(e, s, Some(v), view);
            }
        }
    }

    /// Menus of the players a command wrote to: the installed one, then the others of `h`.
    fn broadcast_menus_of(&mut self, h: &Holder) {
        self.broadcast_menus();
        if let Holder::Ents(es) = h {
            let others: Vec<E> = es.iter().copied().filter(|e| matches!(e, E::OtherPlayer(_))).collect();
            self.on_each_player(&others, Server::broadcast_menus);
        }
    }

    /// `command_slot_get` through `view`: a container is decoded at its first read (which draws
    /// its sealed loot, like every read) and read from the copy afterwards.
    pub(crate) fn command_slot_read(&mut self, s: Slot, view: &mut SlotView) -> Option<Stack> {
        match s {
            Slot::Block(p, i) if self.cmd.paths.slot_view => {
                if view.at != Some(p) {
                    self.unseal_for_access(p);
                    view.items = self.container_slots_as_read(p, self.command_container_size(p));
                    view.at = Some(p);
                }
                view.items.get(i).cloned().flatten()
            }
            _ => self.command_slot_get(s),
        }
    }

    /// `slot_set` keeping `view` right: the written slot is read again from the container.
    pub(crate) fn command_slot_write(&mut self, s: Slot, v: Option<Stack>, view: &mut SlotView) -> bool {
        let written = self.slot_set(s, v);
        self.slot_view_reread(s, view);
        written
    }

    /// A slot of `view`'s container changed by the command: read again.
    fn slot_view_reread(&self, s: Slot, view: &mut SlotView) {
        if let Slot::Block(p, i) = s
            && view.at == Some(p)
            && let Some(slot) = view.items.get_mut(i)
        {
            *slot = self.container_item(p, i, self.command_container_size(p));
        }
    }

    pub(crate) fn slot_get(&self, s: Slot) -> Option<Stack> {
        match s {
            Slot::Player(i) | Slot::PlayerEquipment(i) => self.slots.get(i).cloned().flatten(),
            Slot::Ender(i) => self.life.vit.ender.get(i).cloned().flatten(),
            Slot::Cursor => self.life.menu.as_ref().unwrap_or(&self.life.inv_menu).carried.clone(),
            Slot::MobBag(id, _) | Slot::MountChest(id) | Slot::Mount(id, _) | Slot::Mob(id, _) => {
                self.mobs.mob_ref_any(id).and_then(|m| mob_slot_get(m, s))
            }
            Slot::Cart(id, i) => self.cart_ref(id).and_then(|c| c.items.get(i).cloned().flatten()),
            Slot::Block(p, i) => self.container_item(p, i, self.command_container_size(p)),
            Slot::Drop(i) => self.life.drops.iter().find(|d| d.id == i).map(|d| d.stack.clone()),
            Slot::Proj(i) => self.proj_item(i).cloned(),
            Slot::Nbt(e, k, sub) => {
                let n = self.ent_nbt(e);
                let v = n.get(k)?;
                Stack::from_nbt(match sub {
                    Some(s) => v.get(s)?,
                    None => v,
                })
            }
        }
    }

    pub(crate) fn slot_set(&mut self, s: Slot, v: Option<Stack>) -> bool {
        let v = v.filter(|x| x.count > 0 && x.id != "minecraft:air");
        match s {
            // Player armor: same equipment rule as the mobs.
            Slot::PlayerEquipment(i)
                if (2..8)
                    .find(|&k| equipment_slot(self.held, k) == i)
                    .is_some_and(|k| !self.equipment_accepts(E::Player, k, v.as_ref())) =>
            {
                false
            }
            Slot::PlayerEquipment(i) if i < self.slots.len() => {
                let old = std::mem::replace(&mut self.slots[i], v.clone());
                // Written through the equipment, like the game: the equip sound and game event,
                // in the player's own world even for a command run in another dimension.
                self.in_players_world(|s| s.on_equip_item(i, old.as_ref(), v.as_ref()));
                self.trig_inventory_scan();
                true
            }
            Slot::PlayerEquipment(_) => false,
            Slot::Player(i) => {
                if i < self.slots.len() {
                    self.slots[i] = v;
                    // A slot of the 2×2 grid: its result follows at once.
                    if (1..=4).contains(&i) {
                        self.with_menu_result(false);
                    }
                    // The game broadcasts the menu at once: `inventory_changed` before the message.
                    self.trig_inventory_scan();
                    true
                } else {
                    false
                }
            }
            Slot::Ender(i) => {
                let v = self.capped(v);
                if i < self.life.vit.ender.len() {
                    self.life.vit.ender[i] = v;
                    true
                } else {
                    false
                }
            }
            Slot::Cursor => {
                self.life.menu.as_mut().unwrap_or(&mut self.life.inv_menu).carried = v;
                true
            }
            // Bags and chests: the stack is cut to its item's maximum; no sound, no event.
            Slot::MobBag(id, i) => {
                let v = self.capped(v);
                let Some(bag) = self.mobs.get_mut(id).and_then(bag_mut) else { return false };
                if bag.len() <= i {
                    bag.resize(i + 1, None);
                }
                bag[i] = v;
                true
            }
            // Only a chest (however many) or nothing. The state it is already in changes nothing;
            // a chest taken away goes with its contents.
            Slot::MountChest(id) => {
                if v.as_ref().is_some_and(|s| s.id != "minecraft:chest") {
                    return false;
                }
                let Some(m) = self.mobs.get_mut(id) else { return false };
                if m.mount.chest != v.is_some() {
                    m.mount.chest = v.is_some();
                    crate::mobs::mounts::create_inventory(m);
                    m.sync_data();
                }
                true
            }
            Slot::Mount(id, i) => {
                let v = self.capped(v);
                let Some(slot) = self.mobs.get_mut(id).and_then(|m| m.mount.inventory.get_mut(i)) else { return false };
                *slot = v;
                true
            }
            Slot::Cart(id, i) => {
                self.unseal_cart(id);
                let v = self.capped(v);
                let Some(slot) = self.cart_mut(id).and_then(|c| c.items.get_mut(i)) else { return false };
                *slot = v;
                true
            }
            Slot::Mob(id, i) if !self.equipment_accepts(E::Mob(id), i, v.as_ref()) => false,
            Slot::Nbt(e, "equipment", Some(k))
                if !self.equipment_accepts(e, EQUIP_KEYS.iter().position(|x| *x == k).unwrap_or(0), v.as_ref()) =>
            {
                false
            }
            // Written through the living entity's equipment, like the game: its equip sound and
            // game event.
            Slot::Mob(id, i) => {
                let Some(at) = self.mobs.index_of(id) else { return false };
                let Some(mut m) = self.mobs.list.take(at) else { return false };
                self.mob_set_item_slot(&mut m, i, v);
                m.needs_sync = true;
                self.mobs.list.put(at, m);
                true
            }
            // The container's own slot write (not a reload of its whole data).
            Slot::Block(p, i) => {
                let size = self.command_container_size(p);
                if self.be_get(p).is_none() || i >= size {
                    return false;
                }
                self.container_set_item(p, i, size, v);
                true
            }
            // Emptied stack: the game's item on the ground takes it and is discarded at its own
            // tick, before any client is told; ours leaves at once (the removal its clients get).
            Slot::Drop(i) => match (self.life.drops.iter_mut().find(|d| d.id == i), v) {
                (Some(d), Some(st)) => {
                    d.stack = st;
                    true
                }
                (Some(_), None) => {
                    self.ent_kill(E::Item(i));
                    true
                }
                (None, _) => false,
            },
            Slot::Proj(i) => self.proj_set_item(i, v),
            // An armor stand's or a mannequin's equipment: the living entity's reaction too.
            Slot::Nbt(e, "equipment", Some(slot)) => {
                let old = self.slot_get(s);
                self.write_entity_compound_slot(e, "equipment", Some(slot), v.as_ref());
                let n = self.ent_nbt(e);
                self.living_decoration_equip_reaction(self.ent_id(e), &n, slot, old.as_ref(), v.as_ref());
                true
            }
            // A frame takes one item, with its sound and the comparators' update.
            Slot::Nbt(e, "Item", None) => {
                let one = v.map(|s| Stack { count: 1, ..s });
                self.write_entity_compound_slot(e, "Item", None, one.as_ref());
                self.frame_item_reaction(self.ent_id(e));
                true
            }
            Slot::Nbt(e, k, sub) => {
                self.write_entity_compound_slot(e, k, sub, v.as_ref());
                true
            }
        }
    }

    /// The stack cut to its item's maximum size.
    fn capped(&self, v: Option<Stack>) -> Option<Stack> {
        v.map(|s| Stack { count: s.count.min(self.life.items.max_stack(&s)), ..s })
    }

    /// Writes stack `v` (or removes it) at field `k` (or `k.sub`) of entity `e`'s compound.
    pub(super) fn write_entity_compound_slot(&mut self, e: E, k: &str, sub: Option<&str>, v: Option<&Stack>) {
        let mut n = self.ent_nbt(e);
        let put = |c: &mut Nbt, key: &str| match v {
            Some(st) => crate::nbtio::set(c, key, st.to_nbt(None)),
            None => crate::nbtio::remove(c, key),
        };
        match sub {
            Some(s) => {
                let mut c = n.get(k).cloned().unwrap_or(Nbt::Compound(Vec::new()));
                put(&mut c, s);
                crate::nbtio::set(&mut n, k, c);
            }
            None => put(&mut n, k),
        }
        self.ent_set_nbt(e, &n);
    }

    /// Equipment slot (network order) where a living entity puts an item: that of its
    /// `equippable` component if the entity can use that slot, otherwise the main hand.
    fn entity_slot_item_is_worn_in(&self, e: E, st: &Stack) -> usize {
        // A mob: the common rule, with each species' own slots (saddle, body armor of the young).
        if let E::Mob(i) = e
            && let Some(m) = self.mobs.mob_ref_any(i)
        {
            return self.slot_item_is_worn_in(m, st);
        }
        let k = self.slot_named_by_item(st).unwrap_or(0);
        // Armor stand: neither body nor saddle, nor a disabled slot. Mannequins: every slot.
        let usable = match e {
            E::Other(_) if self.ent_type(e) == "minecraft:armor_stand" => {
                k < 6 && !crate::decoration::stand::is_disabled(&self.ent_nbt(e), k)
            }
            _ => true,
        };
        if usable { k } else { 0 }
    }

    /// The game's slot access of a living entity's equipment: the hands and the head take any
    /// item; the other slots only an item that goes there (or nothing).
    fn equipment_accepts(&self, e: E, k: usize, v: Option<&Stack>) -> bool {
        match v {
            Some(st) if matches!(k, 2 | 3 | 4 | 6 | 7) => self.entity_slot_item_is_worn_in(e, st) == k,
            _ => true,
        }
    }

    /// Item modifier (registry identifier or inline content) → JSON functions.
    fn arg_item_modifier(&self, text: &str) -> Result<Value, Fail> {
        let t = text.trim();
        if t.starts_with(['{', '[', '"', '\'']) {
            let n = super::snbt::parse(t).map_err(|_| Fail(tr!("argument.nbt.expected.compound")))?;
            return Ok(nbt_to_json(&n));
        }
        let id = args::id(t);
        self.life
            .pack
            .get("item_modifier", &id)
            .map(|v| (*v).clone())
            .ok_or_else(|| Fail(tr!("argument.resource_or_id.failed_to_parse", id)))
    }

    /// Loot table (identifier or inline content); a table of the pack keeps its shared data
    /// (its identity when it nests itself).
    fn arg_loot_table(&self, text: &str) -> Result<(Option<String>, Arc<Value>), Fail> {
        let t = text.trim();
        if t.starts_with('{') {
            let n = super::snbt::parse(t).map_err(|_| Fail(tr!("argument.nbt.expected.compound")))?;
            return Ok((None, Arc::new(nbt_to_json(&n))));
        }
        let id = args::id(t);
        let v = self.life.pack.get("loot_table", &id).unwrap_or_else(|| Arc::new(Value::Null));
        Ok((Some(id), v))
    }

    /// Applies loot functions to a stack ("command" context: source position, source entity),
    /// size bounded.
    pub(super) fn apply_modifier(&mut self, src: &Src, f: &Value, s: Stack) -> Stack {
        let mut rng = self.life.rng;
        let mut out = {
            let bt = |tag: &str, name: &str| self.block_name_tagged(tag, name);
            let loot = crate::loot::Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &bt };
            let view = self.loot_world_with_entities(PCtx {
                this: src.entity.map(Who::E),
                origin: Some(src.pos),
                ..PCtx::default()
            });
            let ctx = crate::loot::Ctx { world: Some(&view), ..Default::default() };
            loot.apply(f, s, &ctx, &mut rng)
        };
        self.life.rng = rng;
        let max = self.life.items.max_stack(&out);
        out.count = out.count.min(max);
        out
    }

    // ---- item -------------------------------------------------------------------------------

    pub(crate) fn item_target(&mut self, s: &Src, p: &Parsed, seg: &Seg, kind: &str, arg: &str) -> Result<Holder, Fail> {
        if kind == "block" {
            let pos = self.loaded_pos(s, &p.arg(seg, arg).unwrap_or_default())?;
            if !self.is_container(pos) {
                let k = if arg == "target" { "target" } else { "source" };
                return Err(Fail(tr!(&format!("commands.item.{k}.not_a_container"), pos[0], pos[1], pos[2])));
            }
            Ok(Holder::Block(pos))
        } else {
            Ok(Holder::Ents(self.arg_entities(s, &p.arg(seg, arg).unwrap_or_default(), false)?))
        }
    }

    pub(crate) fn holder_slots(&self, h: &Holder, range: &str) -> Vec<(Option<E>, Vec<Slot>)> {
        match h {
            Holder::Block(pos) => vec![(None, self.block_slot_range(*pos, range))],
            Holder::Ents(es) => es.iter().map(|e| (Some(*e), self.entity_slot_range(*e, range))).collect(),
        }
    }

    pub(crate) fn cmd_item(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let w: Vec<&str> = seg.path.iter().map(String::as_str).collect();
        let action = w.get(1).copied().unwrap_or("replace");
        let tkind = w.get(2).copied().unwrap_or("entity");
        let target = self.item_target(s, p, seg, tkind, "target")?;
        let range = self.slot_arg(&p.arg(seg, "slots").unwrap_or_default())?;
        // The entity or the container of one turn of the loops below.
        let owner = |who: Option<E>| who.map_or_else(|| target.clone(), |e| Holder::Ents(vec![e]));
        if action == "modify" {
            let modifier = self.arg_item_modifier(&p.arg(seg, "modifier").unwrap_or_default())?;
            let mut selected = 0;
            let mut t_e: Track<E> = Track::default();
            let mut t_b: Track<[i32; 3]> = Track::default();
            let mut view = SlotView::default();
            for (who, slots) in self.holder_slots(&target, range.range()) {
                let mut n = 0;
                if let SlotArg::Source(source, _) = &range {
                    let (chosen, written) = self.slot_source_change(s, &owner(who), source, &modifier);
                    (selected, n) = (selected + chosen, written);
                }
                for sl in slots {
                    // Empty slots go through the modifier too.
                    let cur = self.command_slot_read_of(who, sl, &mut view).unwrap_or_else(|| Stack {
                        id: "minecraft:air".into(),
                        count: 0,
                        components: None,
                    });
                    selected += 1;
                    let new = self.apply_modifier(s, &modifier, cur);
                    // Like the game: every slot is written back, changed or not, and
                    // counts only when the slot accepts the write (an armor slot refuses an
                    // item that is not worn there).
                    if self.command_slot_write_of(who, sl, Some(new), &mut view) {
                        n += 1;
                    }
                }
                match (who, &target) {
                    (Some(e), _) => t_e.track(e, n),
                    (None, Holder::Block(pos)) => t_b.track(*pos, n),
                    _ => {}
                }
            }
            if selected == 0 {
                return Err(range.missing("target"));
            }
            self.broadcast_menus_of(&target);
            return match target {
                Holder::Block(_) => {
                    let (first, n) = t_b.pick(false);
                    if n == 0 {
                        return Err(Fail(tr!("commands.item.target.failed")));
                    }
                    let pos = first.copied().unwrap_or_default();
                    self.ok_with(s, |_| tr!("commands.item.block.modify.success", t_b.total, pos[0], pos[1], pos[2]));
                    Ok(t_b.total)
                }
                Holder::Ents(_) => {
                    let total = t_b.total + t_e.total;
                    self.track_feedback(
                        s,
                        &t_e,
                        false,
                        Some(Fail(tr!("commands.item.target.failed"))),
                        |sv, e| tr!("commands.item.entity.modify.success.single", total, sv.ent_display(*e)),
                        |n| tr!("commands.item.entity.modify.success.multiple", n),
                    )
                }
            };
        }
        // Items provided: `with <item> [count]` or `from <source> <sourceSlots> [modifier]`.
        let (items, known): (Vec<Stack>, Option<Stack>) = if w.contains(&"with") {
            let count: i32 = p.arg(seg, "count").and_then(|v| v.parse().ok()).unwrap_or(1);
            let st = self.command_stack(&p.arg(seg, "item").unwrap_or_default(), count)?;
            (vec![st.clone()], Some(st))
        } else {
            let from = w.iter().position(|x| *x == "from").unwrap_or(0);
            let skind = w.get(from + 1).copied().unwrap_or("entity");
            let source = self.item_target(s, p, seg, skind, "source")?;
            let srange = self.slot_arg(&p.arg(seg, "sourceSlots").unwrap_or_default())?;
            let modifier = match p.arg(seg, "modifier") {
                Some(m) => Some(self.arg_item_modifier(&m)?),
                None => None,
            };
            let mut out = Vec::new();
            let mut any = false;
            let mut view = SlotView::default();
            for (who, slots) in self.holder_slots(&source, srange.range()) {
                let stacks: Vec<Option<Stack>> = match &srange {
                    SlotArg::Source(named, _) => {
                        let owner = who.map_or_else(|| source.clone(), |e| Holder::Ents(vec![e]));
                        self.slot_source_copies(s, &owner, named)
                    }
                    SlotArg::Range(_) => {
                        slots.into_iter().map(|sl| self.command_slot_read_of(who, sl, &mut view)).collect()
                    }
                };
                for st in stacks {
                    any = true;
                    let st = st.unwrap_or_else(|| Stack { id: "minecraft:air".into(), count: 0, components: None });
                    let st = match &modifier {
                        Some(m) if st.count > 0 => self.apply_modifier(s, m, st),
                        _ => st,
                    };
                    out.push(st);
                }
            }
            // `override` takes no slot for no stack: it empties its own.
            if !any && action != "override" {
                return Err(srange.missing("source"));
            }
            (out, None)
        };
        // Distribution: `replace` (in order, without remainder), `fill` (in a loop), `override`
        // (in order then empties).
        let mut selected = 0;
        let mut t_e: Track<E> = Track::default();
        let mut t_b: Track<[i32; 3]> = Track::default();
        let mut view = SlotView::default();
        for (who, slots) in self.holder_slots(&target, range.range()) {
            let mut n = 0;
            if let SlotArg::Source(source, _) = &range {
                let after = match action {
                    "fill" => After::StartsAgain,
                    "override" => After::GivesNothing,
                    _ => After::Stops,
                };
                let supply = Supply { items: &items, after, at: 0 };
                let (chosen, written) = self.slot_source_put(s, &owner(who), source, supply);
                (selected, n) = (selected + chosen, written);
            }
            for (next, sl) in slots.into_iter().enumerate() {
                let item = match action {
                    "fill" if !items.is_empty() => Some(items[next % items.len()].clone()),
                    "override" => Some(items.get(next).cloned().unwrap_or_else(|| Stack {
                        id: "minecraft:air".into(),
                        count: 0,
                        components: None,
                    })),
                    _ => items.get(next).cloned(),
                };
                let Some(item) = item else { break };
                selected += 1;
                if self.command_slot_write_of(who, sl, Some(item), &mut view) {
                    n += 1;
                }
            }
            match (who, &target) {
                (Some(e), _) => t_e.track(e, n),
                (None, Holder::Block(pos)) => t_b.track(*pos, n),
                _ => {}
            }
        }
        if selected == 0 {
            return Err(range.missing("target"));
        }
        self.broadcast_menus_of(&target);
        let disp = known.as_ref().map(|k| self.stack_display(k));
        match target {
            Holder::Block(pos) => {
                let n = t_b.total;
                if n == 0 {
                    return Err(Fail(match &disp {
                        Some(d) => tr!("commands.item.target.failed.known_item", d.clone()),
                        None => tr!("commands.item.target.failed"),
                    }));
                }
                let msg = match disp {
                    Some(d) => tr!("commands.item.block.replace.success.known_item", n, pos[0], pos[1], pos[2], d),
                    None => tr!("commands.item.block.replace.success", n, pos[0], pos[1], pos[2]),
                };
                self.ok(s, msg);
                Ok(n)
            }
            Holder::Ents(_) => {
                let zero = Fail(match &disp {
                    Some(d) => tr!("commands.item.target.failed.known_item", d.clone()),
                    None => tr!("commands.item.target.failed"),
                });
                let total = t_e.total;
                match disp {
                    Some(d) => {
                        let d2 = d.clone();
                        self.track_feedback(
                            s,
                            &t_e,
                            false,
                            Some(zero),
                            |sv, e| {
                                tr!(
                                    "commands.item.entity.replace.success.single.known_item",
                                    total,
                                    sv.ent_display(*e),
                                    d.clone()
                                )
                            },
                            |n| tr!("commands.item.entity.replace.success.multiple.known_item", n, d2.clone()),
                        )
                    }
                    None => self.track_feedback(
                        s,
                        &t_e,
                        false,
                        Some(zero),
                        |sv, e| tr!("commands.item.entity.replace.success.single", total, sv.ent_display(*e)),
                        |n| tr!("commands.item.entity.replace.success.multiple", n),
                    ),
                }
            }
        }
    }

    // ---- loot -------------------------------------------------------------------------------

    pub(crate) fn cmd_loot(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let w: Vec<&str> = seg.path.iter().map(String::as_str).collect();
        let si =
            w.iter().enumerate().skip(2).find(|(_, x)| matches!(**x, "fish" | "loot" | "kill" | "mine")).map(|x| x.0);
        let Some(si) = si else { return Err(Fail(tr!("command.failed"))) };
        let tool_of = |sv: &mut Server, p: &Parsed| -> Result<Option<Stack>, Fail> {
            match w
                .get(si + 3)
                .copied()
                .or_else(|| w.get(si + 2).copied().filter(|x| matches!(*x, "mainhand" | "offhand")))
            {
                Some("mainhand") | Some("offhand") => {
                    let main = w.contains(&"mainhand");
                    let hand = |held: i32| if main { 36 + held as usize } else { 45 };
                    match s.entity {
                        Some(E::Player) => Ok(sv.slots[hand(sv.held)].clone()),
                        // Another player of the list (`execute as <guest>`): its kept inventory.
                        Some(E::OtherPlayer(id)) => Ok(sv.other_player(id).and_then(|c| c.slots[hand(c.held)].clone())),
                        Some(E::Mob(i)) => {
                            Ok(sv.mobs.mob_ref_any(i).and_then(|m| m.equipment[usize::from(!main)].clone()))
                        }
                        Some(e) => Err(Fail(tr!("commands.drop.no_held_items", sv.ent_display(e)))),
                        None => Err(Fail(tr!("permissions.requires.entity"))),
                    }
                }
                _ => match p.arg(seg, "tool") {
                    Some(t) => sv.command_stack(&t, 1).map(Some),
                    None => Ok(None),
                },
            }
        };
        // The game draws the loot from the table's named sequence (`random_sequence`) when it
        // has one, otherwise from the world's random draw: draws stay reproducible from one game
        // to the next, without depending on what the ticks consumed between two commands.
        let seq_of = |v: &Value| v["random_sequence"].as_str().map(str::to_owned);
        let pick = |sv: &mut Server, seq: &Option<String>| match seq {
            Some(q) => *sv.life.seqs.get(q),
            None => sv.life.rng,
        };
        type Drawn = (Vec<Stack>, Option<String>, Option<String>, crate::rng::Rng, [f64; 3]);
        let (mut drops, table, seq, rng, origin): Drawn = match w[si] {
            // Chest context (source entity, source position); fishing: the centre of the loaded
            // position given and the tool.
            "loot" | "fish" => {
                let (_, v) = self.arg_loot_table(&p.arg(seg, "loot_table").unwrap_or_default())?;
                let (tool, origin) = if w[si] == "fish" {
                    let pos = self.loaded_pos(s, &p.arg(seg, "pos").unwrap_or_default())?;
                    (tool_of(self, p)?, pos.map(|c| f64::from(c) + 0.5))
                } else {
                    (None, s.pos)
                };
                let seq = seq_of(&v);
                let mut rng = pick(self, &seq);
                let out = self.loot_with(s, &v, tool.as_ref(), None, origin, &mut rng);
                (out, None, seq, rng, origin)
            }
            "kill" => {
                let e = self.arg_entity(s, &p.arg(seg, "target").unwrap_or_default(), false)?;
                // Refused only for a type without a table (minecart, dropped item…): a table
                // missing from the pack draws nothing, like the game.
                let Some(id) = self.kill_loot_table(e) else {
                    return Err(Fail(tr!("commands.drop.no_loot_table.entity", self.ent_display(e))));
                };
                let v = self.life.pack.get("loot_table", &id).unwrap_or_else(|| Arc::new(Value::Null));
                let seq = seq_of(&v);
                let mut rng = pick(self, &seq);
                let out = self.loot_with(s, &v, None, Some(e), s.pos, &mut rng);
                (out, Some(id), seq, rng, s.pos)
            }
            _ => {
                let pos = self.loaded_pos(s, &p.arg(seg, "pos").unwrap_or_default())?;
                let tool = tool_of(self, p)?;
                let st = self.get(pos);
                let name = self.data.block_of(st).map_or("minecraft:air", |b| b.name.as_str()).to_owned();
                // Refused only for a block without a table (air, fire…): a table missing from
                // the pack draws nothing, like the game.
                let Some(id) = self.block_loot_table_key(st).map(str::to_owned) else {
                    let bname = tr!(&format!("block.{}", name.replace(':', ".")));
                    return Err(Fail(tr!("commands.drop.no_loot_table.block", bname)));
                };
                let seq = self.life.pack.get("loot_table", &id).and_then(|v| seq_of(&v));
                let mut rng = pick(self, &seq);
                let out = self.block_loot(s, pos, st, tool.as_ref(), &mut rng);
                (out, Some(id), seq, rng, pos.map(|c| f64::from(c) + 0.5))
            }
        };
        match seq {
            Some(q) => *self.life.seqs.get(&q) = rng,
            None => self.life.rng = rng,
        }
        // Exploration maps the loot functions marked, made from the loot's origin like a
        // container's; one whose structure is not found is discarded (the data's filter).
        let explore_from = origin.map(|c| c.floor() as i32);
        for stack in &mut drops {
            self.resolve_exploration(stack, explore_from);
        }
        drops.retain(|stack| stack.count > 0);
        // Targets.
        let mut t: Track<Stack> = Track::default();
        match w[1] {
            "give" => {
                let targets = self.arg_players(s, &p.arg(seg, "players").unwrap_or_default())?;
                for d in &drops {
                    for &e in &targets {
                        let stored = self.on_player(e, |sv| {
                            let creative = sv.game_mode == 1;
                            let (items, held) = (&sv.life.items, sv.held as usize);
                            // A stack that fits only in part is not counted, and here nobody throws
                            // its rest: it is lost, in the game too.
                            crate::menus::inventory_add(&mut sv.slots, items, held, d.clone(), creative).is_none()
                        });
                        if stored == Some(true) {
                            t.track(d.clone(), 1);
                        }
                    }
                }
                self.on_each_player(&targets, Server::broadcast_menus);
            }
            "spawn" => {
                let pos = args::vec3(self, s, &p.arg(seg, "targetPos").unwrap_or_default());
                for d in &drops {
                    self.spawn_item_random(pos, d.clone(), 10);
                    t.track(d.clone(), 1);
                }
            }
            "insert" => {
                let pos = self.loaded_pos(s, &p.arg(seg, "targetPos").unwrap_or_default())?;
                if !self.is_container(pos) {
                    return Err(Fail(tr!("commands.item.target.not_a_container", pos[0], pos[1], pos[2])));
                }
                let size = self.command_container_size(pos);
                let mut view = SlotView::default();
                for d in &drops {
                    let mut st = d.clone();
                    let mut changed = false;
                    for i in 0..size {
                        if st.count <= 0 {
                            break;
                        }
                        // The game reads the slot (drawing sealed loot) before its placement test.
                        let current = self.command_slot_read(Slot::Block(pos, i), &mut view);
                        if !self.container_accepts(pos, i, &st) {
                            continue;
                        }
                        match current {
                            None => {
                                self.command_slot_write(Slot::Block(pos, i), Some(st.clone()), &mut view);
                                changed = true;
                                break;
                            }
                            // Same item: merged as far as the stack allows, and counted as a
                            // change even when the stack was already full (the game's quirk).
                            // The stack grows in place: no slot write, so no write rule runs.
                            Some(mut c) if crate::items::same(&c, &st) && c.count <= self.life.items.max_stack(&c) => {
                                let space = self.life.items.max_stack(&st) - c.count;
                                let n = st.count.min(space);
                                if n > 0 {
                                    c.count += n;
                                    st.count -= n;
                                    self.container_store_item(pos, i, size, Some(c));
                                    self.slot_view_reread(Slot::Block(pos, i), &mut view);
                                }
                                changed = true;
                            }
                            _ => {}
                        }
                    }
                    if changed {
                        // One "changed" mark per drop that went in, like the game.
                        self.container_mark_changed(pos);
                        t.track(d.clone(), 1);
                    }
                }
            }
            _ => {
                // replace entity|block <…> <slot> [count]
                let count: Option<usize> = p.arg(seg, "count").and_then(|v| v.parse().ok());
                let n = count.unwrap_or(drops.len());
                let slot_name = p.arg(seg, "slot").unwrap_or_default();
                let Some(&start) = slot_ids(&slot_name).first() else {
                    return Err(Fail(tr!("slot.unknown", slot_name)));
                };
                let air = Stack { id: "minecraft:air".into(), count: 0, components: None };
                if w[2] == "block" {
                    let pos = self.loaded_pos(s, &p.arg(seg, "targetPos").unwrap_or_default())?;
                    if !self.is_container(pos) {
                        return Err(Fail(tr!("commands.item.target.not_a_container", pos[0], pos[1], pos[2])));
                    }
                    let size = self.command_container_size(pos);
                    if !(0..size as i32).contains(&start) {
                        return Err(Fail(tr!("commands.item.target.no_such_slot", start)));
                    }
                    for i in 0..n {
                        let slot = start as usize + i;
                        let item = drops.get(i).cloned().unwrap_or_else(|| air.clone());
                        let placed = if slot < size {
                            let ok = self.container_accepts(pos, slot, &item);
                            if ok {
                                self.slot_set(Slot::Block(pos, slot), Some(item.clone()));
                            }
                            ok
                        } else {
                            self.past_end(pos, slot, size, &item).map_err(Fail)?
                        };
                        if placed {
                            t.track(item, 1);
                        }
                    }
                } else {
                    // Slots `start`, `start + 1`… of each entity, through its slot access.
                    let ents = self.arg_entities(s, &p.arg(seg, "entities").unwrap_or_default(), false)?;
                    for &e in &ents {
                        for i in 0..n {
                            let item = drops.get(i).cloned().unwrap_or_else(|| air.clone());
                            let slot = self.entity_slots(e, [start + i as i32]).first().copied();
                            if slot.is_some_and(|sl| {
                                self.command_slot_write_of(Some(e), sl, Some(item.clone()), &mut SlotView::default())
                            }) {
                                t.track(item, 1);
                            }
                        }
                    }
                    self.broadcast_menus_of(&Holder::Ents(ents));
                }
            }
        }
        let total = t.total;
        let (first, n) = t.pick(false);
        self.ok_with(s, |sv| match (first, table) {
            (Some(d), Some(tb)) => tr!("commands.drop.success.single_with_table", d.count, sv.stack_display(d), tb),
            (Some(d), None) => tr!("commands.drop.success.single", d.count, sv.stack_display(d)),
            (None, Some(tb)) => tr!("commands.drop.success.multiple_with_table", n, tb),
            (None, None) => tr!("commands.drop.success.multiple", n),
        });
        Ok(total)
    }

    /// Slot `slot` beyond the end of the container at `p` (`loot replace block` with a count that
    /// overflows): the game still tests then writes that slot. A container keeping a single item
    /// ignores it (the jukebox only for a disc, the pot always): `Ok(true)` = counted without
    /// effect; the brewing stand and the chiseled bookshelf refuse at once what they could never
    /// take (`Ok(false)`); everywhere else the read of its list fails and the command stops
    /// with the generic failure, the index error in its tooltip (slots already written stay).
    fn past_end(&self, p: [i32; 3], slot: usize, size: usize, item: &Stack) -> Result<bool, rc_text::Component> {
        let be = self.be_get(p);
        let id = be.and_then(|b| b.get("id")).and_then(Nbt::as_str).unwrap_or("").trim_start_matches("minecraft:");
        let out_of_bounds = |len: usize| {
            let mut c = tr!("command.failed");
            text::hover_text(&mut c, text::lit(format!("Index {slot} out of bounds for length {len}")));
            c
        };
        let empty = item.count <= 0 || item.id == "minecraft:air";
        match id {
            "jukebox" => Ok(!empty && self.stack_has(item, "minecraft:jukebox_playable")),
            "decorated_pot" => Ok(true),
            "brewing_stand" if empty || !self.life.stations.is_potion_input(&self.life.items, item) => Ok(false),
            "chiseled_bookshelf" if empty || !self.life.items.has_tag("minecraft:bookshelf_books", &item.id) => Ok(false),
            // The crafter reads its "triggered" flag just past its 9 slot states.
            "crafter" if slot == size && be.and_then(|b| crate::nbtio::int(b, "triggered")) == Some(1) => Ok(false),
            _ => Err(out_of_bounds(size)),
        }
    }

    /// Draw of `/loot … loot|fish|kill`: the source entity is `this` (killed entity: `this` is
    /// the target and the source is its killer, a player one only when the source is a
    /// player, killed by magic), `origin` the position of the context.
    fn loot_with(
        &mut self,
        src: &Src,
        table: &Value,
        tool: Option<&Stack>,
        killed: Option<E>,
        origin: [f64; 3],
        rng: &mut crate::rng::Rng,
    ) -> Vec<Stack> {
        let bt = |tag: &str, name: &str| self.block_name_tagged(tag, name);
        let loot = crate::loot::Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &bt };

        let source = src.entity.map(Who::E);
        let by_player = killed.is_some() && matches!(src.entity, Some(E::Player | E::OtherPlayer(_)));
        let pctx = match killed {
            Some(k) => PCtx {
                this: Some(Who::E(k)),
                origin: Some(origin),
                attacker: source,
                direct_attacker: source,
                attacking_player: source.filter(|_| by_player),
                damage: Some(Dmg::plain("minecraft:magic")),
                ..PCtx::default()
            },
            None => PCtx { this: source, origin: Some(origin), tool: tool.map(Some), ..PCtx::default() },
        };
        let view = self.loot_world_with_entities(pctx);
        let ctx = crate::loot::Ctx {
            tool: tool.map(Some),
            killed_by_player: by_player,
            world: Some(&view),
            ..Default::default()
        };
        loot.run(table, &ctx, rng)
    }

    /// Table `/loot … kill` draws for `e`: the one a mob's data gives it, otherwise its type's.
    fn kill_loot_table(&self, e: E) -> Option<String> {
        if let E::Mob(i) = e {
            return self.mobs.mob_ref_any(i).map(|m| m.death_loot.clone().unwrap_or_else(|| m.kind.loot_table()));
        }
        let ty = self.ent_type(e);
        let ty = ty.trim_start_matches("minecraft:");
        NO_LOOT_TABLE.binary_search(&ty).is_err().then(|| format!("minecraft:entities/{ty}"))
    }

    /// Draw of `/loot … mine`: block, its block entity and the tool, the source entity as
    /// `this`, origin at the centre of the block.
    fn block_loot(
        &mut self,
        src: &Src,
        pos: [i32; 3],
        st: u32,
        tool: Option<&Stack>,
        rng: &mut crate::rng::Rng,
    ) -> Vec<Stack> {
        let name = self.data.block_of(st).map_or("", |b| b.name.as_str()).to_owned();
        let props = crate::loot::BlockProps::of_state(&self.data, st);
        // The live block entity (a furnace's or brewing stand's NBT lags behind it).
        let be = self.live_block_data(pos);
        let Some(id) = self.block_loot_table_key(st) else { return Vec::new() };
        let bt = |tag: &str, n: &str| self.block_name_tagged(tag, n);
        let loot = crate::loot::Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &bt };
        let view = self.loot_world_with_entities(PCtx {
            this: src.entity.map(Who::E),
            origin: Some(pos.map(|c| f64::from(c) + 0.5)),
            block: Some(st),
            tool: Some(tool),
            ..PCtx::default()
        });
        let ctx = crate::loot::Ctx {
            block: Some((name.as_str(), props)),
            tool: Some(tool),
            block_entity: be.as_ref(),
            world: Some(&view),
            ..Default::default()
        };
        loot.drops(id, &ctx, rng)
    }

    // ---- attribute --------------------------------------------------------------------------

    /// Saved modifiers (identifier, amount, operation) of an attribute: those `/attribute` adds
    /// and removes (the player's and an armor stand's or mannequin's from their compound; every
    /// modifier of a mob).
    fn attr_mods(&self, e: E, attr: &str) -> Vec<(String, f64, i32)> {
        let saved = |list: &[Nbt]| crate::attrs::saved_entry(list, attr).map(|(_, m)| m).unwrap_or_default();
        match e {
            E::Player => saved(crate::nbtio::list(self.pdata.root.get("attributes"))),
            E::Mob(i) => {
                let Some(m) = self.mobs.mob_ref_any(i) else { return Vec::new() };
                match mob_attr(m, attr) {
                    Some(a) => a.mods.iter().map(|(id, v, op)| ((*id).to_owned(), *v, *op)).collect(),
                    None => crate::attrs::kept_entry(m, attr).map(|(_, mods)| mods).unwrap_or_default(),
                }
            }
            E::Other(i) => self.deco_nbt(i).map(|n| saved(crate::nbtio::list(n.get("attributes")))).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Every modifier an attribute holds (saved, equipment, effects, mode), as the lookups of
    /// `/attribute … modifier` see them.
    pub(super) fn attr_all_mods(&self, e: E, attr: &str) -> Vec<(String, f64, i32)> {
        match e {
            E::Player => self.player_mods(attr),
            E::Other(i) => {
                let mut mods = self.attr_mods(e, attr);
                if let Some(n) = self.deco_nbt(i) {
                    for m in self.nbt_equipment_mods(n).into_iter().filter(|m| m.attr == attr) {
                        mods.retain(|o| o.0 != m.id);
                        mods.push((m.id, m.amount, m.op));
                    }
                }
                mods
            }
            _ => self.attr_mods(e, attr),
        }
    }

    /// Full value of an attribute (base and every modifier, clamped), as the game reads it.
    fn attribute_value(&self, e: E, attr: &str, base: f64) -> f64 {
        match e {
            E::Player => self.player_attribute(attr),
            E::Mob(i) => {
                let Some(m) = self.mobs.mob_ref_any(i) else { return base };
                match mob_attr(m, attr) {
                    Some(a) => a.value(),
                    None => crate::attrs::kept_value(m, attr).unwrap_or_else(|| crate::attrs::sanitize(attr, base)),
                }
            }
            E::Other(i) => self.deco_attribute(i, attr).unwrap_or(base),
            _ => base,
        }
    }

    fn set_attr_mods(&mut self, e: E, attr: &str, base: f64, mods: &[(String, f64, i32)]) {
        match e {
            E::Player => {
                let mut list: Vec<Nbt> = crate::nbtio::list(self.pdata.root.get("attributes")).to_vec();
                list.retain(|a| a.get("id").and_then(Nbt::as_str) != Some(attr));
                list.push(attribute_entry(attr, base, mods));
                crate::nbtio::set(&mut self.pdata.root, "attributes", Nbt::List(list));
                self.send_attributes();
            }
            E::Mob(i) => {
                let Some(m) = self.mobs.get_mut(i) else { return };
                if let Some(a) = mob_attr_mut(m, attr) {
                    a.base = base;
                    a.saved = true;
                    // Modifiers added by the command: permanent (saved).
                    let old: Vec<&'static str> = a.mods.iter().map(|m| m.0).collect();
                    a.mods = mods.iter().map(|(id, v, op)| (intern(id), *v, *op)).collect();
                    let ids: Vec<&'static str> = a.mods.iter().map(|m| m.0).collect();
                    a.perm.retain(|p| ids.contains(p));
                    for id in ids {
                        if !old.contains(&id) && !a.perm.contains(&id) {
                            a.perm.push(id);
                        }
                    }
                } else {
                    // Not simulated (scale…): kept with the others, and sent when they change. The
                    // modifiers of the equipment are not saved.
                    let own = crate::attrs::share_kept_mods(m, attr, mods);
                    let short = attr.trim_start_matches("minecraft:");
                    let kept = &mut m.attrs.extra;
                    kept.retain(|a| a.get("id").and_then(Nbt::as_str).is_none_or(|id| id != attr && id != short));
                    kept.push(attribute_entry(attr, base, &own));
                }
                m.needs_sync = true;
            }
            E::Other(i) => self.deco_store_attribute(i, attr, base, mods),
            _ => {}
        }
    }

    pub(crate) fn cmd_attribute(&mut self, s: &Src, p: &Parsed, seg: &Seg) -> R {
        let e = self.arg_entity(s, &p.arg(seg, "target").unwrap_or_default(), false)?;
        let attr = args::id(&p.arg(seg, "attribute").unwrap_or_default());
        let desc = tr!(&format!("attribute.name.{}", attr.trim_start_matches("minecraft:")));
        let w: Vec<&str> = seg.path.iter().map(String::as_str).collect();
        if !self.ent_is_living(e) {
            return Err(Fail(tr!("commands.attribute.failed.entity", self.ent_display(e))));
        }
        let scale: f64 = p.arg(seg, "scale").and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let value: f64 = p.arg(seg, "value").and_then(|x| x.parse().ok()).unwrap_or(0.0);
        let id = p.arg(seg, "id").map(|x| args::id(&x)).unwrap_or_default();
        let op = match (w.get(3).copied(), w.get(4).copied()) {
            (Some("get"), _) => AttrOp::Get,
            (Some("base"), Some("get")) => AttrOp::BaseGet,
            (Some("base"), Some("set")) => AttrOp::BaseSet(value),
            (Some("base"), Some("reset")) => AttrOp::BaseReset,
            (Some("modifier"), Some("add")) => AttrOp::Add(
                &id,
                value,
                match w.get(7).copied() {
                    Some("add_multiplied_base") => 1,
                    Some("add_multiplied_total") => 2,
                    _ => 0,
                },
            ),
            (Some("modifier"), Some("remove")) => AttrOp::Remove(&id),
            (Some("modifier"), Some("value")) => AttrOp::ModifierValue(&id),
            _ => return Err(Fail(tr!("commands.attribute.failed.entity", self.ent_display(e)))),
        };
        // Another player's attributes are read and written with that player installed; the answer
        // is worded afterwards, for the source.
        let done = match e {
            E::OtherPlayer(_) => {
                self.on_player(e, |sv| sv.attribute_op(E::Player, &attr, op)).unwrap_or(Err(AttrFail::NoAttribute))
            }
            _ => self.attribute_op(e, &attr, op),
        };
        let v = match done {
            Ok(v) => v,
            Err(fail) => {
                let who = self.ent_display(e);
                return Err(Fail(match fail {
                    AttrFail::NoAttribute => tr!("commands.attribute.failed.no_attribute", who, desc),
                    AttrFail::NoModifier => tr!("commands.attribute.failed.no_modifier", desc, who, id),
                    AttrFail::AlreadyPresent => {
                        tr!("commands.attribute.failed.modifier_already_present", id, desc, who)
                    }
                }));
            }
        };
        let of_attribute = |key: &'static str| {
            let desc = desc.clone();
            move |sv: &Server| tr!(key, desc, sv.ent_display(e), text::jd(v))
        };
        match op {
            AttrOp::Get => {
                self.ok_with(s, of_attribute("commands.attribute.value.get.success"));
                Ok((v * scale) as i32)
            }
            AttrOp::BaseGet => {
                self.ok_with(s, of_attribute("commands.attribute.base_value.get.success"));
                Ok((v * scale) as i32)
            }
            AttrOp::BaseSet(_) => {
                self.ok_with(s, of_attribute("commands.attribute.base_value.set.success"));
                Ok(1)
            }
            AttrOp::BaseReset => {
                self.ok_with(s, of_attribute("commands.attribute.base_value.reset.success"));
                Ok(1)
            }
            AttrOp::Add(id, ..) => {
                self.ok_with(s, |sv| tr!("commands.attribute.modifier.add.success", id, desc, sv.ent_display(e)));
                Ok(1)
            }
            AttrOp::Remove(id) => {
                self.ok_with(s, |sv| tr!("commands.attribute.modifier.remove.success", id, desc, sv.ent_display(e)));
                Ok(1)
            }
            AttrOp::ModifierValue(id) => {
                let key = "commands.attribute.modifier.value.get.success";
                self.ok_with(s, |sv| tr!(key, id, desc, sv.ent_display(e), text::jd(v)));
                Ok((v * scale) as i32)
            }
        }
    }

    /// `op` on attribute `attr` of `e` (a player: the one installed), without any message. Gives
    /// the value the reply shows (0 when it shows none).
    fn attribute_op(&mut self, e: E, attr: &str, op: AttrOp) -> Result<f64, AttrFail> {
        let base = self.attribute_base(e, attr).ok_or(AttrFail::NoAttribute)?;
        let mut mods = self.attr_mods(e, attr);
        match op {
            AttrOp::Get => Ok(self.attribute_value(e, attr, base)),
            AttrOp::BaseGet => Ok(base),
            AttrOp::BaseSet(v) => {
                self.set_attr_mods(e, attr, v, &mods);
                Ok(v)
            }
            AttrOp::BaseReset => {
                let def = self.attribute_default(e, attr).unwrap_or(base);
                // An entity kept as it is saved without an entry of its own keeps none (the game
                // resets an existing instance only).
                let held = match e {
                    E::Other(i) => self.deco_nbt(i).is_some_and(|n| {
                        crate::attrs::saved_entry(crate::nbtio::list(n.get("attributes")), attr).is_some()
                    }),
                    E::Mob(i) => self
                        .mobs
                        .mob_ref_any(i)
                        .is_some_and(|m| mob_attr(m, attr).is_some() || crate::attrs::kept_entry(m, attr).is_some()),
                    _ => true,
                };
                if held {
                    self.set_attr_mods(e, attr, def, &mods);
                }
                Ok(def)
            }
            AttrOp::Add(id, v, op) => {
                if self.attr_all_mods(e, attr).iter().any(|m| m.0 == id) {
                    return Err(AttrFail::AlreadyPresent);
                }
                mods.push((id.to_owned(), v, op));
                self.set_attr_mods(e, attr, base, &mods);
                Ok(0.0)
            }
            AttrOp::Remove(id) => {
                if !self.attr_all_mods(e, attr).iter().any(|m| m.0 == id) {
                    return Err(AttrFail::NoModifier);
                }
                if mods.iter().any(|m| m.0 == id) {
                    mods.retain(|m| m.0 != id);
                    self.set_attr_mods(e, attr, base, &mods);
                }
                match e {
                    E::Player => self.remove_unsaved_modifier(attr, id),
                    E::Other(i) => self.remove_deco_equipment_modifier(i, attr, id),
                    _ => {}
                }
                Ok(0.0)
            }
            AttrOp::ModifierValue(id) => {
                let all = self.attr_all_mods(e, attr);
                all.iter().find(|m| m.0 == id).map(|m| m.1).ok_or(AttrFail::NoModifier)
            }
        }
    }

    /// Default base of an attribute for the entity's type (base reset).
    fn attribute_default(&self, e: E, attr: &str) -> Option<f64> {
        match e {
            E::Mob(i) => crate::attrs::mob_type_default(self.mobs.mob_ref_any(i)?.kind, attr),
            E::Player => crate::attrs::type_default("minecraft:player", attr),
            // Armor stand, mannequin: the table of their type.
            E::Other(i) => {
                let n = self.deco_nbt(i)?;
                crate::attrs::type_default(n.get("id").and_then(Nbt::as_str)?, attr)
            }
            _ => None,
        }
    }

    /// Base of an attribute the entity's type has: its saved base, otherwise the type's
    /// (`None`: the type does not have the attribute).
    fn attribute_base(&self, e: E, attr: &str) -> Option<f64> {
        let saved = |list: &[Nbt]| crate::attrs::saved_entry(list, attr).and_then(|(b, _)| b);
        match e {
            E::Mob(i) => {
                let m = self.mobs.mob_ref_any(i)?;
                let def = crate::attrs::mob_type_default(m.kind, attr)?;
                Some(match mob_attr(m, attr) {
                    Some(a) => a.base,
                    None => crate::attrs::kept_entry(m, attr).map_or(def, |(base, _)| base),
                })
            }
            E::Player => {
                let def = crate::attrs::type_default("minecraft:player", attr)?;
                Some(saved(crate::nbtio::list(self.pdata.root.get("attributes"))).unwrap_or(def))
            }
            E::Other(i) => {
                let def = self.attribute_default(e, attr)?;
                Some(self.deco_nbt(i).and_then(|n| saved(crate::nbtio::list(n.get("attributes")))).unwrap_or(def))
            }
            _ => None,
        }
    }
}

/// Entity types without a loot table, sorted (the rule is the type's: no table of the pack changes
/// it).
const NO_LOOT_TABLE: [&str; 68] = [
    "acacia_boat",
    "acacia_chest_boat",
    "area_effect_cloud",
    "arrow",
    "bamboo_chest_raft",
    "bamboo_raft",
    "birch_boat",
    "birch_chest_boat",
    "block_display",
    "breeze_wind_charge",
    "cherry_boat",
    "cherry_chest_boat",
    "chest_minecart",
    "command_block_minecart",
    "cushion",
    "dark_oak_boat",
    "dark_oak_chest_boat",
    "dragon_fireball",
    "egg",
    "end_crystal",
    "ender_pearl",
    "evoker_fangs",
    "experience_bottle",
    "experience_orb",
    "eye_of_ender",
    "falling_block",
    "fireball",
    "firework_rocket",
    "fishing_bobber",
    "furnace_minecart",
    "glow_item_frame",
    "hopper_minecart",
    "interaction",
    "item",
    "item_display",
    "item_frame",
    "jungle_boat",
    "jungle_chest_boat",
    "leash_knot",
    "lightning_bolt",
    "lingering_potion",
    "llama_spit",
    "mangrove_boat",
    "mangrove_chest_boat",
    "marker",
    "minecart",
    "oak_boat",
    "oak_chest_boat",
    "ominous_item_spawner",
    "painting",
    "pale_oak_boat",
    "pale_oak_chest_boat",
    "poplar_boat",
    "poplar_chest_boat",
    "shulker_bullet",
    "small_fireball",
    "snowball",
    "spawner_minecart",
    "spectral_arrow",
    "splash_potion",
    "spruce_boat",
    "spruce_chest_boat",
    "text_display",
    "tnt",
    "tnt_minecart",
    "trident",
    "wind_charge",
    "wither_skull",
];

/// Player slot for an identifier: inventory 0-35, held hand (`held`) 98, other hand 99, armor
/// 100-103 (feet to head), body 105, saddle 106, Ender chest 200-226, cursor 499 (also
/// `horse.chest`), crafting 500-503 (also `horse.0`-`horse.3`): the game gives them the same
/// identifiers.
fn player_slot(held: i32, id: i32) -> Option<Slot> {
    Some(match id {
        0..=35 => Slot::Player(crate::progress::pred::inv_to_menu(id as usize)),
        200..=226 => Slot::Ender((id - 200) as usize),
        499 => Slot::Cursor,
        500..=503 => Slot::Player((id - 499) as usize),
        _ => Slot::PlayerEquipment(equipment_slot(held, equipment_index(id)?)),
    })
}

/// Slot of a mob for an identifier: its bag from 300, the chest it can carry 499, that chest's
/// slots from 500 (none without a chest), otherwise its equipment.
pub(crate) fn mob_slot(m: &Mob, id: i32) -> Option<Slot> {
    let below = |first: i32, size: usize| usize::try_from(id - first).ok().filter(|&i| i < size);
    if let Some(i) = below(300, bag_size(m.kind)) {
        Some(Slot::MobBag(m.id, i))
    } else if id == 499 && chested(m.kind) {
        Some(Slot::MountChest(m.id))
    } else if let Some(i) = below(500, m.mount.inventory.len()) {
        Some(Slot::Mount(m.id, i))
    } else {
        equipment_index(id).map(|k| Slot::Mob(m.id, k))
    }
}

/// Stack in slot `s` of mob `m`, one [`mob_slot`] gave for it.
pub(crate) fn mob_slot_get(m: &Mob, s: Slot) -> Option<Stack> {
    match s {
        Slot::MobBag(_, i) => bag_get(m, i).cloned(),
        Slot::MountChest(_) => {
            m.mount.chest.then(|| Stack { id: "minecraft:chest".into(), count: 1, components: None })
        }
        Slot::Mount(_, i) => m.mount.inventory.get(i).cloned().flatten(),
        Slot::Mob(_, k) => m.equipment[k].clone(),
        _ => None,
    }
}

/// Number of slots of a block entity, by identifier.
fn container_size(id: &str) -> usize {
    match id.trim_start_matches("minecraft:") {
        "furnace" | "blast_furnace" | "smoker" => 3,
        "brewing_stand" => 5,
        "hopper" => 5,
        "dispenser" | "dropper" | "crafter" => 9,
        "chiseled_bookshelf" => 6,
        "decorated_pot" => 1,
        "jukebox" => 1,
        "shelf" => 3,
        _ => crate::lootchest::loot_size(id).unwrap_or(27),
    }
}

/// Block entity that is an item container for the commands, by identifier. The lectern and the
/// campfire hold items without being containers in the game (their contents go through `/data`).
fn is_container_id(id: &str) -> bool {
    let short = id.trim_start_matches("minecraft:");
    crate::lootchest::loot_size(id).is_some()
        || matches!(
            short,
            "furnace"
                | "blast_furnace"
                | "smoker"
                | "brewing_stand"
                | "hopper"
                | "dispenser"
                | "dropper"
                | "crafter"
                | "chiseled_bookshelf"
                | "shelf"
                | "decorated_pot"
                | "jukebox"
        )
        || short.ends_with("shulker_box")
}

/// Copies of the slots of a block entity's data in a slot range (`container.*`…), when it is
/// an item container; empty otherwise.
pub(crate) fn be_slot_range(be: &Nbt, range: &str) -> Vec<Option<Stack>> {
    let id = be.get("id").and_then(Nbt::as_str).unwrap_or("");
    if !is_container_id(id) {
        return Vec::new();
    }
    let size = container_size(id);
    // The jukebox and the decorated pot keep their single slot under their own key.
    let items = match id {
        "minecraft:jukebox" => vec![be.get("RecordItem").and_then(Stack::from_nbt)],
        "minecraft:decorated_pot" => vec![be.get("item").and_then(Stack::from_nbt)],
        _ => crate::containers::read_items(be, size),
    };
    slot_ids(range)
        .into_iter()
        .filter_map(|i| usize::try_from(i).ok().filter(|&i| i < size))
        .map(|i| items.get(i).cloned().flatten())
        .collect()
}

/// What `/attribute` does to one attribute of an entity.
#[derive(Clone, Copy)]
enum AttrOp<'a> {
    Get,
    BaseGet,
    BaseSet(f64),
    BaseReset,
    /// Identifier, amount, operation.
    Add(&'a str, f64, i32),
    Remove(&'a str),
    ModifierValue(&'a str),
}

/// Why it could not.
enum AttrFail {
    NoAttribute,
    NoModifier,
    AlreadyPresent,
}

/// Entry of an attribute as an entity saves it: base, then its modifiers if any.
pub(crate) fn attribute_entry(attr: &str, base: f64, mods: &[(String, f64, i32)]) -> Nbt {
    let mut entry = vec![("id".into(), Nbt::String(attr.into())), ("base".into(), Nbt::Double(base))];
    if !mods.is_empty() {
        let list = mods.iter().map(|(id, v, op)| {
            Nbt::Compound(vec![
                ("id".into(), Nbt::String(id.clone())),
                ("amount".into(), Nbt::Double(*v)),
                ("operation".into(), Nbt::String(op_name(*op).into())),
            ])
        });
        entry.push(("modifiers".into(), Nbt::List(list.collect())));
    }
    Nbt::Compound(entry)
}

fn op_name(op: i32) -> &'static str {
    match op {
        1 => "add_multiplied_base",
        2 => "add_multiplied_total",
        _ => "add_value",
    }
}

fn mob_attr<'a>(m: &'a crate::mobs::mob::Mob, attr: &str) -> Option<&'a crate::mobs::mob::Attr> {
    m.attrs.by_name(attr)
}

fn mob_attr_mut<'a>(m: &'a mut crate::mobs::mob::Mob, attr: &str) -> Option<&'a mut crate::mobs::mob::Attr> {
    m.attrs.by_name_mut(attr)
}

/// Modifier identifiers kept for the duration of the process (mob attributes).
fn intern(s: &str) -> &'static str {
    crate::mobs::mob::intern(s)
}

/// `/item modify` counts the writes the slots accept, `/loot replace entity` reaches another
/// player. Fresh flat world: the 26.3 data cache and the client jar are required (absent: FAILURE).
#[cfg(test)]
mod item_and_loot_tests {
    use crate::blocks::probe::Probe;
    use crate::other_dimension_send_tests::new_world;

    /// The command run by an operator: (success, what it sent to the host).
    fn operator(p: &mut Probe, text: &str) -> (bool, String) {
        let _ = p.take_events();
        let mut src = p.s.player_source();
        src.level = 4;
        let ok = p.s.perform(src, text).0;
        let sent: Vec<String> = p.take_events().iter().map(|e| format!("{e:?}")).collect();
        (ok, sent.join("\n"))
    }

    /// Like the game, every selected slot is written back and counts when the slot takes it:
    /// a modifier that changes nothing still modifies the slot; an armor slot refusing the result
    /// is not counted (here no slot took it: failure); an item on the ground emptied by the
    /// modifier is discarded. Before: the unchanged slot failed, the refused write was announced
    /// as done, and the emptied item stayed on the ground.
    #[test]
    fn item_modify_counts_the_writes_the_slots_accept() {
        let (mut p, _dir) = new_world("item-modify-count");
        assert!(operator(&mut p, "item replace entity @s weapon.mainhand with minecraft:stone").0, "stone");
        let (ok, sent) = operator(&mut p, "item modify entity @s weapon.mainhand {type:\"minecraft:set_count\",count:1}");
        assert!(ok && sent.contains("commands.item.entity.modify.success.single"), "unchanged: {sent}");
        assert!(operator(&mut p, "item replace entity @s armor.chest with minecraft:iron_chestplate").0, "chestplate");
        let unwearable = "{type:\"minecraft:set_components\",components:{\"!minecraft:equippable\":{}}}";
        let (ok, sent) = operator(&mut p, &format!("item modify entity @s armor.chest {unwearable}"));
        assert!(!ok && sent.contains("commands.item.target.failed"), "refused: {sent}");
        let chest = p.s.slots[6].clone().expect("chestplate kept");
        let wearable = crate::items::component(&chest, "!minecraft:equippable").is_none();
        assert!(chest.id == "minecraft:iron_chestplate" && wearable, "{chest:?}");
        assert!(operator(&mut p, "summon minecraft:item 3.5 -60 0.5 {Item:{id:\"minecraft:dirt\",count:2}}").0, "item");
        let item = p.s.life.drops.last().expect("item on the ground").id;
        let (ok, sent) =
            operator(&mut p, "item modify entity @e[type=minecraft:item,limit=1] contents {type:\"minecraft:discard\"}");
        assert!(ok && sent.contains("commands.item.entity.modify.success.single"), "emptied: {sent}");
        assert!(p.s.life.drops.iter().all(|d| d.id != item || d.is_removed()), "the emptied item stayed");
    }

    /// `/loot replace entity <another player>` writes that player's slot, like `/loot give`.
    /// Before: no slot was found for it and its hand never changed.
    #[test]
    fn loot_replace_reaches_another_players_slot() {
        let (mut p, _dir) = new_world("loot-replace-guest");
        let _keep = crate::mobs::tests_spawn_paths::add_guest(&mut p.s, "Guest", [6.5, -60.0, 0.5]);
        let table = "{pools:[{rolls:1,entries:[{type:\"minecraft:item\",name:\"minecraft:dirt\"}]}]}";
        let (ok, sent) = operator(&mut p, &format!("loot replace entity Guest weapon.mainhand loot {table}"));
        assert!(ok, "{sent}");
        let guest = p.s.lan.as_ref().and_then(|l| l.guests[0].ctx.as_deref()).expect("guest in game");
        let hand = guest.slots[36 + guest.held as usize].as_ref().map(|s| s.id.as_str());
        assert_eq!(hand, Some("minecraft:dirt"), "the guest's hand");
        assert!(p.s.slots[36 + p.s.held as usize].is_none(), "the host's hand changed");
        p.s.lan_close();
    }
}
