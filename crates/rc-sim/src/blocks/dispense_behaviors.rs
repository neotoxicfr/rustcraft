//! Dispenser behaviours by item: each known item
//! follows its rule, the others are thrown out in front (common fallback). The "optional" rules
//! play click 1000 when they succeed, 1001 otherwise; all play smoke 2000
//! (direction). Each rule returns the stack left in the slot.

use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use serde_json::Value;

use super::{Dir, Kind, P, flag, rel};
use crate::blocks::rules::*;
use crate::commands::cmds_s9b::Slot;
use crate::commands::ents::E;
use crate::decoration::DKind;
use crate::minecart::CKind;
use crate::mobs::mob::{Mob, SLOT_NAMES};
use crate::mobs::species::Kind as MobKind;
use crate::player::Stack;
use crate::server::Server;

/// Rules whose click depends on earlier shots, by any dispenser of any dimension: the game keeps
/// one "failed" mark per rule and these two do not always write it.
#[derive(Default)]
pub(crate) struct KeptClicks {
    /// A brush found no armadillo to brush: every brush clicks "failed" from then on.
    brush_failed: bool,
    /// The last TNT was refused by the rule: one a sulfur cube swallows leaves the mark as it is.
    tnt_failed: bool,
}

/// Click of an "optional" rule.
fn click(ok: bool) -> i32 {
    if ok { 1000 } else { 1001 }
}

/// The face's yaw: south 0, west 90, north 180, east 270 (up and down as east).
fn face_yaw(f: Dir) -> f32 {
    match f {
        Dir::South => 0.0,
        Dir::West => 90.0,
        Dir::North => 180.0,
        _ => 270.0,
    }
}

/// Stack minus one item (empty: none).
pub(super) fn shrink(mut s: Stack) -> Option<Stack> {
    s.count -= 1;
    (s.count > 0).then_some(s)
}

/// Full buckets emptied in front of the dispenser.
fn filled_bucket(id: &str) -> bool {
    matches!(id, "minecraft:water_bucket" | "minecraft:lava_bucket" | "minecraft:powder_snow_bucket")
        || crate::mobs::sealife::fish::bucket_kind(id).is_some()
}

