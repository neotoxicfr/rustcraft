//! What dispensers and droppers do with an item: the behaviours its `dispense_behavior` component
//! lists (an entry of the registry, or a list written in place) are tried one after the other until
//! one succeeds or refuses for good. That one plays its smoke (2000, direction), then its click
//! (1000, 1001 when refused) or its own sound; when none answers, click 1001 then smoke.

use std::sync::Arc;

use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use serde_json::Value;

use super::{Dir, Kind, P, flag, rel};
use crate::commands::cmds_s9b::Slot;
use crate::commands::ents::E;
use crate::decoration::DKind;
use crate::mobs::mob::{Mob, SLOT_NAMES};
use crate::mobs::species::Kind as MobKind;
use crate::player::Stack;
use crate::projectiles::dispense::Shot;
use crate::server::Server;
use crate::sound_word::sound_word;

/// What trying one behaviour gave.
enum Outcome {
    /// Nothing done: the next behaviour is tried.
    Pass,
    /// Refused for good: the stack stays whole and nothing else is tried.
    Refused,
    /// Done, with what is left in the slot.
    Done(Option<Stack>),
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

impl Server {
    /// Dispenses the stack `stack` from slot `i` of the dispenser at `p` facing `f`; returns
    /// the stack left in the slot.
    pub(crate) fn dispense_item(&mut self, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        let list = self.dispense_list(&stack);
        self.dispense_by(list.as_deref(), p, f, i, stack)
    }

    /// The dropper's own behaviours, whatever the item's.
    pub(super) fn drop_from(&mut self, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        let list = self.life.pack.get("dispense_behavior", "dropper");
        self.dispense_by(list.as_deref(), p, f, i, stack)
    }

    /// Behaviours of a stack: `None` without the component (nothing is ever dispensed).
    pub(crate) fn dispense_list(&self, stack: &Stack) -> Option<Arc<Value>> {
        match self.comp_json(stack, "minecraft:dispense_behavior")? {
            Value::String(id) => self.life.pack.get("dispense_behavior", id.trim_start_matches("minecraft:")),
            list => Some(Arc::new(list)),
        }
    }

    fn dispense_by(&mut self, list: Option<&Value>, p: P, f: Dir, i: usize, stack: Stack) -> Option<Stack> {
        for behavior in list.and_then(Value::as_array).into_iter().flatten() {
            let kind = behavior["type"].as_str().unwrap_or_default().trim_start_matches("minecraft:");
            let (rest, done) = match self.dispense_try(kind, behavior, p, f, i, &stack) {
                Outcome::Pass => continue,
                Outcome::Refused => (Some(stack), false),
                Outcome::Done(rest) => (rest, true),
            };
            // Nothing is seen nor heard of an item that goes into a container.
            if kind != "insert_into_container" {
                self.level_event(2000, p, f as i32);
                if done {
                    self.dispense_success_sound(kind, behavior, p, f);
                } else {
                    self.level_event(1001, p, 0);
                }
            }
            return rest;
        }
        self.level_event(1001, p, 0);
        self.level_event(2000, p, f as i32);
        Some(stack)
    }

    /// Click 1000, or the sound of its own a behaviour has.
    fn dispense_success_sound(&mut self, kind: &str, behavior: &Value, p: P, f: Dir) {
        let step = f.step();
        let mouth = [0, 1, 2].map(|a| f64::from(p[a]) + 0.5 + 0.5 * f64::from(step[a]));
        match kind {
            "fill_bottle" => self.play_sound("minecraft:item.bottle.fill", 4, mouth, 1.0, 1.0),
            "ignite" => {
                let pitch = self.bs.rng.next_float() * 0.4 + 0.8;
                self.block_sound(rel(p, f), "minecraft:item.flintandsteel.use", 1.0, pitch);
            }
            "shoot_projectile" => match behavior.get("sound") {
                None => self.play_sound("minecraft:block.dispenser.launch", 4, mouth, 1.0, 1.2),
                Some(s) => {
                    let Some(name) = sound_word(&s["sound"]) else { return };
                    let rng = &mut self.bs.rng;
                    let volume = crate::ench_fx::sample(&s["volume"], rng);
                    let pitch = crate::ench_fx::sample(&s["pitch"], rng);
                    self.play_sound(&name, 4, mouth, volume, pitch);
                }
            },
            _ => self.level_event(1000, p, 0),
        }
    }

