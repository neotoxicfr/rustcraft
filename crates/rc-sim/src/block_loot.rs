//! Loot of a block taken out of the world: broken by an entity (the player, a mob, an arrow), by
//! the world (a piston, a fluid, a lost support…) or blown up. All share one draw: the block's
//! table resolved once per block, its properties and its block entity lent to the context, the
//! table's sequence (or the level's random) taken out for the draw and put back after.
//!
//! `RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0` keeps the former draw (below), which copied the
//! properties, cloned the block entity, wrote the table's name and looked it up twice.

use std::sync::Arc;

use serde_json::Value;

use crate::loot::{BlockProps, Ctx, Loot, LootWorld};
use crate::player::Stack;
use crate::progress::pred::{Ctx as WorldCtx, Who};
use crate::rng::Rng;
use crate::server::Server;

/// The entity a block leaves the world by: the `this` entity of its loot's conditions.
#[derive(Clone, Copy)]
pub(crate) enum Breaker<'a> {
    /// The world itself (a fluid, a piston, a lost support, a bed blowing up…): no entity, so an
    /// entity condition fails, even one that tests nothing about it.
    Nobody,
    Entity(Who<'a>),
    /// An entity no longer held when the loot is drawn, of which only the type is known (a primed
    /// TNT, a fireball, an end crystal…).
    Typed(&'static str),
}

impl<'a> Breaker<'a> {
    fn held(self) -> Option<Who<'a>> {
        match self {
            Breaker::Entity(who) => Some(who),
            Breaker::Nobody | Breaker::Typed(_) => None,
        }
    }
}

/// How a block leaves the world, as its loot sees it.
#[derive(Clone, Copy)]
pub(crate) enum BlockRemoval<'a> {
    /// Broken with `tool` (an empty hand: `None`).
    Mined { tool: Option<&'a Stack>, breaker: Breaker<'a> },
    /// Blown up by the entity `source`, with an empty tool; `radius` when the explosion's loot
    /// decays.
    Blown { radius: Option<f32>, source: Breaker<'a> },
}

impl<'a> BlockRemoval<'a> {
    /// The tool, the radius of the explosion when its loot decays, and the entity behind it.
    fn parts(self) -> (Option<&'a Stack>, Option<f32>, Breaker<'a>) {
        match self {
            BlockRemoval::Mined { tool, breaker } => (tool, None, breaker),
            BlockRemoval::Blown { radius, source } => (None, radius, source),
        }
    }
}

impl Server {
    /// Loot table of the block of `state`, resolved once per block.
    pub(crate) fn block_loot_table(&self, state: u32) -> Option<Arc<Value>> {
        let block = self.data.state(state)?.block;
        let key = self.data.blocks.get(usize::from(block))?.loot_table.as_deref();
        self.life.pack.block_loot_table(u32::from(block), key)
    }

    /// Name of the loot table of the block of `state`, as the game gives it (a wall torch
    /// names `minecraft:blocks/torch`); `None` for a block that drops nothing.
    pub(crate) fn block_loot_table_key(&self, state: u32) -> Option<&str> {
        self.data.block_of(state)?.loot_table.as_deref()
    }

    /// The state whose table a block removed at `p` draws: a cell a piston is moving gives the
    /// loot of the block it carries, and nothing once its moving block is gone, like the game.
    pub(crate) fn loot_state(&self, p: [i32; 3], state: u32) -> Option<u32> {
        if self.view().kind(state) != crate::blocks::Kind::MovingPiston {
            return Some(state);
        }
        self.bs.movers.get(&p).map(|m| m.moved)
    }

    /// Loot of block `state` at `p`, removed as `how` says. The caller checks the
    /// `block_drops` rule when the removal does (a player's mining draws even without it).
    pub(crate) fn draw_block_loot(&mut self, p: [i32; 3], state: u32, how: BlockRemoval<'_>) -> Vec<Stack> {
        if !crate::loot::loot_context_borrowed() {
            return self.block_loot_with_owned_context(p, state, how);
        }
        let Some(state) = self.loot_state(p, state) else { return Vec::new() };
        let Some(table) = self.block_loot_table(state) else { return Vec::new() };
        let sequence = table["random_sequence"].as_str();
        let mut rng = match sequence {
            Some(s) => *self.life.seqs.get(s),
            None => self.life.rng,
        };
        let drops = self.draw_block_table(&table, p, state, how, &mut rng);
        match sequence {
            Some(s) => *self.life.seqs.get(s) = rng,
            None => self.life.rng = rng,
        }
        drops
    }

