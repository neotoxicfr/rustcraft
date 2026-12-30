//! Enchantments that act where their wearer stands or as it ticks, for every equipment slot of the
//! player and of the mobs (Soul Speed, Frost Walker, or those of a data pack):
//! - `tick`: at the start of each tick of the wearer;
//! - `location_changed`: when the wearer enters another block, lands, leaves spectator mode, or when
//!   the item of a slot changes (its wear included). An effect whose conditions hold is active until
//!   they no longer do, its item changes or the wearer becomes a spectator; an attribute modifier
//!   lasts as long as its effect is active, any other effect acts again at each evaluation.
//!
//! Armor stands and mannequins, which wear equipment too, are not covered.

use serde_json::Value;

use super::{Hit, Role, Side, slot_matches};
use crate::attrs::EquipMod;
use crate::commands::args;
use crate::mobs::cubes::{Archetype, BODY};
use crate::mobs::mob::{Mob, SLOT_NAMES, intern};
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::progress::pred::Ctx;
use crate::projectiles::ench::level_value;
use crate::server::Server;

/// State of the enchantments tied to where a player or a mob stands.
#[derive(Debug, Clone, Default)]
pub struct WornEffects {
    /// Block of the last evaluation (another one starts a new evaluation).
    last: Option<[i32; 3]>,
    /// On the ground at the previous tick (a landing starts a new evaluation).
    grounded: bool,
    /// Spectator player at the previous tick.
    spectator: bool,
    /// Nothing on an entity that wears none of these enchantments.
    worn: Option<Box<Worn>>,
}

#[derive(Debug, Clone, Default)]
struct Worn {
    /// The item last seen in each slot (`SLOT_NAMES`), only if it carries such an enchantment.
    items: [Option<Stack>; 8],
    /// Active effects: slot, enchantment, rank in its list.
    active: Vec<(usize, String, usize)>,
    /// Modifiers of a mob's attributes that the simulation does not model.
    mods: Vec<EquipMod>,
}

impl Worn {
    /// Itself, unless it holds nothing.
    fn kept(self: Box<Worn>) -> Option<Box<Worn>> {
        (self.items.iter().any(Option::is_some) || !self.active.is_empty()).then_some(self)
    }
}

impl WornEffects {
    /// The value of attribute `name`, not modelled by the simulation, of a mob.
    pub(crate) fn unmodeled_attribute(&self, name: &str, base: f64) -> f64 {
        let Some(worn) = self.worn.as_ref().filter(|w| !w.mods.is_empty()) else { return base };
        let mods: Vec<_> = worn.mods.iter().filter(|m| m.attr == name).map(|m| (m.id.clone(), m.amount, m.op)).collect();
        crate::effects::attribute_value(base, &mods)
    }
}

/// The modifier of an `attribute` effect worn in the slot `k`.
fn modifier(e: &Value, lvl: i32, k: usize) -> Option<EquipMod> {
    Some(EquipMod {
        attr: args::id(e["attribute"].as_str()?),
        id: format!("{}/{}", args::id(e["id"].as_str()?), SLOT_NAMES[k]),
        amount: f64::from(level_value(&e["amount"], lvl)),
        op: crate::attrs::op_of(e["operation"].as_str()),
    })
}

impl Server {
    /// The item carries an enchantment with an effect `tick` or `location_changed`.
    fn acts_worn(&self, s: &Stack) -> bool {
        use rc_proto::nbt::Nbt;
        let Some(e) = crate::items::component(s, "minecraft:enchantments") else { return false };
        let Nbt::Compound(levels) = e.get("levels").unwrap_or(e) else { return false };
        let acting = self.life.pack.worn_enchantments();
        levels.iter().any(|(id, _)| acting.iter().any(|a| a == id || a.strip_prefix("minecraft:") == Some(id)))
    }

