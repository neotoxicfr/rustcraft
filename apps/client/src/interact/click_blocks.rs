//! Right click on a block, run here at once as the game's client does: what the block answers
//! (`rc_sim::click_prediction`), then what the held item does to it
//! (`rc_sim::item_on_block_prediction`), both by the server's own rules read on this client's
//! world. This file reads the held stack for them and applies their effects: states of blocks,
//! stack used or turned into another, food, sounds and particles the server sends to the others
//! only. The server's answer then confirms or undoes the blocks and the stacks.

use rc_physics::Aabb;
use rc_proto::nbt::Nbt;
use rc_proto::varint::read_varint;
use rc_packets::entity::Meta;
use rc_packets::item::ItemStack;
use rc_sim::click_prediction::{BlockAnswer, BlockUse, BlockUseEffect, HeldFacts};
use rc_sim::item_on_block_prediction::{ItemAnswer, ItemEffect, ItemOnBlock, Surroundings};
use serde_json::Value;

use super::{BlockClickAt, ClientWorld, UseRes};
use crate::entities::{Entity, dragon_parts};
use crate::item_use::{ItemView, UseIds};
use crate::particles::{Kind as PKind, Options as POptions};
use crate::stack::ComponentIds;

/// Food and saturation of a slice of cake.
const CAKE_SLICE: (i32, f32) = (2, 0.4);

/// `minecraft:block_transformer` registry as received, in network order: contents sent, or read
/// from the game's files (`read`) for the known pack.
pub(crate) type Transformers = Vec<(String, Option<Value>)>;

pub(crate) fn transformers(entries: &[(String, Option<Nbt>)], read: impl Fn(&str) -> Option<Vec<u8>>) -> Transformers {
    let from_file = |name: &str| {
        let (ns, path) = name.split_once(':').unwrap_or(("minecraft", name));
        serde_json::from_slice(&read(&format!("data/{ns}/block_transformer/{path}.json"))?).ok()
    };
    let contents = |(name, sent): &(String, Option<Nbt>)| match sent {
        Some(n) => Some(rc_client::world_types::nbt_json(n)),
        None => from_file(name),
    };
    entries.iter().map(|e| (e.0.clone(), contents(e))).collect()
}

/// The held stack, read for the rules of the blocks (`None`: bare hand).
pub(crate) struct HeldStack<'a> {
    pub stack: Option<&'a ItemStack>,
    pub data: &'a rc_data::VersionData,
    pub ids: &'a UseIds,
    pub components: &'a ComponentIds,
}

impl HeldStack<'_> {
    /// The next point of damage breaks the stack.
    pub(super) fn about_to_break(&self) -> bool {
        use rc_assets::item::StackView;
        let wears_out = self.has("max_damage") && self.has("damage") && !self.has("unbreakable");
        wears_out
            && self.stack.is_some_and(|stack| {
                let info = usize::try_from(stack.item).ok().and_then(|i| self.data.items.get(i));
                let hold = crate::stack::Hold::NONE;
                let view = crate::stack::StackRef { stack, info, ids: self.components, data: self.data, hold };
                view.damage() + 1 >= view.max_damage()
            })
    }

    fn view(&self) -> Option<ItemView<'_>> {
        self.stack.map(|s| ItemView::new(s, self.data, self.ids))
    }

    /// Index in the received registry of the transformer the stack names: its own component, or
    /// its item's (that of the three tool families).
    pub(crate) fn transformer<'t>(&self, table: &'t Transformers) -> Option<&'t Value> {
        let (stack, id) = (self.stack?, self.components.of("block_transformer")?);
        let named = |name: &str| table.iter().position(|(n, _)| n == name);
        let index = match stack.component(id) {
            Some(b) => usize::try_from(read_varint(&mut rc_proto::Reader::new(b)).ok()?).ok()?,
            None if !self.has("block_transformer") => return None,
            None if self.in_tag("minecraft:axes") => named("minecraft:axe")?,
            None if self.in_tag("minecraft:hoes") => named("minecraft:hoe")?,
            None if self.in_tag("minecraft:shovels") => named("minecraft:shovel")?,
            None => return None,
        };
        table.get(index)?.1.as_ref()
    }

    /// Cooldown its use starts, in ticks: its own `use_cooldown`, or its item's.
    fn cooldown_ticks(&self, name: &str) -> Option<i32> {
        let (stack, id) = (self.stack?, self.components.of("use_cooldown")?);
        let seconds = match stack.component(id) {
            Some(b) => f32::from_be_bytes(b.get(..4)?.try_into().ok()?),
            None if !self.has("use_cooldown") => return None,
            None if name == "minecraft:wind_charge" => 0.5,
            None => 1.0,
        };
        Some((seconds * 20.0) as i32)
    }
}