    /// The draw itself, the world only read: the generator was taken out by the caller.
    fn draw_block_table(&self, table: &Value, p: [i32; 3], state: u32, how: BlockRemoval<'_>, rng: &mut Rng) -> Vec<Stack> {
        let block = self.data.block_of(state).map_or("", |b| b.name.as_str());
        let tag = |t: &str, n: &str| self.block_name_tagged(t, n);
        let loot = Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &tag };
        let (tool, explosion, _) = how.parts();
        self.with_block_loot_world(p, state, how, |world| {
            let ctx = Ctx {
                block: Some((block, BlockProps::State(state))),
                tool: Some(tool),
                explosion,
                block_entity: self.block_entity(p),
                world: Some(world),
                ..Default::default()
            };
            loot.drops_of_table(table, &ctx, rng)
        })
    }

    /// Runs `draw` with the world as the loot of block `state`, removed from `p` as `how` says,
    /// sees it: the centre of the block, its tool, and the entity behind the removal.
    fn with_block_loot_world<T>(
        &self,
        p: [i32; 3],
        state: u32,
        how: BlockRemoval<'_>,
        draw: impl FnOnce(&dyn LootWorld) -> T,
    ) -> T {
        let (tool, explosion, breaker) = how.parts();
        let known_type = |predicate: &Value| match breaker {
            Breaker::Typed(ty) => self.p_entity_of_type(predicate, ty),
            Breaker::Nobody | Breaker::Entity(_) => false,
        };
        let world = self.loot_world_with_entities(WorldCtx {
            this: breaker.held(),
            origin: Some(p.map(|c| f64::from(c) + 0.5)),
            block: Some(state),
            tool: Some(tool),
            explosion,
            this_known_by: matches!(breaker, Breaker::Typed(_)).then_some(&known_type),
            ..Default::default()
        });
        draw(&world)
    }

    /// Former draw of a removed block (`RUSTCRAFT_OPT_LOOT_BORROWED_CONTEXT=0`).
    pub(crate) fn block_loot_with_owned_context(
        &mut self,
        p: [i32; 3],
        state: u32,
        how: BlockRemoval<'_>,
    ) -> Vec<Stack> {
        let Some(state) = self.loot_state(p, state) else { return Vec::new() };
        let Some(table_id) = self.block_loot_table_key(state).map(str::to_owned) else { return Vec::new() };
        let block = self.state_name(state).to_owned();
        let props: Vec<(String, String)> =
            self.data.state_properties(state).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
        let be = self.block_entity(p).cloned();
        let tags = &self.block_tags;
        let data = &self.data;
        let tag_fn = |tag: &str, name: &str| {
            let id = data.blocks.iter().position(|b| b.name == name).map(|i| i as u32);
            id.is_some_and(|id| tags.get(tag).is_some_and(|v| v.binary_search(&id).is_ok()))
        };
        let seq =
            self.life.pack.get("loot_table", &table_id).and_then(|t| t["random_sequence"].as_str().map(str::to_owned));
        let mut rng = match &seq {
            Some(s) => *self.life.seqs.get(s),
            None => self.life.rng,
        };
        let (tool, explosion, _) = how.parts();
        let drops = self.with_block_loot_world(p, state, how, |world| {
            let loot = Loot { pack: &self.life.pack, items: &self.life.items, block_tag: &tag_fn };
            let ctx = Ctx {
                block: Some((block.as_str(), props.into())),
                tool: Some(tool),
                explosion,
                block_entity: be.as_ref(),
                world: Some(world),
                ..Default::default()
            };
            loot.drops(&table_id, &ctx, &mut rng)
        });
        match &seq {
            Some(s) => *self.life.seqs.get(s) = rng,
            None => self.life.rng = rng,
        }
        drops
    }
}

#[cfg(test)]
#[path = "block_loot_tests.rs"]
mod tests;