impl Server {
    /// Dispenses the stack `stack` from slot `i` of the dispenser at `p` facing `f`; returns
    /// the stack left in the slot.
    pub(crate) fn dispense_item(&mut self, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        let front = rel(p, f);
        let id = stack.id.clone();
        match id.as_str() {
            pid if crate::projectiles::dispense::dispensable(pid) => {
                let ev = self.dispense_projectile(p, f.step(), &stack);
                self.dispense_sounds(p, f, ev);
                shrink(stack)
            }
            b if filled_bucket(b) => self.dispense_filled_bucket(p, f, i, stack),
            "minecraft:bucket" => self.dispense_empty_bucket(p, f, i, stack),
            "minecraft:flint_and_steel" => {
                let (rest, ok) = self.dispense_flint(front, f, stack);
                self.dispense_sounds(p, f, if ok { 1000 } else { 1001 });
                rest
            }
            "minecraft:bone_meal" => {
                let ok = self.grow_with_bone_meal(front) || self.grow_water_plant(front, None);
                if ok {
                    self.level_event(1505, front, 15);
                }
                self.dispense_sounds(p, f, if ok { 1000 } else { 1001 });
                if ok { shrink(stack) } else { Some(stack) }
            }
            "minecraft:tnt" => {
                let ok = self.rule("minecraft:tnt_explodes", true);
                if !ok {
                    self.dims.dispenser_clicks.tnt_failed = true;
                } else if !self.dispense_to_sulfur_cube(front, &stack) {
                    self.tnt_prime(front);
                    let at = [f64::from(front[0]) + 0.5, f64::from(front[1]), f64::from(front[2]) + 0.5];
                    self.world_sound("minecraft:entity.tnt.primed", 4, at, 1.0, 1.0);
                    self.game_event_block("minecraft:entity_place", front, None, None);
                    self.dims.dispenser_clicks.tnt_failed = false;
                }
                self.dispense_sounds(p, f, click(!self.dims.dispenser_clicks.tnt_failed));
                if ok { shrink(stack) } else { Some(stack) }
            }
            "minecraft:armor_stand" => {
                // The facing the game draws for every spawned entity, replaced by the face's.
                let _ = self.bs.rng.next_float();
                let at = [f64::from(front[0]) + 0.5, f64::from(front[1]), f64::from(front[2]) + 0.5];
                self.stand_spawn(at, face_yaw(f), &stack);
                self.dispense_sounds(p, f, 1000);
                shrink(stack)
            }
            "minecraft:chest" => {
                if !self.dispense_chest_on_mount(front) {
                    return self.dispense_default(p, f, stack);
                }
                self.dispense_sounds(p, f, 1000);
                shrink(stack)
            }
            "minecraft:brush" => {
                let ok = self.dispense_brush(front, &stack);
                self.dims.dispenser_clicks.brush_failed |= !ok;
                let rest = if ok { self.hurt_dispensed(stack, 16) } else { Some(stack) };
                self.dispense_sounds(p, f, click(!self.dims.dispenser_clicks.brush_failed));
                rest
            }
            "minecraft:wither_skeleton_skull" | "minecraft:carved_pumpkin" => {
                let skull = id == "minecraft:wither_skeleton_skull";
                let placed = self.view().is_air(self.get(front))
                    && if skull { self.wither_can_spawn_mob(front) } else { self.can_spawn_golem(front) };
                let ok = if placed {
                    if skull {
                        self.wither_dispense_skull(front, f.step());
                    } else {
                        let st = self.default_state("minecraft:carved_pumpkin");
                        self.set_update(front, st);
                        self.game_event_block("minecraft:block_place", front, None, None);
                    }
                    true
                } else {
                    self.dispense_equip(front, &stack)
                };
                self.dispense_sounds(p, f, if ok { 1000 } else { 1001 });
                if ok { shrink(stack) } else { Some(stack) }
            }
            s if s.ends_with("shulker_box") => {
                let ok = self.dispense_shulker_box(front, f, &stack);
                self.dispense_sounds(p, f, if ok { 1000 } else { 1001 });
                if ok { shrink(stack) } else { Some(stack) }
            }
            "minecraft:glass_bottle" => self.dispense_glass_bottle(p, f, i, stack),
            "minecraft:glowstone" => {
                let s = self.get(front);
                if self.state_name(s) != "minecraft:respawn_anchor" {
                    return self.dispense_default(p, f, stack);
                }
                let charges = self.view().get_int(s, PropKey::Charges);
                let ok = charges != 4;
                if ok {
                    // The charge of a respawn anchor without a player.
                    let ns = self.view().set_int(s, PropKey::Charges, charges + 1);
                    self.set_block(front, ns, flag::ALL);
                    self.game_event_block("minecraft:block_change", front, None, Some(ns));
                    self.block_sound(front, "minecraft:block.respawn_anchor.charge", 1.0, 1.0);
                }
                self.dispense_sounds(p, f, if ok { 1000 } else { 1001 });
                if ok { shrink(stack) } else { Some(stack) }
            }
            "minecraft:honeycomb" => {
                let s = self.get(front);
                let waxed = self.waxed_of(self.state_name(s)).and_then(|w| self.state_with(&w, &self.props_of(s)));
                let Some(ns) = waxed else { return self.dispense_default(p, f, stack) };
                self.set_update(front, ns);
                self.level_event(3003, front, 0);
                self.block_sound(front, "minecraft:item.honeycomb.wax_on", 1.0, 1.0);
                self.dispense_sounds(p, f, 1000);
                shrink(stack)
            }
            "minecraft:shears" => {
                let ok = self.dispense_shears(front, &stack);
                let rest = if ok { self.hurt_dispensed(stack, 1) } else { Some(stack) };
                self.dispense_sounds(p, f, if ok { 1000 } else { 1001 });
                rest
            }
            "minecraft:potion" => self.dispense_water_potion(p, f, i, stack),
            b if crate::boat::placement::boat_kind_of_item(b).is_some() => self.dispense_boat(p, f, stack),
            c if let Some(kind) = Self::cart_kind_of_item(c) => self.dispense_minecart(p, f, kind, stack),
            _ if self.stack_has(&stack, "minecraft:equippable") => {
                if self.dispense_equip(front, &stack) {
                    self.dispense_sounds(p, f, 1000);
                    shrink(stack)
                } else {
                    self.dispense_default(p, f, stack)
                }
            }
            s if self.item_tag(s, "minecraft:sulfur_cube_swallowable") => {
                if self.dispense_to_sulfur_cube(front, &stack) {
                    self.dispense_sounds(p, f, 1000);
                    shrink(stack)
                } else {
                    self.dispense_default(p, f, stack)
                }
            }
            _ if self.stack_has(&stack, "minecraft:entity_data") && id.ends_with("_spawn_egg") => {
                let rest = if self.dispense_spawn_egg(p, f, &stack) { shrink(stack) } else { Some(stack) };
                self.dispense_sounds(p, f, 1000);
                rest
            }
            _ => self.dispense_default(p, f, stack),
        }
    }