impl HeldFacts for HeldStack<'_> {
    fn in_tag(&self, name: &str) -> bool {
        self.stack.is_some_and(|s| crate::menu_special::in_tag(name, s.item).unwrap_or(false))
    }
    fn has(&self, name: &str) -> bool {
        self.view().is_some_and(|v| v.present(self.components.of(name)))
    }
    fn campfire_input(&self) -> bool {
        self.stack.is_some_and(|s| crate::menu_special::in_set("minecraft:campfire_input", s.item).unwrap_or(false))
    }
    fn water(&self) -> bool {
        let potion = self.view().and_then(|v| v.potion_id()).and_then(|p| usize::try_from(p).ok());
        let names = self.data.registry("minecraft:potion").map(|r| r.entries.as_slice()).unwrap_or(&[]);
        potion.and_then(|p| names.get(p)).is_some_and(|n| n == "minecraft:water")
    }
    fn banner_layers(&self) -> bool {
        self.view().is_some_and(|v| v.banner_has_layers())
    }
    fn stacks(&self) -> bool {
        self.stack.is_some_and(|stack| {
            let (infos, ids) = (&self.data.items, self.components);
            crate::menu::Rules::max_stack(&crate::screens::ItemRules { infos, names: &[], ids, data: self.data }, stack)
                > 1
        })
    }
}

/// Signal a comparator reads from the only frame turned towards `face` that touches the cell `p`,
/// among entities given with their box; `None` without one or with several.
pub(crate) fn frame_signal<'a>(
    entities: impl Iterator<Item = (&'a Entity, Aabb)>,
    p: [i32; 3],
    face: u8,
) -> Option<i32> {
    let cell = Aabb { min: p.map(f64::from), max: p.map(|v| f64::from(v) + 1.0) };
    let mut frames = entities.filter(|(e, b)| {
        matches!(e.kind.as_str(), "item_frame" | "glow_item_frame")
            && e.attach_dir() == i32::from(face)
            && b.intersects(&cell)
    });
    let (frame, _) = frames.next()?;
    if frames.next().is_some() {
        return None;
    }
    let full = matches!(frame.meta.get(&9), Some(Meta::Item(Some(s))) if s.count > 0);
    Some(if full { frame.meta_int(10).unwrap_or(0) % 8 + 1 } else { 0 })
}

/// A part of the ender dragon `e` touches `b`: they count as entities of their own.
pub(crate) fn dragon_part_in(e: &Entity, b: &Aabb) -> bool {
    e.kind == "ender_dragon" && dragon_parts::boxes(e).iter().any(|part| part.intersects(b))
}