    /// Start of the player's tick: `tick` effects, then those tied to where it stands.
    pub(crate) fn player_worn_tick(&mut self) {
        let mut state = std::mem::take(&mut self.life.attrs.worn);
        let items: [Option<Stack>; 8] = std::array::from_fn(|k| self.equip_stack(k).filter(|s| self.acts_worn(s)).cloned());
        let (grounded, spectator) = (self.on_ground, self.game_mode == 3);
        let mut wearer = Hit { ty: "", victim: Side::Player, attacker: None, proj: None, direct: false };
        if items.iter().any(Option::is_some) || state.worn.is_some() {
            let alive = !self.life.vit.dead;
            if alive {
                self.worn_tick_effects(&mut wearer, &items);
            }
            let left_spectator = state.spectator && !spectator;
            if spectator && !state.spectator {
                self.stop_worn_effects(&mut wearer, &mut state);
            }
            let place = (alive && !spectator).then(|| self.pos.map(|v| v.floor() as i32));
            let moved = place.is_some_and(|p| state.last != Some(p) || grounded && !state.grounded || left_spectator);
            self.worn_location_effects(&mut wearer, &mut state, items, moved);
        }
        state.last = Some(self.pos.map(|v| v.floor() as i32));
        state.grounded = grounded;
        state.spectator = spectator;
        self.life.attrs.worn = state;
    }

    /// `tick` effects of what the mob wears (start of its base tick).
    pub(crate) fn mob_worn_tick_effects(&mut self, m: &mut Mob) {
        if !m.equipment.iter().flatten().any(|s| self.acts_worn(s)) {
            return;
        }
        let items = std::array::from_fn(|k| m.equipment[k].as_ref().filter(|s| self.acts_worn(s)).cloned());
        let mut wearer = Hit { ty: "", victim: Side::Mob(m), attacker: None, proj: None, direct: false };
        self.worn_tick_effects(&mut wearer, &items);
    }

    /// Effects of what the mob wears tied to where it stands (after the air supply of its base tick).
    pub(crate) fn mob_worn_location(&mut self, m: &mut Mob) {
        let (place, grounded) = (m.block_pos(), m.on_ground);
        let mut state = std::mem::take(&mut m.worn);
        if state.worn.is_some() || m.equipment.iter().flatten().any(|s| self.acts_worn(s)) {
            let items = std::array::from_fn(|k| m.equipment[k].as_ref().filter(|s| self.acts_worn(s)).cloned());
            let moved = m.alive() && (state.last != Some(place) || grounded && !state.grounded);
            let mut wearer = Hit { ty: "", victim: Side::Mob(m), attacker: None, proj: None, direct: false };
            self.worn_location_effects(&mut wearer, &mut state, items, moved);
        }
        if m.kind == Kind::SulfurCube && m.alive() && (state.last != Some(place) || grounded && !state.grounded) {
            let item = m.equipment[BODY].clone();
            self.cube_located_effects(m, &mut state, item.as_ref(), None);
        }
        state.last = Some(place);
        state.grounded = grounded;
        m.worn = state;
    }

    /// The item a sulfur cube swallowed changed: the effects its archetypes had where it stands stop,
    /// and those of the archetypes `previous` did not have start.
    pub(crate) fn cube_item_location(&mut self, m: &mut Mob, previous: Option<&Stack>) {
        let mut state = std::mem::take(&mut m.worn);
        let former = previous.map(|s| self.matching_archetypes(s)).unwrap_or_default();
        if let Some(mut worn) = state.worn.take() {
            let mut wearer = Hit { ty: "", victim: Side::Mob(m), attacker: None, proj: None, direct: false };
            for a in &former {
                for (rank, x) in a.located.iter().enumerate() {
                    if let Some(i) = worn.active.iter().position(|(_, id, r)| *id == a.id && *r == rank) {
                        worn.active.remove(i);
                        self.stop_worn(&mut wearer, &mut worn, &x["effect"], 1, BODY);
                    }
                }
            }
            state.worn = worn.kept();
        }
        let item = m.equipment[BODY].clone();
        self.cube_located_effects(m, &mut state, item.as_ref(), Some(&former));
        m.worn = state;
    }