    fn dispense_try(&mut self, kind: &str, behavior: &Value, p: P, f: Dir, i: usize, stack: &Stack) -> Outcome {
        let front = rel(p, f);
        // One item used when it worked, otherwise nothing done.
        let used = |ok: bool| if ok { Outcome::Done(shrink(stack.clone())) } else { Outcome::Pass };
        match kind {
            "brush_armadillo" => {
                if !self.dispense_brush(front, stack) {
                    return Outcome::Pass;
                }
                Outcome::Done(self.hurt_dispensed(stack.clone(), 16))
            }
            "charge_respawn_anchor" => {
                let s = self.get(front);
                if self.state_name(s) != "minecraft:respawn_anchor" {
                    return Outcome::Pass;
                }
                let charges = self.view().get_int(s, PropKey::Charges);
                if charges == 4 {
                    return Outcome::Refused;
                }
                // The charge of a respawn anchor without a player.
                let ns = self.view().set_int(s, PropKey::Charges, charges + 1);
                self.set_block(front, ns, flag::ALL);
                self.game_event_block("minecraft:block_change", front, None, Some(ns));
                self.block_sound(front, "minecraft:block.respawn_anchor.charge", 1.0, 1.0);
                used(true)
            }
            "convert_to_mud" => self.dispense_water_potion(p, f, i, stack),
            "drop_item" => {
                self.dispense_spawn_item(p, f, Stack { count: 1, ..stack.clone() });
                used(true)
            }
            "empty_bucket" => self.dispense_filled_bucket(p, f, i, stack),
            "equip" => used(self.dispense_equip(front, stack)),
            "equip_chest" => used(stack.id == "minecraft:chest" && self.dispense_chest_on_mount(front)),
            "equip_sulfur_cube" => {
                let swallowable = self.item_tag(&stack.id, "minecraft:sulfur_cube_swallowable");
                used(swallowable && self.dispense_to_sulfur_cube(front, stack))
            }
            "fill_bottle" => self.dispense_glass_bottle(p, f, i, stack),
            // From the block in front (source, waterlogged block, powder snow, bubble column).
            "fill_bucket" => {
                let Some(filled) = self.bucket_pickup_at(front) else { return Outcome::Pass };
                self.game_event_block("minecraft:fluid_pickup", front, None, None);
                self.consume_with_remainder(p, f, i, stack, stack_of(filled))
            }
            "grow_plant" => {
                let grown = self.grow_with_bone_meal(front) || self.grow_water_plant(front, None);
                if grown {
                    self.level_event(1505, front, 15);
                }
                used(grown)
            }
            "ignite" => {
                if !self.dispense_flint(front, f) {
                    return Outcome::Pass;
                }
                Outcome::Done(self.hurt_dispensed(stack.clone(), 1))
            }
            "insert_into_container" => match self.dispense_into_container(front, f, stack) {
                None => Outcome::Pass,
                Some(false) => Outcome::Refused,
                Some(true) => used(true),
            },
            "place_armor_stand" => {
                // The facing the game draws for every spawned entity, replaced by the face's.
                let _ = self.bs.rng.next_float();
                let at = [f64::from(front[0]) + 0.5, f64::from(front[1]), f64::from(front[2]) + 0.5];
                let stood = self.stand_spawn(at, face_yaw(f), stack);
                self.world_sound("minecraft:entity.armor_stand.place", 4, stood, 0.75, 0.8);
                used(true)
            }
            "place_boat" => used(self.dispense_boat(p, f, stack)),
            "place_minecart" => used(self.dispense_minecart(p, f, stack)),
            "place_block" => used(self.dispense_block(front, f, stack)),
            "shear" => {
                if !self.dispense_shears(front, stack) {
                    return Outcome::Pass;
                }
                Outcome::Done(self.hurt_dispensed(stack.clone(), 1))
            }
            "shoot_projectile" => used(self.dispense_projectile(p, f.step(), stack, &Shot::read(behavior))),
            "spawn_golem_from_carved_pumpkin" => {
                let ok = self.view().is_air(self.get(front)) && self.can_spawn_golem(front);
                if ok {
                    let st = self.default_state("minecraft:carved_pumpkin");
                    self.set_update(front, st);
                    self.game_event_block("minecraft:block_place", front, None, None);
                }
                used(ok)
            }
            "spawn_mob" => used(self.dispense_spawn_egg(p, f, stack)),
            "spawn_tnt" => {
                let ok = self.rule("minecraft:tnt_explodes", true);
                if ok {
                    self.tnt_prime(front);
                    let at = [f64::from(front[0]) + 0.5, f64::from(front[1]), f64::from(front[2]) + 0.5];
                    self.world_sound("minecraft:entity.tnt.primed", 4, at, 1.0, 1.0);
                    self.game_event_block("minecraft:entity_place", front, None, None);
                }
                used(ok)
            }
            "spawn_wither_from_wither_skeleton_skull" => {
                let ok = self.view().is_air(self.get(front)) && self.wither_can_spawn_mob(front);
                if ok {
                    self.wither_dispense_skull(front, f.step());
                }
                used(ok)
            }
            "transform_block" => {
                let id = behavior["transformer"].as_str().unwrap_or_default().trim_start_matches("minecraft:");
                let rest = self
                    .life
                    .pack
                    .get("block_transformer", id)
                    .and_then(|t| self.transform_block(None, stack, &t, front, f.opposite()));
                rest.map_or(Outcome::Pass, Outcome::Done)
            }
            _ => Outcome::Pass,
        }
    }