    /// A boat or raft just outside the dispenser's face: on the water in front, or one block
    /// lower over air with water under it; facing away from the dispenser. Anything else in front:
    /// the item is thrown like any other, and the boat's own click and smoke still follow (the
    /// game plays both pairs).
    fn dispense_boat(&mut self, p: P, f: Dir, stack: Stack) -> Option<Stack> {
        let Some(kind) = crate::boat::placement::boat_kind_of_item(&stack.id) else { return Some(stack) };
        let front = rel(p, f);
        let below_front = [front[0], front[1] - 1, front[2]];
        let y_offset = if self.fluid_at(front).kind == 1 {
            1.0
        } else if self.view().is_air(self.get(front)) && self.fluid_at(below_front).kind == 1 {
            0.0
        } else {
            let rest = self.dispense_default(p, f, stack);
            self.dispense_sounds(p, f, 1000);
            return rest;
        };
        let step = f.step().map(f64::from);
        let outside = 0.5625 + crate::boat::WIDTH / 2.0;
        let center = p.map(|v| f64::from(v) + 0.5);
        let pos = [
            center[0] + step[0] * outside,
            center[1] + step[1] * f64::from(1.125f32) + y_offset,
            center[2] + step[2] * outside,
        ];
        self.place_vehicle_from_dispenser(kind, pos, Some(face_yaw(f)), &stack);
        self.dispense_sounds(p, f, 1000);
        shrink(stack)
    }

    /// A minecart on the rail in front, or on the one a block lower over air. Anything else in
    /// front: the item is thrown like any other, then the minecart's own click and smoke follow,
    /// like the boat's.
    fn dispense_minecart(&mut self, p: P, f: Dir, kind: CKind, stack: Stack) -> Option<Stack> {
        let (front, rails) = (rel(p, f), crate::tag_bits::TagId::Rails);
        let below_front = super::below(front);
        let slope = |q: P| self.rail_shape_at(q).is_some_and(|shape| shape.is_slope());
        let y_offset = if self.btag_id(front, rails) {
            if slope(front) { 0.6 } else { 0.1 }
        } else if self.view().is_air(self.get(front)) && self.btag_id(below_front, rails) {
            if f != Dir::Down && slope(below_front) { -0.4 } else { -0.9 }
        } else {
            let rest = self.dispense_default(p, f, stack);
            self.dispense_sounds(p, f, 1000);
            return rest;
        };
        let step = f.step().map(f64::from);
        let pos = [
            f64::from(p[0]) + 0.5 + step[0] * 1.125,
            f64::from(p[1]) + step[1] + y_offset,
            f64::from(p[2]) + 0.5 + step[2] * 1.125,
        ];
        self.place_vehicle_from_dispenser(kind, pos, None, &stack);
        self.dispense_sounds(p, f, 1000);
        shrink(stack)
    }

    /// Runs `act` on each mob touching `cell` that passes `wanted`, in the list's order, taken
    /// out of the list meanwhile, until one answers true. True if one did.
    fn first_mob_in(
        &mut self,
        cell: &rc_physics::Aabb,
        wanted: impl Fn(&Mob) -> bool,
        mut act: impl FnMut(&mut Server, &mut Mob) -> bool,
    ) -> bool {
        let here = |m: &&Mob| !m.removed && wanted(m) && m.bbox().intersects(cell);
        let ids: Vec<i32> = self.mobs.list.iter().filter(here).map(|m| m.id).collect();
        for id in ids {
            let Some(i) = self.mob_index(id) else { continue };
            let Some(mut m) = self.mobs.list.take(i) else { continue };
            let done = act(self, &mut m);
            self.mobs.list.put(i, m);
            if done {
                return true;
            }
        }
        false
    }