    /// The effects the archetypes of `item`, that the sulfur cube `m` swallowed, have where it
    /// stands; but those of `former`.
    fn cube_located_effects(
        &mut self,
        m: &mut Mob,
        state: &mut WornEffects,
        item: Option<&Stack>,
        former: Option<&[Archetype]>,
    ) {
        let Some(item) = item else { return };
        let mut now = self.matching_archetypes(item);
        now.retain(|a| !a.located.is_empty() && !former.is_some_and(|f| f.iter().any(|b| b.id == a.id)));
        if now.is_empty() {
            return;
        }
        let mut worn = state.worn.take().unwrap_or_default();
        let mut wearer = Hit { ty: "", victim: Side::Mob(m), attacker: None, proj: None, direct: false };
        for a in &now {
            self.located_effects(&mut wearer, &mut worn, BODY, &a.id, &a.located, 1, true);
        }
        state.worn = worn.kept();
    }

    fn worn_tick_effects(&mut self, wearer: &mut Hit<'_>, items: &[Option<Stack>; 8]) {
        for (k, item) in items.iter().enumerate() {
            let Some(item) = item else { continue };
            for (lvl, def) in self.ench_defs(item) {
                let Some(Value::Array(list)) = def["effects"].get("minecraft:tick") else { continue };
                if !slot_matches(&def, SLOT_NAMES[k]) {
                    continue;
                }
                for x in list {
                    if self.worn_condition(wearer, x, lvl, None) {
                        let at = self.side_pos(&wearer.victim);
                        self.entity_effect(wearer, &x["effect"], lvl, Role::Victim, k, Role::Victim, at);
                    }
                }
            }
        }
    }

    /// Conditions of the effect `x` on its wearer, `active` telling whether it already acts there
    /// (`location_changed`).
    fn worn_condition(&mut self, wearer: &Hit<'_>, x: &Value, lvl: i32, active: Option<bool>) -> bool {
        let Some(conditions) = x.get("requirements") else { return true };
        let mut world = self.life.rng;
        let ctx = Ctx {
            this: Some(wearer.victim.who()),
            origin: Some(self.side_pos(&wearer.victim)),
            enchantment_active: active,
            ..Ctx::default()
        };
        let holds = self.ench_req(conditions, &ctx, lvl, &mut world);
        self.life.rng = world;
        holds
    }

    /// Evaluation of the effects tied to the place: those of every slot if the wearer `moved`, then
    /// those of the slots whose item changed, stopped for the former item first.
    fn worn_location_effects(
        &mut self,
        wearer: &mut Hit<'_>,
        state: &mut WornEffects,
        items: [Option<Stack>; 8],
        moved: bool,
    ) {
        let mut worn = state.worn.take().unwrap_or_default();
        if moved {
            for (k, item) in items.iter().enumerate() {
                if let Some(item) = item {
                    self.worn_item_effects(wearer, &mut worn, k, item);
                }
            }
        }
        let changed: [bool; 8] = std::array::from_fn(|k| worn.items[k] != items[k]);
        for k in (0..8).filter(|&k| changed[k]) {
            if let Some(former) = worn.items[k].take() {
                self.stop_worn_item(wearer, &mut worn, k, &former);
            }
        }
        for (k, item) in items.into_iter().enumerate().filter(|(k, _)| changed[*k]) {
            if let Some(item) = &item {
                self.worn_item_effects(wearer, &mut worn, k, item);
            }
            worn.items[k] = item;
        }
        state.worn = worn.kept();
    }

    /// `location_changed` effects of the item of slot `k`: each one whose conditions hold acts, and
    /// becomes active; one that no longer holds stops.
    fn worn_item_effects(&mut self, wearer: &mut Hit<'_>, worn: &mut Worn, k: usize, item: &Stack) {
        for (id, lvl) in crate::enchanting::read_comp(&self.life.items, item, "minecraft:enchantments") {
            let Some(def) = self.life.pack.get("enchantment", &id) else { continue };
            let Some(Value::Array(list)) = def["effects"].get("minecraft:location_changed") else { continue };
            let in_its_slot = slot_matches(&def, SLOT_NAMES[k]);
            self.located_effects(wearer, worn, k, &id, list, lvl, in_its_slot);
        }
    }