    /// One item poured into the container in front, a block or else a container vehicle in that
    /// cell (chest or hopper minecart, chest boat; the same search as a hopper's): `None` without a
    /// container, false if it refuses the item.
    fn dispense_into_container(&mut self, front: P, f: Dir, stack: &Stack) -> Option<bool> {
        let one = Stack { count: 1, ..stack.clone() }.to_nbt(None);
        if let Some(taken) = self.composter_put(front, &one, f.opposite()) {
            return Some(taken);
        }
        let Some(dest) = self.container_at(front) else {
            return self.cart_container_at(front).map(|cart| self.pour_one_into_cart(cart, stack));
        };
        self.unseal_all(&dest); // S8: sealed loot drawn
        let was_empty = self.hopper_is_empty(front);
        let ok = self.insert_one(&dest, &one, Some(f.opposite()));
        if ok && was_empty {
            self.hopper_filled(front, None);
        }
        Some(ok)
    }

    /// The boat or raft the stack's entity data names, just outside the dispenser's face: on the
    /// water in front, or one block lower over air with water under it; facing away from the
    /// dispenser. False anywhere else.
    fn dispense_boat(&mut self, p: P, f: Dir, stack: &Stack) -> bool {
        let named = self.egg_entity_type(stack);
        let Some(kind) = named.and_then(|id| crate::boat::placement::boat_kind_of_item(&id)) else { return false };
        let front = rel(p, f);
        let below_front = [front[0], front[1] - 1, front[2]];
        let y_offset = if self.fluid_at(front).kind == 1 {
            1.0
        } else if self.view().is_air(self.get(front)) && self.fluid_at(below_front).kind == 1 {
            0.0
        } else {
            return false;
        };
        let step = f.step().map(f64::from);
        let outside = 0.5625 + crate::boat::WIDTH / 2.0;
        let center = p.map(|v| f64::from(v) + 0.5);
        let pos = [
            center[0] + step[0] * outside,
            center[1] + step[1] * f64::from(1.125f32) + y_offset,
            center[2] + step[2] * outside,
        ];
        self.place_vehicle_from_dispenser(kind, pos, Some(face_yaw(f)), stack);
        true
    }