    /// A chest on the first tamed donkey, mule or llama in front without one.
    fn dispense_chest_on_mount(&mut self, front: P) -> bool {
        use crate::mobs::mounts::{chested, create_inventory, is_tamed};
        let wanted = |m: &Mob| chested(m.kind) && m.alive() && !m.mount.chest && is_tamed(m);
        self.first_mob_in(&cell_box(front), wanted, |_, m| {
            m.mount.chest = true;
            create_inventory(m);
            true
        })
    }

    /// The first adult armadillo in front brushed.
    fn dispense_brush(&mut self, front: P, brush: &Stack) -> bool {
        use crate::mobs::brainy::armadillo::brush_off;
        self.first_mob_in(&cell_box(front), |m| m.kind == MobKind::Armadillo, |s, m| brush_off(s, m, Some(brush)))
    }

    /// One `item` given to the first sulfur cube in front that takes it.
    fn dispense_to_sulfur_cube(&mut self, front: P, item: &Stack) -> bool {
        let wanted = |m: &Mob| m.kind == MobKind::SulfurCube;
        self.first_mob_in(&cell_box(front), wanted, |s, m| s.sulfur_swallow(m, item))
    }

    /// Sound (`ev`) then oriented smoke (2000).
    fn dispense_sounds(&mut self, p: P, f: Dir, ev: i32) {
        self.level_event(ev, p, 0);
        self.level_event(2000, p, f as i32);
    }

    /// Throwing one item in front of the dispenser:
    /// item on the ground, click 1000 and smoke 2000. Returns the stack minus that item.
    pub(crate) fn dispense_default(&mut self, p: P, f: Dir, stack: Stack) -> Option<Stack> {
        let one = Stack { count: 1, ..stack.clone() };
        self.dispense_spawn_item(p, f, one);
        self.dispense_sounds(p, f, 1000);
        shrink(stack)
    }

    /// The output of an item (precision 6): item on the ground 0.7 block from the centre towards `f`, lowered by 0.125
    /// on the vertical axis and by 0.15625 otherwise; velocity drawn around the direction (0.2 to 0.3)
    /// and upwards (0.2), spread ±0.0172275 × 6 as a triangle. World random: first the
    /// two draws of the default velocity of the item's constructor, replaced afterwards.
    pub(crate) fn dispense_spawn_item(&mut self, p: P, f: Dir, it: Stack) {
        let d = f.step().map(f64::from);
        let mut pos: [f64; 3] = std::array::from_fn(|k| f64::from(p[k]) + 0.5 + 0.7 * d[k]);
        pos[1] -= if f.axis() == 1 { 0.125 } else { 0.15625 };
        let r = &mut self.bs.rng;
        let _ = (r.next_double(), r.next_double());
        let pow = r.next_double() * 0.1 + 0.2;
        let spread = 0.017_227_5 * 6.0;
        let mut tri = |mean: f64| mean + spread * (r.next_double() - r.next_double());
        let v = [tri(d[0] * pow), tri(0.2), tri(d[2] * pow)];
        self.spawn_item(pos, v, it, 0);
    }

    /// One item consumed; the remainder (bucket, bottle) takes its place
    /// if the stack is empty, otherwise goes into the dispenser (empty slot or identical stack),
    /// otherwise it is thrown in front (1000, 2000).
    fn consume_with_remainder(&mut self, p: P, f: Dir, i: usize, stack: Stack, remainder: Stack) -> Option<Stack> {
        let Some(rest) = shrink(stack) else { return Some(remainder) };
        let mut slots = self.slots(p);
        if let Some(s) = slots.get_mut(i) {
            *s = Some(rest.to_nbt(None));
        }
        let max = self.life.items.max_stack(&remainder);
        let mut left = remainder;
        for slot in slots.iter_mut() {
            if left.count <= 0 {
                break;
            }
            let cur = slot.as_ref().and_then(Stack::from_nbt);
            let room = match &cur {
                None => max,
                Some(c) if crate::items::same(c, &left) => max - c.count,
                Some(_) => 0,
            };
            let n = left.count.min(room);
            if n > 0 {
                let mut put = cur.unwrap_or_else(|| Stack { count: 0, ..left.clone() });
                put.count += n;
                left.count -= n;
                *slot = Some(put.to_nbt(None));
            }
        }
        // The dispenser slot keeps the partly used stack (rewritten by the caller).
        self.store_slots(p, &slots);
        if left.count > 0 {
            self.dispense_spawn_item(p, f, left);
            self.dispense_sounds(p, f, 1000);
        }
        Some(rest)
    }