impl Surroundings for ClientWorld<'_> {
    fn entity_in(&self, min: [f64; 3], max: [f64; 3]) -> bool {
        let area = Aabb { min, max };
        let touches = |b: &Aabb| b.intersects(&area);
        let app = self.0;
        let me = app.env.game_mode != 3 && touches(&app.player.bounding_box());
        me || app.entities.map.iter().any(|(&id, e)| {
            id != app.entities.local
                && (touches(&app.entity_box(e)) || dragon_part_in(e, &area))
                && crate::pick_targets::not_spectator(e, &app.players)
        })
    }
    fn hanging_in(&self, min: [f64; 3], max: [f64; 3], stops: &dyn Fn(bool, u8) -> bool) -> bool {
        self.0.entities.map.values().any(|e| {
            let painting = e.kind == "painting";
            if !painting && !matches!(e.kind.as_str(), "item_frame" | "glow_item_frame") {
                return false;
            }
            let b = self.0.entity_box(e);
            (0..3).all(|i| b.min[i] < max[i] && b.max[i] > min[i])
                && u8::try_from(e.attach_dir()).is_ok_and(|d| stops(painting, d))
        })
    }
    fn suffocates(&self, p: [i32; 3]) -> bool {
        self.0.phys.suffocating(self.0.act_state(p)) && self.0.block_entities.lid_progress(p).is_none()
    }
}

impl crate::App {
    /// Box of an entity where the server last put it (type, pose, painting variant, framed map).
    pub(super) fn entity_box(&self, e: &crate::entities::Entity) -> rc_physics::Aabb {
        let sizes = self.renderer.as_ref().and_then(|r| r.entities.as_ref());
        let painting = |variant: i32| sizes.and_then(|r| r.painting_size(variant));
        e.bounding_box(self.dims_table(), &painting, crate::debug_render::framed_map(e, &self.component_ids)).1
    }

    pub(super) fn held_facts<'a>(&'a self, stack: Option<&'a ItemStack>) -> HeldStack<'a> {
        HeldStack { stack, data: &self.data, ids: &self.act.ids, components: &self.component_ids }
    }

    /// Reaction of the clicked block of state `clicked` to `stack`, held in `hand`; `None` lets
    /// the item act.
    pub(super) fn click_block(
        &mut self,
        hand: usize,
        stack: Option<&ItemStack>,
        click: BlockClickAt,
        clicked: u32,
    ) -> Option<UseRes> {
        let name = |s: Option<&ItemStack>| s.map_or("", |s| self.item_name(s.item));
        let answer = self.act.placement_rules.as_ref()?.block_use(
            &self.data,
            &ClientWorld(self),
            &BlockUse {
                pos: click.pos,
                face: click.face,
                at: std::array::from_fn(|a| (click.at[a] - f64::from(click.pos[a])) as f32),
                hand,
                item: name(stack),
                held: &self.held_facts(stack),
                off_item: name(self.inventory.offhand()),
                sneaking: self.sneak_key(),
                may_build: self.env.game_mode != 2,
                can_eat: self.hud.food_level() < 20 || self.env.game_mode == 1 || self.act.invulnerable,
                yaw: self.player.yaw,
                player: [self.player.pos[0], self.player.pos[2]],
                sign: self.tech.raw(click.pos),
            },
        );
        if hand == 0 && answer.answer == BlockAnswer::Swing {
            self.predict_hand_feedback(click.pos, clicked);
        }
        for effect in answer.effects {
            self.apply_block_effect(hand, click.pos, effect);
        }
        match answer.answer {
            BlockAnswer::Swing => Some(UseRes::Success { swing: true }),
            BlockAnswer::Quiet => Some(UseRes::Success { swing: false }),
            BlockAnswer::Item => None,
        }
    }