    /// The minecart the stack's entity data names, on the rail in front or on the one a block
    /// lower over air. False anywhere else.
    fn dispense_minecart(&mut self, p: P, f: Dir, stack: &Stack) -> bool {
        let Some(kind) = self.egg_entity_type(stack).and_then(|id| Self::cart_kind_of_item(&id)) else { return false };
        let (front, rails) = (rel(p, f), crate::tag_bits::TagId::Rails);
        let below_front = super::below(front);
        let slope = |q: P| self.rail_shape_at(q).is_some_and(|shape| shape.is_slope());
        let y_offset = if self.btag_id(front, rails) {
            if slope(front) { 0.6 } else { 0.1 }
        } else if self.view().is_air(self.get(front)) && self.btag_id(below_front, rails) {
            if f != Dir::Down && slope(below_front) { -0.4 } else { -0.9 }
        } else {
            return false;
        };
        let step = f.step().map(f64::from);
        let pos = [
            f64::from(p[0]) + 0.5 + step[0] * 1.125,
            f64::from(p[1]) + step[1] + y_offset,
            f64::from(p[2]) + 0.5 + step[2] * 1.125,
        ];
        self.place_vehicle_from_dispenser(kind, pos, None, stack);
        true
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

    /// A chest on the first tamed donkey, mule or llama in front without one, with the sound its
    /// species makes when a player does it, at the cell.
    fn dispense_chest_on_mount(&mut self, front: P) -> bool {
        use crate::mobs::mounts::{chested, create_inventory, is_tamed};
        let wanted = |m: &Mob| chested(m.kind) && m.alive() && !m.mount.chest && is_tamed(m);
        self.first_mob_in(&cell_box(front), wanted, |s, m| {
            m.mount.chest = true;
            create_inventory(m);
            let sound = match m.kind {
                MobKind::Donkey => "minecraft:entity.donkey.chest",
                MobKind::Mule => "minecraft:entity.mule.chest",
                _ => "minecraft:entity.llama.chest",
            };
            let r = &mut s.bs.rng;
            let pitch = (r.next_float() - r.next_float()) * 0.2 + 1.0;
            s.block_sound(front, sound, 1.0, pitch);
            true
        })
    }

    /// The first adult armadillo alive in front brushed.
    fn dispense_brush(&mut self, front: P, brush: &Stack) -> bool {
        use crate::mobs::brainy::armadillo::brush_off;
        let wanted = |m: &Mob| m.kind == MobKind::Armadillo && m.alive();
        self.first_mob_in(&cell_box(front), wanted, |s, m| brush_off(s, m, Some(brush)))
    }

    /// One `item` given to the first sulfur cube in front that takes it.
    fn dispense_to_sulfur_cube(&mut self, front: P, item: &Stack) -> bool {
        let wanted = |m: &Mob| m.kind == MobKind::SulfurCube;
        self.first_mob_in(&cell_box(front), wanted, |s, m| s.sulfur_swallow(m, item))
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
    /// otherwise it is thrown in front, with its own click then smoke before the behaviour's.
    fn consume_with_remainder(&mut self, p: P, f: Dir, i: usize, stack: &Stack, remainder: Stack) -> Outcome {
        let Some(rest) = shrink(stack.clone()) else { return Outcome::Done(Some(remainder)) };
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
            self.level_event(1000, p, 0);
            self.level_event(2000, p, f as i32);
        }
        Outcome::Done(Some(rest))
    }

    /// Full bucket emptied in front (then the bucket's mob).
    fn dispense_filled_bucket(&mut self, p: P, f: Dir, i: usize, stack: &Stack) -> Outcome {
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
                let Some(kind) = crate::mobs::sealife::fish::bucket_kind(id) else { return Outcome::Pass };
                let sound = crate::mobs::brainy::bucket_empty_sound(kind).unwrap_or("minecraft:item.bucket.empty_fish");
                let ok = self.empty_water(front, None, sound, false);
                if ok {
                    // A mob bucket plays its own emptying sound instead of the water's, which gives
                    // off no `fluid_place`: only the mob placed is heard.
                    self.spawn_from_bucket(kind, stack, front);
                    self.game_event_block("minecraft:entity_place", front, None, None);
                }
                ok
            }
        };
        if !done {
            return Outcome::Pass;
        }
        self.consume_with_remainder(p, f, i, stack, stack_of("minecraft:bucket"))
    }