    /// Full bucket emptied in front (then the bucket's mob); refusal: thrown by
    /// the nested default rule, so click and smoke are played twice (26.3).
    fn dispense_filled_bucket(&mut self, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        let front = rel(p, f);
        let done = match stack.id.as_str() {
            "minecraft:water_bucket" => self.bucket_empty_at(front, true, None, None),
            "minecraft:lava_bucket" => self.bucket_empty_at(front, false, None, None),
            "minecraft:powder_snow_bucket" => {
                let ok = self.in_build_height(front[1]) && self.view().is_air(self.get(front));
                if ok {
                    let snow = self.default_state("minecraft:powder_snow");
                    self.set_update(front, snow);
                    self.game_event_block("minecraft:fluid_place", front, None, None);
                    self.block_sound(front, super::placement::POWDER_SNOW_BUCKET_EMPTY_SOUND, 1.0, 1.0);
                }
                ok
            }
            id => {
                let Some(kind) = crate::mobs::sealife::fish::bucket_kind(id) else { return Some(stack) };
                let sound = crate::mobs::brainy::bucket_empty_sound(kind).unwrap_or("minecraft:item.bucket.empty_fish");
                let ok = self.empty_water(front, None, sound, false);
                if ok {
                    // A mob bucket plays its own emptying sound instead of the water's, which gives
                    // off no `fluid_place`: only the mob placed is heard.
                    self.spawn_from_bucket(kind, &stack, front);
                    self.game_event_block("minecraft:entity_place", front, None, None);
                }
                ok
            }
        };
        if !done {
            let rest = self.dispense_default(p, f, stack);
            self.dispense_sounds(p, f, 1000);
            return rest;
        }
        let rest = self.consume_with_remainder(p, f, i, stack, stack_of("minecraft:bucket"));
        self.dispense_sounds(p, f, 1000);
        rest
    }

    /// Empty bucket: filling from the block in front (source, waterlogged block, powder snow,
    /// bubble column), `fluid_pickup` event; otherwise thrown.
    fn dispense_empty_bucket(&mut self, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        let front = rel(p, f);
        let Some(filled) = self.bucket_pickup_at(front) else { return self.dispense_default(p, f, stack) };
        self.game_event_block("minecraft:fluid_pickup", front, None, None);
        let rest = self.consume_with_remainder(p, f, i, stack, stack_of(filled));
        self.dispense_sounds(p, f, 1000);
        rest
    }

    /// Flint and steel: a sulfur cube full of an explosive primed, otherwise fire in the air,
    /// otherwise campfire or candle lit, otherwise primed TNT; one point of wear when it was used.
    fn dispense_flint(&mut self, front: P, f: Dir, stack: Stack) -> (Option<Stack>, bool) {
        // The cube found is enough: it wears the lighter even when the rule forbids explosions.
        let explosive = |m: &Mob| m.kind == MobKind::SulfurCube && m.can_explode();
        let prime = |s: &mut Server, m: &mut Mob| {
            s.sulfur_prime(m, false);
            true
        };
        if self.first_mob_in(&cell_box(front), explosive, prime) {
            return (self.hurt_dispensed(stack, 1), true);
        }
        let s = self.get(front);
        let v = self.view();
        let name = self.state_name(s).to_owned();
        let lightable = v.has(s, PropKey::Lit)
            && !v.get_bool(s, PropKey::Lit)
            && !v.get_bool(s, PropKey::Waterlogged)
            && (name.ends_with("campfire") || name.ends_with("candle") || name.ends_with("candle_cake"));
        let ok = if self.fire_can_be_placed(front, f) {
            let fire = self.fire_state_for(front);
            self.set_update(front, fire);
            self.game_event_block("minecraft:block_place", front, None, None);
            true
        } else if lightable {
            let lit = self.view().set_bool(s, PropKey::Lit, true);
            self.set_update(front, lit);
            self.game_event_block("minecraft:block_change", front, None, None);
            true
        } else if v.kind(s) == Kind::Tnt {
            let primed = self.tnt_prime_block(front, None);
            if primed {
                self.remove_block(front, false);
            }
            primed
        } else {
            // Nothing to light: success with no effect (the game does not put the failure back here).
            true
        };
        if ok { (self.hurt_dispensed(stack, 1), true) } else { (Some(stack), false) }
    }