    /// The effects `list` that `id` (an enchantment, or the archetype of a sulfur cube) has where
    /// its wearer stands: each one whose conditions hold acts, and becomes active; one that no
    /// longer holds stops.
    #[allow(clippy::too_many_arguments)]
    fn located_effects(
        &mut self,
        wearer: &mut Hit<'_>,
        worn: &mut Worn,
        k: usize,
        id: &str,
        list: &[Value],
        lvl: i32,
        in_its_slot: bool,
    ) {
        for (rank, x) in list.iter().enumerate() {
            let known = worn.active.iter().position(|(slot, ench, r)| *slot == k && ench == id && *r == rank);
            if in_its_slot && self.worn_condition(wearer, x, lvl, Some(known.is_some())) {
                if known.is_none() {
                    worn.active.push((k, id.to_owned(), rank));
                }
                self.act_worn(wearer, worn, &x["effect"], lvl, k, known.is_none());
            } else if let Some(i) = known {
                worn.active.remove(i);
                self.stop_worn(wearer, worn, &x["effect"], lvl, k);
            }
        }
    }

    /// Stops the active effects of the enchantments the item `former` of slot `k` carried.
    fn stop_worn_item(&mut self, wearer: &mut Hit<'_>, worn: &mut Worn, k: usize, former: &Stack) {
        for (id, lvl) in crate::enchanting::read_comp(&self.life.items, former, "minecraft:enchantments") {
            let ranks: Vec<usize> =
                worn.active.iter().filter(|(slot, ench, _)| *slot == k && *ench == id).map(|a| a.2).collect();
            if ranks.is_empty() {
                continue;
            }
            worn.active.retain(|(slot, ench, _)| *slot != k || *ench != id);
            let Some(def) = self.life.pack.get("enchantment", &id) else { continue };
            for rank in ranks {
                self.stop_worn(wearer, worn, &def["effects"]["minecraft:location_changed"][rank]["effect"], lvl, k);
            }
        }
    }

    /// Stops every active effect (the player becomes a spectator).
    fn stop_worn_effects(&mut self, wearer: &mut Hit<'_>, state: &mut WornEffects) {
        let Some(worn) = &mut state.worn else { return };
        for k in 0..8 {
            if let Some(item) = worn.items[k].clone() {
                self.stop_worn_item(wearer, worn, k, &item);
            }
        }
    }

    fn act_worn(&mut self, wearer: &mut Hit<'_>, worn: &mut Worn, e: &Value, lvl: i32, k: usize, starts: bool) {
        match e["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "all_of" => {
                for x in e["effects"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                    self.act_worn(wearer, worn, x, lvl, k, starts);
                }
            }
            "attribute" => {
                let Some(m) = modifier(e, lvl, k).filter(|_| starts) else { return };
                match &mut wearer.victim {
                    Side::Player => {
                        let mods = &mut self.life.attrs.mods;
                        mods.retain(|o| o.attr != m.attr || o.id != m.id);
                        mods.push(m);
                    }
                    Side::Mob(mob) => match mob.attrs.by_name_mut(&m.attr) {
                        Some(a) => a.set_mod(intern(&m.id), m.amount, m.op),
                        None => worn.mods.push(m),
                    },
                    _ => {}
                }
            }
            _ => {
                let at = self.side_pos(&wearer.victim);
                self.entity_effect(wearer, e, lvl, Role::Victim, k, Role::Victim, at);
            }
        }
    }

    /// Only the attribute modifiers have something to undo.
    fn stop_worn(&mut self, wearer: &mut Hit<'_>, worn: &mut Worn, e: &Value, lvl: i32, k: usize) {
        match e["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "all_of" => {
                for x in e["effects"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                    self.stop_worn(wearer, worn, x, lvl, k);
                }
            }
            "attribute" => {
                let Some(m) = modifier(e, lvl, k) else { return };
                let other = |o: &EquipMod| o.attr != m.attr || o.id != m.id;
                match &mut wearer.victim {
                    Side::Player => self.life.attrs.mods.retain(other),
                    Side::Mob(mob) => match mob.attrs.by_name_mut(&m.attr) {
                        Some(a) => a.remove_mod(intern(&m.id)),
                        None => worn.mods.retain(other),
                    },
                    _ => {}
                }
            }
            _ => {}
        }
    }
}