    fn apply_block_effect(&mut self, hand: usize, pos: [i32; 3], effect: BlockUseEffect) {
        match effect {
            BlockUseEffect::SetBlock(at, state) => self.act_set_block(at, state),
            BlockUseEffect::UseOne => self.use_one_held(hand),
            BlockUseEffect::TurnOneInto(item) => {
                let Some(made) = self.plain_stack(item) else { return };
                let slot = self.held_menu_slot(hand);
                self.inventory.take_one(slot);
                self.put_in_hand_or_inventory(slot, made);
            }
            BlockUseEffect::Give(item) => {
                if let Some(stack) = self.plain_stack(&item) {
                    self.add_to_inventory(stack);
                }
            }
            BlockUseEffect::EatCake => self.hud.eat(CAKE_SLICE.0, CAKE_SLICE.1),
            BlockUseEffect::WicksOut(state) => {
                for off in crate::block_anim::wicks(&self.data, state) {
                    let at = std::array::from_fn(|a| f64::from(pos[a]) + off[a] * 0.0625);
                    self.particles.spawn(PKind::Smoke, &POptions::default(), at, [0.0, f64::from(0.1f32), 0.0]);
                }
            }
            BlockUseEffect::CampfireOut(state) => self.campfire_out_smoke(pos, state),
            BlockUseEffect::OreDust => self.spawn_redstone_ore_dust_at(pos),
            BlockUseEffect::HoneySound => {
                if let Some(a) = self.audio.get() {
                    let feet = Some(self.player.pos);
                    a.play("minecraft:item.bottle.fill", rc_audio::Category::Block, feet, 1.0, 1.0, None);
                }
            }
        }
    }

    /// Smoke of a campfire put out by the player: twenty columns, each with a small smoke.
    fn campfire_out_smoke(&mut self, pos: [i32; 3], state: u32) {
        let signal = self.state_prop(state, "signal_fire").as_deref() == Some("true");
        let column = if signal { PKind::CampfireSignalSmoke } else { PKind::CampfireCosySmoke };
        let [x, y, z] = pos.map(f64::from);
        let forced = POptions { force: true, ..Default::default() };
        for _ in 0..20 {
            let act = &mut self.act;
            let mut side = |over: f64| act.rand() / over * if act.rand() < 0.5 { 1.0 } else { -1.0 };
            let (dx, dz, sx, sz) = (side(3.0), side(3.0), side(4.0), side(4.0));
            let up = act.rand() + act.rand();
            self.particles.spawn_visible(column, &forced, [x + 0.5 + dx, y + up, z + 0.5 + dz], [0.0, 0.07, 0.0]);
            let low = [x + 0.5 + sx, y + 0.4, z + 0.5 + sz];
            self.particles.spawn(PKind::Smoke, &POptions::default(), low, [0.0, 0.005, 0.0]);
        }
    }

    /// What `stack`, held in `hand`, does to a block that left it the click; `None` for an item
    /// with a prediction of its own (block to place, bone meal, brush, fire).
    pub(super) fn click_with_item(&mut self, hand: usize, stack: &ItemStack, click: BlockClickAt) -> Option<UseRes> {
        let held = self.held_facts(Some(stack));
        let shield =
            self.inventory.offhand().is_some_and(|o| ItemView::new(o, &self.data, &self.act.ids).blocks_attacks());
        let sizes = self.renderer.as_ref().and_then(|r| r.entities.as_ref());
        // Registry reference of the stack's painting variant: index + 1.
        let variant = self.component_ids.of("painting/variant").and_then(|id| stack.component(id));
        let variant = variant.and_then(|b| read_varint(&mut rc_proto::Reader::new(b)).ok());
        let painting = variant.and_then(|v| sizes?.painting_size(v - 1));
        let r = self.act.placement_rules.as_ref()?.item_on_block(
            &self.data,
            &ClientWorld(self),
            &ItemOnBlock {
                pos: click.pos,
                face: click.face,
                at: click.at,
                eye: self.player_eyes(),
                item: self.item_name(stack.item),
                held: &held,
                transformer: held.transformer(&self.act.transformers),
                painting: painting.map(|(w, h)| (i32::from(w), i32::from(h))),
                shield_ready: shield && hand == 0,
                sneaking: self.sneak_key(),
                gliding: self.player.fall_flying,
                may_spawn: self.egg_may_hatch(self.item_name(stack.item)),
            },
        )?;
        for effect in r.effects {
            self.apply_item_effect(hand, effect);
        }
        Some(match r.answer {
            ItemAnswer::Swing => UseRes::Success { swing: true },
            ItemAnswer::Quiet => UseRes::Success { swing: false },
            ItemAnswer::Fail => UseRes::Fail,
            ItemAnswer::Pass => UseRes::Pass,
        })
    }