    /// `n` points of wear without a holder: durability drawn on the world random;
    /// worn down to the end, the item disappears.
    fn hurt_dispensed(&mut self, mut s: Stack, n: i32) -> Option<Stack> {
        if !self.life.items.damageable(&s) {
            return Some(s);
        }
        let n = self.unbreaking_kept(&s, n, false);
        if n <= 0 {
            return Some(s);
        }
        let items = &self.life.items;
        let (max, dmg) = (items.max_damage(&s), items.damage(&s).saturating_add(n));
        if dmg >= max {
            return shrink(s);
        }
        crate::items::set_component(&mut s, "minecraft:damage", Nbt::Int(dmg));
        Some(s)
    }

    /// Shulker box placed in front: facing `f` if the
    /// cell below is empty, otherwise upwards; components copied into the block entity.
    fn dispense_shulker_box(&mut self, front: P, f: Dir, it: &Stack) -> bool {
        let block = self.table().block_id(&it.id);
        if block == u16::MAX || !self.in_build_height(front[1]) {
            return false;
        }
        let cur = self.get(front);
        if !(self.view().is_air(cur) || self.view().replaceable(cur)) || self.view().block(cur) == block {
            return false;
        }
        let face = if self.view().is_air(self.get(super::below(front))) { f } else { Dir::Up };
        let st = self.view().set(self.view().default_state(block), PropKey::Facing, face.name());
        if !self.can_place_at(st, front) || self.placement_obstructed(st, front) {
            return false;
        }
        if !self.set_block(front, st, flag::ALL | 8) {
            return false;
        }
        // A Shulker box has no update tag: its contents and name stay on the server.
        if let Some(comps) = &it.components
            && let Some(be) = self.be_get_mut(front)
        {
            crate::loot::be::apply(be, comps, false);
        }
        let placed = self.get(front);
        if let Some(t) = self.data.states.get(placed as usize).and_then(|i| self.data.sound_types.get(usize::from(i.sound))).cloned() {
            self.block_sound(front, &t.place, (t.volume + 1.0) / 2.0, t.pitch * 0.8);
        }
        self.game_event_block("minecraft:block_place", front, None, Some(placed));
        true
    }

    /// Empty bottle: honey from a full beehive (bees released), otherwise water; otherwise thrown with
    /// the failure click (the rule stays "failed" while throwing, like the game).
    fn dispense_glass_bottle(&mut self, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        let front = rel(p, f);
        let filled = if self.hive_honey(front).is_some_and(|h| h >= 5) {
            self.hive_release_by_dispenser(front);
            Some(stack_of("minecraft:honey_bottle"))
        } else if self.fluid_at(front).kind == 1 {
            Some(water_bottle())
        } else {
            None
        };
        let Some(filled) = filled else {
            let one = Stack { count: 1, ..stack.clone() };
            self.dispense_spawn_item(p, f, one);
            self.dispense_sounds(p, f, 1001);
            return shrink(stack);
        };
        self.game_event_block("minecraft:fluid_pickup", p, None, None);
        let rest = self.consume_with_remainder(p, f, i, stack, filled);
        self.dispense_sounds(p, f, 1000);
        rest
    }

