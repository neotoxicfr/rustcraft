//! Component conditions and choices of the item definitions of a resource pack, judged by the
//! client on the stacks that it draws.
//!
//! The predicates are the server's own (`progress::pred`), read here with the registries and the
//! tags that the client received: one source for both, no copy of the rules.

use std::sync::Arc;

use rc_data::VersionData;
use rc_proto::nbt::Nbt;
use rc_proto_v777::item::ItemStack;
use serde_json::Value;

use crate::items::{Items, canonical, component, json_data, nbt_eq};
use crate::netstack::NetCodec;
use crate::player::Stack;
use crate::progress::pred::{in_set, json_eq_nbt};
use crate::recipes::json_to_nbt;
use crate::registries::{Registries, Tags};
use crate::resource_id::full_id;

/// What the tests read besides the stack.
pub struct ComponentTests {
    items: Items,
    net: NetCodec,
    regs: Registries,
}

impl ComponentTests {
    /// `synced`: the registries received, entries in the order of their ids; `tags`: by registry.
    pub fn new(data: &Arc<VersionData>, synced: Vec<(String, Vec<String>)>, tags: Tags) -> Self {
        let regs = Registries { synced, tags, ..Default::default() };
        let items = Items::new(data.clone(), &regs.tags);
        ComponentTests { items, net: NetCodec::new(data, &regs), regs }
    }

    /// Predicate `kind` (type of component predicate, or type of component: its presence) of value
    /// `value` on a stack.
    pub fn matches(&self, kind: &str, value: &Value, s: &ItemStack) -> bool {
        self.net.from_net(&self.items, s).is_some_and(|s| self.p_partial(&full_id(kind), value, &s))
    }

    /// Component `name` of a stack, its item's default included, equal to `value`.
    pub fn equals(&self, name: &str, value: &Value, s: &ItemStack) -> bool {
        let name = full_id(name);
        let have = self.net.from_net(&self.items, s).and_then(|s| self.p_component(&s, &name));
        let Some(have) = have else { return false };
        if json_eq_nbt(value, &have) {
            return true;
        }
        // Two ways to write one value: the same text, or the same form once read by the game.
        let want = json_to_nbt(value);
        match name.as_ref() {
            "minecraft:custom_name" | "minecraft:item_name" => rc_text::from_nbt(&want) == rc_text::from_nbt(&have),
            "minecraft:lore" => {
                let lines = |v: &Nbt| match v {
                    Nbt::List(l) => Some(l.iter().map(rc_text::from_nbt).collect::<Vec<_>>()),
                    _ => None,
                };
                lines(&want).is_some_and(|w| lines(&have) == Some(w))
            }
            _ => {
                let (want, have) = (canonical(&name, &json_data(value)), canonical(&name, &have));
                want.zip(have).is_some_and(|(w, h)| nbt_eq(&w, &h))
            }
        }
    }

    // What the item predicates of `progress::pred` ask of the one that judges them.

    pub(crate) fn p_set(&self, reg: &str, v: &Value, id: &str) -> bool {
        in_set(v, id, &|tag, id| self.p_tag(reg, tag, id))
    }

    fn p_tag(&self, reg: &str, tag: &str, id: &str) -> bool {
        let tag = full_id(tag.trim_start_matches('#'));
        let Some((_, tags)) = self.regs.tags.iter().find(|(r, _)| r == reg) else { return false };
        let Some((_, ids)) = tags.iter().find(|(n, _)| full_id(n) == tag) else { return false };
        let entries = match self.items.data.registry(reg) {
            Some(r) => &r.entries,
            None => self.regs.entries(reg),
        };
        entries.iter().position(|e| e == id).is_some_and(|i| ids.contains(&(i as i32)))
    }

    pub(crate) fn p_component(&self, s: &Stack, name: &str) -> Option<Nbt> {
        component(s, name).cloned().or_else(|| self.items.default_component(s, name).map(|v| json_to_nbt(&v)))
    }
}