    /// The mob of spawn egg `item` may appear at the difficulty this client knows.
    pub(super) fn egg_may_hatch(&self, item: &str) -> bool {
        let mob = item.strip_suffix("_spawn_egg");
        self.exact.difficulty.0 != 0 || mob.is_none_or(rc_data::rules::allowed_in_peaceful)
    }

    fn apply_item_effect(&mut self, hand: usize, effect: ItemEffect) {
        match effect {
            ItemEffect::SetBlock(at, state) => self.act_set_block(at, state),
            ItemEffect::UseOne => self.use_one_held(hand),
            ItemEffect::TurnOneInto(item) => {
                if !self.world_sounds.instabuild {
                    self.fill_held(hand, item, false);
                }
            }
            ItemEffect::BlockSound(name, at) => {
                if let Some(a) = self.audio.get() {
                    let c = at.map(|v| f64::from(v) + 0.5);
                    a.play(&name, rc_audio::Category::Block, Some(c), 1.0, 1.0, None);
                }
            }
            ItemEffect::WorldEvent(id, at) => self.fx_level_event(id, at, 0),
            ItemEffect::FollowLodestone(at) => self.compass_follows(hand, at),
        }
    }

    /// Compass set on the lodestone at `at`: a lone compass changes in hand; one of a stack, or
    /// one used with infinite materials, joins the inventory as a new compass.
    fn compass_follows(&mut self, hand: usize, at: [i32; 3]) {
        let Some(id) = self.component_ids.of("lodestone_tracker") else { return };
        let slot = self.held_menu_slot(hand);
        let Some(held) = self.inventory.menu.get(slot).cloned().flatten() else { return };
        let mut set = held.clone();
        set.count = 1;
        set.added.retain(|c| c.0 != id);
        set.added.push((id, lodestone_bytes(&self.dimension, at).into()));
        set.removed.retain(|&c| c != id);
        if held.count == 1 && !self.world_sounds.instabuild {
            self.inventory.menu[slot] = Some(set);
        } else {
            self.use_one_held(hand);
            self.add_to_inventory(set);
        }
    }

    /// What a use that succeeded at once leaves on the stack as it was before: its cooldown.
    pub(super) fn after_use(&mut self, before: &ItemStack) {
        let ticks = self.held_facts(Some(before)).cooldown_ticks(self.item_name(before.item));
        let group = crate::hud::cooldown_group(before, &self.item_names, self.component_ids.of("use_cooldown"));
        if let (Some(ticks), Some(group)) = (ticks, group) {
            self.cooldowns.apply(&group, ticks);
        }
    }

    /// One `item` (by name) without components of its own.
    pub(super) fn plain_stack(&self, item: &str) -> Option<ItemStack> {
        let item =
            crate::item_ids::item_id(&self.data, &self.item_names, item, crate::item_ids::indexed_name_lookups())?;
        Some(ItemStack { item, count: 1, added: Vec::new(), removed: Vec::new() })
    }
}

/// `lodestone_tracker` component: target present (dimension, position), still tracked.
pub(crate) fn lodestone_bytes(dimension: &str, [x, y, z]: [i32; 3]) -> Vec<u8> {
    let mut b = vec![1];
    rc_proto::write_str(&mut b, dimension);
    let packed = (i64::from(x) & 0x3ff_ffff) << 38 | (i64::from(z) & 0x3ff_ffff) << 12 | (i64::from(y) & 0xfff);
    b.extend_from_slice(&packed.to_be_bytes());
    b.push(1);
    b
}