    /// Lights what is in front: a sulfur cube full of an explosive (the first one only), otherwise
    /// fire in the air, otherwise a campfire or a candle, otherwise TNT. False if nothing took.
    fn dispense_flint(&mut self, front: P, f: Dir) -> bool {
        let explosive = |m: &&Mob| {
            !m.removed && m.kind == MobKind::SulfurCube && m.can_explode() && m.bbox().intersects(&cell_box(front))
        };
        let first = self.mobs.list.iter().find(explosive).map(|m| m.id);
        if self.first_mob_in(&cell_box(front), |m| Some(m.id) == first, |s, m| s.sulfur_prime(m, false)) {
            return true;
        }
        let s = self.get(front);
        let v = self.view();
        let name = self.state_name(s).to_owned();
        let lightable = v.has(s, PropKey::Lit)
            && !v.get_bool(s, PropKey::Lit)
            && !v.get_bool(s, PropKey::Waterlogged)
            && (name.ends_with("campfire") || name.ends_with("candle") || name.ends_with("candle_cake"));
        if self.fire_can_be_placed(front, f) {
            let fire = self.fire_state_for(front);
            self.set_update(front, fire);
            self.game_event_block("minecraft:block_place", front, None, None);
            true
        } else if lightable {
            let lit = self.view().set_bool(s, PropKey::Lit, true);
            self.set_update(front, lit);
            self.game_event_block("minecraft:block_change", front, None, None);
            true
        } else if v.kind(s) == Kind::Tnt && self.tnt_prime_block(front, None) {
            self.remove_block(front, false);
            true
        } else {
            false
        }
    }

    /// `n` points of wear without a holder: durability drawn on the world random;
    /// worn down to the end, the item disappears.
    pub(super) fn hurt_dispensed(&mut self, s: Stack, n: i32) -> Option<Stack> {
        match self.wear_stack(&s, n) {
            Some((left, _)) => left,
            None => Some(s),
        }
    }

    /// Empty bottle: honey from a full beehive (bees released), otherwise water.
    fn dispense_glass_bottle(&mut self, p: P, f: Dir, i: usize, stack: &Stack) -> Outcome {
        let front = rel(p, f);
        let filled = if self.hive_honey(front).is_some_and(|h| h >= 5) {
            self.hive_release_by_dispenser(front);
            stack_of("minecraft:honey_bottle")
        } else if self.fluid_at(front).kind == 1 {
            water_bottle()
        } else {
            return Outcome::Pass;
        };
        self.game_event_block("minecraft:fluid_pickup", p, None, None);
        self.consume_with_remainder(p, f, i, stack, filled)
    }

    /// Water bottle on a block that turns into mud: splashes, sound, mud placed.
    fn dispense_water_potion(&mut self, p: P, f: Dir, i: usize, stack: &Stack) -> Outcome {
        let front = rel(p, f);
        let water = self.comp_json(stack, "minecraft:potion_contents").is_some_and(|c| {
            c.as_str().or_else(|| c["potion"].as_str()).is_some_and(|id| crate::resource_id::id_eq(id, "minecraft:water"))
        });
        let b = self.view().block(self.get(front));
        if !water || !self.tag_id(crate::tag_bits::TagId::ConvertibleToMud, b) {
            return Outcome::Pass;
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
        self.consume_with_remainder(p, f, i, stack, stack_of("minecraft:glass_bottle"))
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
                let target = crate::player::equipment_slot(s.held, slot);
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