    /// Water bottle on a block that turns into mud: splashes, sound, mud placed; otherwise thrown
    /// (nested default rule: click and smoke doubled, like the full bucket).
    fn dispense_water_potion(&mut self, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        let front = rel(p, f);
        let water = crate::items::component(&stack, "minecraft:potion_contents")
            .and_then(|c| c.get("potion"))
            .and_then(Nbt::as_str)
            == Some("minecraft:water");
        let b = self.view().block(self.get(front));
        if !water || !self.tag_id(crate::tag_bits::TagId::ConvertibleToMud, b) {
            let rest = self.dispense_default(p, f, stack);
            self.dispense_sounds(p, f, 1000);
            return rest;
        }
        for _ in 0..5 {
            let r = &mut self.bs.rng;
            let (dx, dz) = (r.next_double(), r.next_double());
            let at = [f64::from(p[0]) + dx, f64::from(p[1] + 1), f64::from(p[2]) + dz];
            self.particles("minecraft:splash", at, [0.0; 3], 1.0, 1);
        }
        self.block_sound(p, "minecraft:item.bottle.empty", 1.0, 1.0);
        self.game_event_block("minecraft:fluid_place", p, None, None);
        let mud = self.default_state("minecraft:mud");
        self.set_update(front, mud);
        let rest = self.consume_with_remainder(p, f, i, stack, stack_of("minecraft:glass_bottle"));
        self.dispense_sounds(p, f, 1000);
        rest
    }

    /// Shears: full beehive harvested (honeycombs, bees released), otherwise the first entity in
    /// front with a lead to cut or something to shear. True if they were used.
    fn dispense_shears(&mut self, front: P, shears: &Stack) -> bool {
        if self.hive_honey(front).is_some_and(|h| h >= 5) {
            self.block_sound(front, "minecraft:block.beehive.shear", 1.0, 1.0);
            self.hive_drop_honeycomb(front);
            self.hive_release_by_dispenser(front);
            self.game_event_block("minecraft:shear", front, None, None);
            return true;
        }
        let cell = cell_box(front);
        // Each entity in the cell: its leads (its own and those it holds) first.
        // Walk order: mobs, boats, knot, players (the game follows the order of its entity list).
        let shorn = self.first_mob_in(
            &cell,
            |_| true,
            |s, m| {
                if s.shear_off_all(crate::mobs::leash::Holder::Mob(m.id), Some(&mut *m), false) {
                    return true;
                }
                let shorn = m.alive() && s.mob_shear(m, 4, Some(shears));
                if shorn {
                    s.game_event_block("minecraft:shear", front, None, None);
                }
                shorn
            },
        );
        if shorn {
            return true;
        }
        let boats = self.carts.list.iter().flatten().filter(|c| c.kind.is_boat() && !c.removed);
        let boats: Vec<i32> = boats.filter(|c| c.bbox().intersects(&cell)).map(|c| c.id).collect();
        for id in boats {
            let Some((i, mut c)) = self.cart_take(id) else { continue };
            let cut = self.boat_shear_off_all(&mut c, false);
            self.cart_put(i, c);
            if cut {
                return true;
            }
        }
        if let Some(k) = self.knot_at(front)
            && self.shear_off_all(crate::mobs::leash::Holder::Knot(k), None, false)
        {
            return true;
        }
        let players = self.seats_of_players_touching(&cell);
        players
            .into_iter()
            .any(|seat| self.as_player(seat, |s| s.shear_off_all(crate::mobs::leash::Holder::Player, None, false)))
    }

    /// Spawn egg: what it names (a mob or another entity) placed in front, shifted upwards
    /// except when shooting upwards, `entity_place` event at the dispenser. True if it spawned
    /// (otherwise the egg stays: a type that may not spawn here, like a monster in peaceful).
    fn dispense_spawn_egg(&mut self, p: P, f: Dir, egg: &Stack) -> bool {
        let front = rel(p, f);
        let Some(type_name) = self.egg_entity_type(egg) else { return false };
        if !self.entity_type_may_spawn(&type_name) {
            return false;
        }
        let y_off = if f == Dir::Up { 0.0 } else { self.egg_y_offset(&type_name, front, false) };
        let pos = [f64::from(front[0]) + 0.5, f64::from(front[1]) + y_off, f64::from(front[2]) + 0.5];
        // No user behind a dispenser: the operator-only entity data is never loaded.
        if !self.spawn_from_egg(&type_name, pos, egg, false) {
            return false;
        }
        self.game_event_block("minecraft:entity_place", p, None, None);
        true
    }

    /// An item equippable by dispenser put on the first living entity in front that may wear it
    /// and whose slot is empty: a mob, an armor stand or a mannequin, a player (the game follows
    /// the order of its entity list).
    fn dispense_equip(&mut self, front: P, it: &Stack) -> bool {
        let Some(eq) = self.comp_json(it, "minecraft:equippable") else { return false };
        if eq.get("dispensable").and_then(Value::as_bool) == Some(false) {
            return false;
        }
        let Some(slot) = eq["slot"].as_str().and_then(crate::mobs::mob::slot_index) else { return false };
        let cell = cell_box(front);
        self.dispense_equip_mob(&cell, it, slot)
            || self.dispense_equip_decoration(&cell, it, slot, eq.get("allowed_entities"))
            || self.dispense_equip_player(&cell, it, slot, eq.get("allowed_entities"))
    }

    /// The mob keeps what it is given: always dropped at its death, and it never despawns.
    fn dispense_equip_mob(&mut self, cell: &rc_physics::Aabb, it: &Stack, slot: usize) -> bool {
        let wanted = |m: &Mob| {
            m.alive() && m.equipment[slot].is_none() && crate::mobs::equip_choice::dispenser_may_equip(m, slot)
        };
        self.first_mob_in(cell, wanted, |s, m| {
            if !s.item_fits_slot(m, it, slot) {
                return false;
            }
            s.mob_set_item_slot(m, slot, Some(Stack { count: 1, ..it.clone() }));
            m.drop_chance[slot] = 2.0;
            m.persistent = true;
            true
        })
    }

    /// An armor stand (neither a disabled slot, nor a hand without arms, nor an animal's harness)
    /// or a mannequin.
    fn dispense_equip_decoration(
        &mut self,
        cell: &rc_physics::Aabb,
        it: &Stack,
        slot: usize,
        allowed: Option<&Value>,
    ) -> bool {
        let takes = |id: i32, kind: DKind| {
            let name = match kind {
                DKind::Stand => "minecraft:armor_stand",
                DKind::Mannequin => "minecraft:mannequin",
                _ => return false,
            };
            self.deco_nbt(id).is_some_and(|e| {
                let worn = e.get("equipment").and_then(|worn| worn.get(SLOT_NAMES[slot])).and_then(Stack::from_nbt);
                worn.is_none()
                    && crate::nbtio::float(e, "Health").is_none_or(|h| h > 0.0)
                    && !(kind == DKind::Stand && (slot > 5 || crate::decoration::stand::is_disabled(e, slot)))
            }) && allowed.is_none_or(|set| self.entity_set_has(set, name))
        };
        let Some((id, _)) = self.deco_touching(cell, false).into_iter().find(|&(id, kind)| takes(id, kind)) else {
            return false;
        };
        let item = Stack { count: 1, ..it.clone() };
        self.slot_set(Slot::Nbt(E::Other(id), "equipment", Some(SLOT_NAMES[slot])), Some(item))
    }

    /// A living player, spectators aside.
    fn dispense_equip_player(
        &mut self,
        cell: &rc_physics::Aabb,
        it: &Stack,
        slot: usize,
        allowed: Option<&Value>,
    ) -> bool {
        if allowed.is_some_and(|set| !self.entity_set_has(set, "minecraft:player")) {
            return false;
        }
        let players = self.seats_of_players_touching(cell);
        players.into_iter().any(|seat| {
            self.as_player(seat, |s| {
                // Menu 0 slots of the player's equipment.
                let target = match slot {
                    0 => 36 + s.held as usize,
                    1 => 45,
                    2..=5 => 10 - slot,
                    _ => return false,
                };
                if s.slots[target].is_some() {
                    return false;
                }
                s.set_equipment(target, Some(Stack { count: 1, ..it.clone() }), None);
                s.broadcast_menus();
                true
            })
        })
    }
}

fn stack_of(id: &str) -> Stack {
    Stack { id: id.to_owned(), count: 1, components: None }
}

/// Water bottle.
fn water_bottle() -> Stack {
    Stack {
        id: "minecraft:potion".into(),
        count: 1,
        components: Some(Nbt::Compound(vec![(
            "minecraft:potion_contents".into(),
            Nbt::Compound(vec![("potion".into(), Nbt::String("minecraft:water".into()))]),
        )])),
    }
}

/// Unit box of cell `p` (the whole cell).
fn cell_box(p: P) -> rc_physics::Aabb {
    let c = p.map(f64::from);
    rc_physics::Aabb { min: c, max: [c[0] + 1.0, c[1] + 1.0, c[2] + 1.0] }
}

#[cfg(test)]
#[path = "dispense_tests.rs"]
mod tests;
