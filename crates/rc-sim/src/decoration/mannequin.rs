//! L10-COMBAT: damage dealt to a mannequin, the living entity the game makes of it (the player's
//! hits, explosions, the sweep, the world around it: fire, lava, cactus, falls, drowning, walls…,
//! see `living_tick` and `living_blocks`): refused while invulnerable or dead, or within its hurt
//! cooldown when it is not
//! more than the last hit; then the armor and toughness of its attributes (modified by the
//! weapon of a direct attacker), the resistance effect, the protection of its enchanted gear,
//! its absorption, its health; the hurt event, its velocity sent back, the default knockback
//! (none for the types without knockback), the generic hurt sound; at zero health the death
//! sound, its death (game event, death event, dying pose; its loot table is empty) and its
//! removal 20 ticks later. Also the knockback and the effects' countdown of the living decorations
//! (stands, mannequins).

use rc_client::{EntityEvent, Event};
use rc_physics::Aabb;
use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;

use super::{DKind, flag, set_dbl};
use crate::commands::ents::E;
use crate::ench_fx::Side;
use crate::minecart::Cart;
use crate::mobs::mob::{Ent, SLOT_NAMES};
use crate::mobs::recent::vibration::Src;
use crate::nbtio;
use crate::player::Stack;
use crate::progress::pred::Who;
use crate::server::Server;

const TYPE: &str = "minecraft:mannequin";

/// A living mannequin as what it touches meets it.
pub(crate) struct MannequinBody {
    /// Its registry index.
    index: usize,
    pub id: i32,
    width: f64,
    pub pos: [f64; 3],
    pub bbox: Aabb,
    uuid: u128,
}

/// Float field of a compound (`d` when absent or of another kind).
fn float(e: &Nbt, k: &str, d: f32) -> f32 {
    match e.get(k) {
        Some(Nbt::Float(v)) => *v,
        _ => d,
    }
}

/// Fire ticks of saved entity `e` (`Fire`, saved as a short; 0 when absent).
pub(super) fn fire_ticks(e: &Nbt) -> i32 {
    nbtio::int(e, "Fire").map_or(0, |f| i32::from(f as i16))
}

/// Shown burning by the clients: a fire counter above 0, or the visual fire.
pub(super) fn shown_burning(e: &Nbt, fire: i32) -> bool {
    fire > 0 || flag(e, "HasVisualFire")
}

/// Health of a living decoration (20 when absent).
pub(super) fn health(e: &Nbt) -> f32 {
    float(e, "Health", 20.0)
}

/// An effect among the saved active effects.
fn has_effect(e: &Nbt, id: &str) -> bool {
    nbtio::list(e.get("active_effects")).iter().any(|x| x.get("id").and_then(Nbt::as_str) == Some(id))
}

/// One tick off a saved effect and off those it hides, written in place (every tick of a
/// decoration under an effect): `Inst::tick_down` on its saved form.
fn saved_effect_tick_down(x: &mut Nbt) {
    let Nbt::Compound(fields) = x else { return };
    for (key, value) in fields {
        match (key.as_str(), value) {
            ("duration", Nbt::Int(d)) if *d > 0 => *d -= 1,
            ("hidden_effect", hidden) => saved_effect_tick_down(hidden),
            _ => {}
        }
    }
}

/// Amplifier of the resistance effect among the saved effects, if any (saved as an unsigned byte).
fn resistance(e: &Nbt) -> Option<i32> {
    nbtio::list(e.get("active_effects"))
        .iter()
        .find(|x| x.get("id").and_then(Nbt::as_str) == Some("minecraft:resistance"))
        .map(|x| nbtio::int(x, "amplifier").map_or(0, |a| a as i32 & 0xFF))
}

/// Slot index of the head piece (`SLOT_NAMES`).
const HEAD_SLOT: usize = 5;

/// The piece worn in slot `k` (`SLOT_NAMES`) of a living decoration's compound.
fn gear_stack(e: &Nbt, k: usize) -> Option<Stack> {
    e.get("equipment").and_then(|q| q.get(SLOT_NAMES[k])).and_then(Stack::from_nbt)
}

impl Server {
    /// Whether living decoration `id` is still alive: in the world with health left (a mannequin
    /// plays its death before it goes; an area effect on living things passes over it).
    pub(crate) fn living_deco_alive(&self, id: i32) -> bool {
        self.deco_nbt(id).is_some_and(|e| float(e, "Health", 20.0) > 0.0)
    }

    /// Mannequin `i` of the registry, unless it is dying.
    fn mannequin_body(&self, i: usize) -> Option<MannequinBody> {
        let e = self.live_nbt(i).filter(|e| health(e) > 0.0)?;
        Some(MannequinBody {
            index: i,
            id: self.deco.live[i].id,
            width: self.living_size(e, false).0,
            pos: nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default(),
            bbox: self.deco_box_of(DKind::Mannequin, e),
            uuid: nbtio::uuid(e.get("UUID")).unwrap_or(0),
        })
    }

    /// The mannequins touching `zone` that can be pushed, the immovable ones included (the armor
    /// stands never are).
    pub(crate) fn pushable_mannequins(&self, zone: Aabb) -> impl Iterator<Item = MannequinBody> + '_ {
        let live = self.deco.live.iter().enumerate();
        live.filter(|(_, l)| l.kind == DKind::Mannequin && !l.removed)
            .filter_map(|(i, _)| self.mannequin_body(i))
            .filter(move |m| {
                m.bbox.intersects(&zone) && self.live_nbt(m.index).is_some_and(|e| self.mannequin_pushable(e))
            })
    }

    /// The mannequins vehicle `c` (out of its list) touches in `area` and may push or take, those of
    /// the same stack aside.
    pub(crate) fn mannequins_met(&self, c: &Cart, area: &Aabb) -> Vec<MannequinBody> {
        if self.deco.mannequins == 0 {
            return Vec::new();
        }
        let root = self.root_of_entity(c.id);
        self.pushable_mannequins(*area)
            .filter(|m| self.teams_allow_push(Some(c.uuid), Some(m.uuid)) && self.root_of_entity(m.id) != root)
            .collect()
    }

    /// Vehicle `c` meets the mannequins its push box `area` touches. When it takes who it touches
    /// (`boards`), one that rides nothing gets on while there is a seat, if it is narrower than the
    /// boat; just off a vehicle, it is let be. The others are pushed by the general rule between two
    /// entities: each recoils unless it carries something, the vehicle too when it is empty. A boat does
    /// not push the one whose feet are above its bottom.
    pub(crate) fn vehicle_meets_mannequins(&mut self, c: &mut Cart, area: &Aabb, boards: bool) {
        for m in self.mannequins_met(c, area) {
            if boards && !self.rides.carried(m.id) && self.has_seat_for_mannequin(c, &m) {
                self.other_boards_cart(c, m.id);
            } else {
                self.vehicle_pushes_mannequin(c, &m);
            }
        }
    }

    fn has_seat_for_mannequin(&self, c: &Cart, m: &MannequinBody) -> bool {
        match c.kind {
            crate::minecart::CKind::Boat(t) => {
                c.passengers.len() + c.foreign.len() < t.max_passengers() && m.width < c.width()
            }
            _ => !c.is_vehicle(),
        }
    }

    pub(crate) fn vehicle_pushes_mannequin(&mut self, c: &mut Cart, m: &MannequinBody) {
        if c.kind.is_boat() && m.pos[1] > c.pos[1] {
            return;
        }
        let Some((xa, za)) = Self::entity_push_amount(c.pos, m.pos) else { return };
        if self.rides.riders(m.id).is_empty() {
            self.deco_push_at(m.index, [xa, 0.0, za]);
        }
        crate::boat::physics::boat_moves_aside(c, m.pos);
    }

    /// Damage `amount` of type `ty` dealt to mannequin `id` (author `by`, source position `src`:
    /// it is pushed away from there); true if the hit landed.
    pub(crate) fn mannequin_hurt(&mut self, id: i32, ty: &str, amount: f32, by: Option<Ent>, src: Option<[f64; 3]>) -> bool {
        let Some(i) = self.deco.live.iter().position(|l| l.id == id && !l.removed && l.kind == DKind::Mannequin) else {
            return false;
        };
        let Some(e) = self.live_nbt(i).cloned() else { return false };
        let bypass = self.dmg_tag(ty, "minecraft:bypasses_invulnerability");
        if (super::invulnerable(&e) && !bypass && !(by == Some(Ent::Player) && self.game_mode == 1))
            || float(&e, "Health", 20.0) <= 0.0
        {
            return false;
        }
        if self.dmg_tag(ty, "minecraft:is_fire") && has_effect(&e, "minecraft:fire_resistance") {
            return false;
        }
        let mut damage = amount.max(0.0);
        // A worn head piece softens what falls on it (anvil, stalactite), like for any living entity.
        if self.dmg_tag(ty, "minecraft:damages_helmet") && gear_stack(&e, HEAD_SLOT).is_some() {
            damage *= 0.75;
        }
        if !damage.is_finite() {
            damage = f32::MAX;
        }
        let bypass_cd = self.dmg_tag(ty, "minecraft:bypasses_cooldown");
        let l = &self.deco.live[i];
        let (cooldown, last) = (l.hurt_cooldown, l.last_hurt);
        let full = if cooldown > 10 && !bypass_cd {
            if damage <= last {
                return false;
            }
            self.mannequin_actually_hurt(i, &e, ty, damage - last, by);
            self.deco.live[i].last_hurt = damage;
            false
        } else {
            let l = &mut self.deco.live[i];
            l.last_hurt = damage;
            l.hurt_cooldown = 20;
            self.mannequin_actually_hurt(i, &e, ty, damage, by);
            self.deco_edit(id, |n| nbtio::set(n, "HurtTime", Nbt::Short(10)));
            true
        };
        let pos = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        if full {
            if let Some(e) = self.damage_told(id, ty, self.id_of(by), src) {
                let _ = self.send(Event::Entity(EntityEvent::Damage(e)));
            }
            if !self.dmg_tag(ty, "minecraft:no_impact") {
                self.deco.live[i].track.sync_velocity = true;
            }
            if !self.dmg_tag(ty, "minecraft:no_knockback") {
                let (xd, zd) = crate::mobs::combat::hurt_knockback_dir(None, src, pos);
                self.deco_knockback(id, 0.4, xd, zd);
            }
        }
        let deadly = self.deco_nbt(id).is_some_and(|n| float(n, "Health", 20.0) <= 0.0);
        if deadly && self.mannequin_death_protection(id, ty) {
            // Saved by what it held: neither its death nor the sound of a hurt.
        } else if deadly {
            if full {
                self.deco_sound(&e, "minecraft:entity.generic.death", 6, 1.0, self.living_pitch());
            }
            // The kill credited to the player who dealt it, before the death's own effects.
            if by == Some(Ent::Player) {
                let uuid = nbtio::uuid(e.get("UUID")).unwrap_or(0);
                self.s9_living_killed(TYPE, uuid, Who::E(E::Other(id)), pos, &|s| s.ent_display(E::Other(id)), ty, by);
            }
            // Emitted by the mannequin itself (never a player behind it: no shrieker answers).
            self.game_event_src("minecraft:entity_die", pos, Some(Src::Other), None);
            // A sculk catalyst nearby blooms (a mannequin has no experience to give).
            self.catalyst_takes_death(pos, true, |_| 0);
            let _ = self.send(Event::Entity(EntityEvent::Event { id, event: 3 }));
            self.deco_data(id, vec![(6, Meta::Pose(7))]);
        } else if full {
            self.deco_sound(&e, "minecraft:entity.generic.hurt", 6, 1.0, self.living_pitch());
        }
        // Any hurt whose source is the player, once past the cooldown.
        if by == Some(Ent::Player) {
            self.s9_player_hurt_living(Who::E(E::Other(id)), ty, amount.max(0.0), damage, false);
        }
        true
    }

    /// Player hit on the living decoration `id` (an armor stand, `stand`, or a mannequin), the
    /// game's player attack on a living entity: the attack's charge, the sprint knockback, the mace's bonus, the critical
    /// hit, the hurt; once it lands, the extra knockback, the sweep, the hit sounds and animations,
    /// the mace's smash, the after-hit effects of its gear and of the weapon, the weapon's wear, the
    /// statistics and damage particles, the exhaustion. Otherwise the no-damage sound. A stand where
    /// the player may not build is not even aimed at; its health never moves under a player's hit.
    pub(super) fn living_decoration_attacked(&mut self, id: i32, stand: bool) {
        let Some(e) = self.deco_nbt(id).cloned() else { return };
        let pos = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        if stand && !self.may_interact(crate::mobs::mth::block_of(pos)) {
            return;
        }
        let Some(mut swing) = self.player_swing_start(Side::Other(E::Other(id), pos)) else { return };
        if swing.smash {
            let victim = Who::E(E::Other(id));
            let ctx = self.damage_ctx(&swing.ty, victim, pos, Some(Who::E(E::Player)), true);
            swing.base += self.mace_bonus(swing.weapon.as_ref(), swing.fall, true, &ctx, &mut crate::mobs::jrand::JRand::new(0));
        }
        self.player_swing_aim(&mut swing);
        let landed = if stand {
            self.stand_hurt(id, &e, &swing.ty, Some(Ent::Player))
        } else {
            self.mannequin_hurt(id, &swing.ty, swing.total(), Some(Ent::Player), Some(self.pos))
        };
        if !landed {
            self.world_sound("minecraft:entity.player.attack.nodamage", 7, self.pos, 1.0, 1.0);
            return;
        }
        let knockback = self.player_swing_knockback(&swing, Side::Other(E::Other(id), pos));
        if knockback > 0.0 {
            use crate::mobs::mth::{DEG, cos, sin};
            let (s, c) = (sin(self.yaw * DEG), cos(self.yaw * DEG));
            self.deco_knockback(id, f64::from(knockback), f64::from(s), f64::from(-c));
            self.player_gave_knockback();
        }
        let bbox = self.deco_box(&e).unwrap_or(Aabb { min: pos, max: pos });
        self.player_swing_feedback(&swing, id, &bbox);
        // The player's last victim is no longer the mob it hit before: its wolves leave that one.
        self.set_last_hurt_mob(Some(Ent::Player), None);
        if swing.smash {
            let st = crate::mace::Struck {
                ent: Ent::Mob(id),
                uuid: nbtio::uuid(e.get("UUID")).unwrap_or(0),
                pos,
                bbox,
                on_ground: flag(&e, "OnGround"),
                on_pos: self.on_pos(pos, None, 1.0e-5),
            };
            self.player_smash(&st);
        }
        self.player_weapon_post_attack(E::Other(id), pos, &swing.ty, swing.weapon.as_ref());
        let dealt = if stand { 0.0 } else { health(&e) - self.deco_nbt(id).map_or(0.0, health) };
        self.player_swing_end(&swing, dealt, pos, bbox.max[1] - bbox.min[1]);
    }

    /// The equipment of armor stand or mannequin `id`, by slot index (`SLOT_NAMES`); `None` for
    /// anything else.
    pub(crate) fn living_decoration_gear(&self, id: i32) -> Option<Vec<(usize, Stack)>> {
        let l = self.deco.live.iter().find(|l| l.id == id && !l.removed)?;
        if !matches!(l.kind, DKind::Stand | DKind::Mannequin) {
            return None;
        }
        let e = self.deco_nbt(id)?;
        Some((0..SLOT_NAMES.len()).filter_map(|k| Some((k, gear_stack(e, k)?))).collect())
    }

    /// Wear of `n` points of the piece in slot `k` of armor stand or mannequin `id` (Unbreaking,
    /// break event of the slot), its new state sent to the clients.
    pub(crate) fn living_decoration_hurt_slot(&mut self, id: i32, k: usize, n: i32) {
        let Some(s) = self.deco_nbt(id).and_then(|e| gear_stack(e, k)) else { return };
        let Some((worn, broken)) = self.wear_stack(&s, n) else { return };
        if broken {
            let event = crate::mobs::gear::BREAK_EVENTS[k];
            let _ = self.send(Event::Entity(EntityEvent::Event { id, event }));
        }
        self.living_decoration_set_gear(id, k, worn.as_ref());
    }

    /// Writes slot `k` of armor stand or mannequin `id`, without the reaction to an equipment
    /// change (a piece worn or used up), and sends it to the clients.
    fn living_decoration_set_gear(&mut self, id: i32, k: usize, new: Option<&Stack>) {
        let saved = new.map(|w| w.to_nbt(None));
        self.deco_edit(id, |e| {
            let mut gear = e.get("equipment").cloned().unwrap_or(Nbt::Compound(Vec::new()));
            match saved {
                Some(v) => nbtio::set(&mut gear, SLOT_NAMES[k], v),
                None => nbtio::remove(&mut gear, SLOT_NAMES[k]),
            }
            if matches!(&gear, Nbt::Compound(f) if f.is_empty()) {
                nbtio::remove(e, "equipment");
            } else {
                nbtio::set(e, "equipment", gear);
            }
        });
        let slots = vec![(k as u8, self.net(new))];
        let _ = self.send(Event::Entity(EntityEvent::Equipment { id, slots }));
    }

    /// Protection against death of mannequin `id`, like any living entity's: unless the damage
    /// bypasses invulnerability, the first hand (main then off) holding a protective item (a totem)
    /// loses one; health 1, the item's effects, event 35. True if it is saved.
    fn mannequin_death_protection(&mut self, id: i32, ty: &str) -> bool {
        if self.dmg_tag(ty, "minecraft:bypasses_invulnerability") {
            return false;
        }
        for k in [0, 1] {
            let Some(mut s) = self.deco_nbt(id).and_then(|e| gear_stack(e, k)) else { continue };
            let Some(protection) = self.comp_json(&s, "minecraft:death_protection") else { continue };
            s.count -= 1;
            self.living_decoration_set_gear(id, k, Some(&s).filter(|s| s.count > 0));
            self.deco_edit(id, |n| nbtio::set(n, "Health", Nbt::Float(1.0)));
            self.deco_data(id, vec![(9, Meta::Float(1.0))]);
            self.mannequin_consume_effects(id, protection["death_effects"].as_array().map_or(&[][..], Vec::as_slice));
            let _ = self.send(Event::Entity(EntityEvent::Event { id, event: 35 }));
            return true;
        }
        false
    }

    /// Consumption effects applied to mannequin `id`: those that give or remove effects (it has no
    /// teleport of its own here; none of the game's protective items carries one).
    fn mannequin_consume_effects(&mut self, id: i32, list: &[serde_json::Value]) {
        for effect in list {
            match effect["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
                "clear_all_effects" => {
                    self.take_effect(E::Other(id), None);
                }
                "remove_effects" => {
                    let one = effect["effects"].as_str();
                    let several = effect["effects"].as_array().into_iter().flatten().filter_map(|x| x.as_str());
                    for gone in one.into_iter().chain(several) {
                        self.take_effect(E::Other(id), Some(gone));
                    }
                }
                "apply_effects" => {
                    let chance = effect["probability"].as_f64().unwrap_or(1.0) as f32;
                    if crate::mobs::jrand::JRand::new(crate::vitals::sound_seed()).next_float() >= chance {
                        continue;
                    }
                    for given in effect["effects"].as_array().into_iter().flatten() {
                        if let Some(given) = crate::effects::Inst::from_json(given) {
                            self.give_effect(E::Other(id), given, None);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Lightning on mannequin `id`, the default reaction of a living entity in the game: one more
    /// fire tick (8 s of fire, times its burning time, when that brings the counter to 0; the
    /// ignition also thaws it), then 5 points of lightning damage. A dead one is not struck.
    pub(crate) fn mannequin_struck_by_lightning(&mut self, id: i32) {
        let Some(i) = self.deco.live.iter().position(|l| l.id == id && !l.removed) else { return };
        if !self.deco_alive_at(i) {
            return;
        }
        let fire = self.deco_fire_at(i) + 1;
        self.deco_set_fire_at(i, fire);
        if fire == 0 {
            self.deco_ignite_at(i, 160);
        }
        self.mannequin_hurt(id, "minecraft:lightning_bolt", 5.0, None, None);
    }

    /// The living entity's checks of the mannequin's tick, after its fire: its eyes inside a
    /// suffocating block hurt it (`in_wall`, 1); its eyes in water outside a bubble column use up
    /// its air, and at −20 it drowns (event 67, air back to 0, `drown` 2); out of water its air
    /// comes back 4 at a time up to 300.
    pub(super) fn mannequin_wall_and_breath(&mut self, i: usize, eyes_in_water: bool) {
        let id = self.deco.live[i].id;
        let Some(e) = self.live_nbt(i) else { return };
        if health(e) <= 0.0 {
            return;
        }
        let pos = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        let (w, _, eye) = self.living_size(e, false);
        let eye_at = [pos[0], pos[1] + eye, pos[2]];
        if self.in_wall(eye_at, w as f32) {
            self.mannequin_hurt(id, "minecraft:in_wall", 1.0, None, None);
        }
        let Some(e) = self.live_nbt(i) else { return };
        let air = nbtio::int(e, "Air").map_or(300, |a| i32::from(a as i16));
        let (water_breathing, conduit) = (has_effect(e, "minecraft:water_breathing"), has_effect(e, "minecraft:conduit_power"));
        let nautilus = has_effect(e, "minecraft:breath_of_the_nautilus");
        let mut next = air;
        let mut drowns = false;
        if eyes_in_water && !self.is_bubble_column(crate::mobs::mth::block_of(eye_at)) {
            if !(water_breathing || conduit || nautilus) {
                next = air - 1;
                if next <= -20 {
                    next = 0;
                    drowns = true;
                }
            } else if air < 300 && (!nautilus || water_breathing || conduit) {
                next = (air + 4).min(300);
            }
        } else if air < 300 {
            next = (air + 4).min(300);
        }
        if next != air {
            self.deco_edit_at(i, |n| nbtio::set(n, "Air", Nbt::Short(next as i16)));
            self.deco_data(id, vec![(1, Meta::Int(next))]);
        }
        if drowns {
            let _ = self.send(Event::Entity(EntityEvent::Event { id, event: 67 }));
            self.mannequin_hurt(id, "minecraft:drown", 2.0, None, None);
        }
    }

    /// Voice pitch of a living entity, 1 ± 0.2 (the decoration keeps no random of its own: the
    /// sound seeds' source).
    fn living_pitch(&self) -> f32 {
        let mut r = crate::mobs::jrand::JRand::new(crate::vitals::sound_seed());
        (r.next_float() - r.next_float()) * 0.2 + 1.0
    }

    /// Armor, effects and enchantments, absorption, then health (`i`: registry index).
    fn mannequin_actually_hurt(&mut self, i: usize, e: &Nbt, ty: &str, mut dmg: f32, by: Option<Ent>) {
        let id = self.deco.live[i].id;
        let pos = nbtio::f64s::<3>(e.get("Pos")).unwrap_or_default();
        let gear: Vec<Option<Stack>> = (0..SLOT_NAMES.len()).map(|k| gear_stack(e, k)).collect();
        let mut own = crate::mobs::jrand::JRand::new(0);
        if !self.dmg_tag(ty, "minecraft:bypasses_armor") {
            let armor = (self.nbt_attribute(e, TYPE, "minecraft:armor").unwrap_or(0.0) as f32).floor();
            let t = 2.0 + self.nbt_attribute(e, TYPE, "minecraft:armor_toughness").unwrap_or(0.0) as f32 / 4.0;
            let a = (armor - dmg / t).clamp(armor * 0.2, 20.0);
            let mut frac = a / 25.0;
            if let Some(w) = self.source_weapon(ty, by) {
                let ctx = self.hurt_ctx(ty, Who::E(E::Other(id)), pos, by);
                frac = self.armor_fraction(frac, Some(&w), &ctx, &mut own);
            }
            dmg *= 1.0 - frac;
        }
        if !self.dmg_tag(ty, "minecraft:bypasses_effects") {
            if !self.dmg_tag(ty, "minecraft:bypasses_resistance")
                && let Some(a) = resistance(e)
            {
                let before = dmg;
                dmg = (dmg * (25 - (a + 1) * 5) as f32 / 25.0).max(0.0);
                let resisted = before - dmg;
                if by == Some(Ent::Player) && resisted > 0.0 && resisted < 3.402_823_5e37 {
                    self.award_custom("damage_dealt_resisted", (resisted * 10.0).round() as i32);
                }
            }
            if dmg > 0.0 && !self.dmg_tag(ty, "minecraft:bypasses_enchantments") && gear.iter().any(Option::is_some) {
                let mut world = self.mobs.rng;
                let p = {
                    let g: Vec<(usize, Option<&Stack>)> = gear.iter().enumerate().map(|(k, s)| (k, s.as_ref())).collect();
                    let ctx = self.hurt_ctx(ty, Who::E(E::Other(id)), pos, by);
                    self.ench_protection(&g, &ctx, &mut world, &mut own)
                };
                self.mobs.rng = world;
                if p > 0.0 {
                    dmg *= 1.0 - p.clamp(0.0, 20.0) / 25.0;
                }
            }
        }
        let absorption = float(e, "AbsorptionAmount", 0.0);
        let original = dmg;
        dmg = (dmg - absorption).max(0.0);
        let mut absorption = (absorption - (original - dmg)).max(0.0);
        let absorbed = original - dmg;
        if by == Some(Ent::Player) && absorbed > 0.0 && absorbed < 3.402_823_5e37 {
            self.award_custom("damage_dealt_absorbed", (absorbed * 10.0).round() as i32);
        }
        if dmg == 0.0 {
            self.deco_edit(id, |n| nbtio::set(n, "AbsorptionAmount", Nbt::Float(absorption)));
            return;
        }
        let max = self.nbt_attribute(e, TYPE, "minecraft:max_health").unwrap_or(20.0) as f32;
        let health = (float(e, "Health", 20.0) - dmg).clamp(0.0, max);
        absorption = (absorption - dmg).max(0.0);
        self.deco_edit(id, |n| {
            nbtio::set(n, "Health", Nbt::Float(health));
            nbtio::set(n, "AbsorptionAmount", Nbt::Float(absorption));
        });
        self.deco_data(id, vec![(9, Meta::Float(health))]);
        // Emitted by the mannequin itself, whoever hurt it.
        self.game_event_src("minecraft:entity_damage", pos, Some(Src::Other), None);
    }

    /// Knockback of a living decoration (armor stand, mannequin), like any living entity: power
    /// reduced by its knockback resistance, half of its motion kept, lifted when on the ground;
    /// its velocity goes out with its tracking.
    pub(crate) fn deco_knockback(&mut self, id: i32, power: f64, mut xd: f64, mut zd: f64) {
        let Some(e) = self.deco_nbt(id) else { return };
        let Some(ty) = e.get("id").and_then(Nbt::as_str) else { return };
        let res = self.nbt_attribute(e, ty, "minecraft:knockback_resistance").unwrap_or(0.0);
        let power = power * (1.0 - res);
        if power <= 0.0 {
            return;
        }
        // Direction too short: drawn at random (the decoration keeps no random: a fixed one).
        let mut r = crate::mobs::jrand::JRand::new(i64::from(id));
        while xd * xd + zd * zd < f64::from(1.0e-5f32) {
            xd = (r.next_double() - r.next_double()) * 0.01;
            zd = (r.next_double() - r.next_double()) * 0.01;
        }
        let l = (xd * xd + zd * zd).sqrt();
        let (dx, dz) = (xd / l * power, zd / l * power);
        let v = nbtio::motion(e.get("Motion")).unwrap_or_default();
        let ground = flag(e, "OnGround");
        let nv = [v[0] / 2.0 - dx, if ground { (v[1] / 2.0 + power).min(0.4) } else { v[1] }, v[2] / 2.0 - dz];
        self.deco_edit(id, |n| set_dbl(n, "Motion", nv));
        if let Some(l) = self.deco_live(id) {
            l.track.needs_sync = true;
        }
    }

    /// Countdowns of a mannequin's tick: hurt cooldown, hurt animation, and death (removed 20
    /// ticks after it, with its smoke event). True if it was removed.
    pub(super) fn mannequin_tick_counts(&mut self, i: usize) -> bool {
        let l = &mut self.deco.live[i];
        if l.hurt_cooldown > 0 {
            l.hurt_cooldown -= 1;
        }
        let id = l.id;
        let Some(e) = self.live_nbt(i) else { return false };
        let hurt = nbtio::int(e, "HurtTime").unwrap_or(0);
        let dying = float(e, "Health", 20.0) <= 0.0;
        let death = nbtio::int(e, "DeathTime").unwrap_or(0);
        if hurt <= 0 && !dying {
            return false;
        }
        let death = if dying { death + 1 } else { death };
        self.deco_edit_at(i, |n| {
            if hurt > 0 {
                nbtio::set(n, "HurtTime", Nbt::Short((hurt - 1) as i16));
            }
            if dying {
                nbtio::set(n, "DeathTime", Nbt::Short(death as i16));
            }
        });
        if dying && death >= 20 {
            let _ = self.send(Event::Entity(EntityEvent::Event { id, event: 60 }));
            self.deco_remove(id);
            return true;
        }
        false
    }

    /// Effects of a living decoration's tick: each counts down in its compound, where its damage,
    /// its breath and the blocks read it; at its end it gives way to the longer one it hid, or goes.
    pub(super) fn living_effects_tick(&mut self, i: usize) {
        let Some(e) = self.live_nbt(i) else { return };
        let (mut counts, mut ends) = (false, false);
        for x in nbtio::list(e.get("active_effects")) {
            match x.get("duration") {
                Some(Nbt::Int(-1)) => {} // infinite
                Some(Nbt::Int(d)) if *d > 1 => counts = true,
                // Its last tick, or a duration a command wrote in another form.
                _ => ends = true,
            }
        }
        let freezing = has_effect(e, "minecraft:freezing") && self.deco_can_freeze_at(i);
        if freezing {
            self.deco_set_frozen_at(i, (self.deco_frozen_at(i) + 1).min(crate::inside_blocks::FREEZE_REQUIRED));
        }
        let Some(e) = self.live_nbt(i) else { return };
        if ends {
            let mut effects = crate::effects::saved(e);
            let before: Vec<String> = effects.iter().map(|x| x.id.clone()).collect();
            effects.retain_mut(|x| {
                x.remaining() && {
                    x.tick_down();
                    x.downgrade();
                    x.remaining()
                }
            });
            self.deco_edit_at(i, |n| crate::effects::save(&effects, n));
            let id = self.deco.live[i].id;
            for gone in before.iter().filter(|g| !effects.iter().any(|x| x.id == **g)) {
                if let Some(event) = self.effect_removal_event(id, gone) {
                    let _ = self.send(event);
                }
            }
        } else if counts {
            self.deco_edit_at(i, |n| {
                if let Nbt::Compound(fields) = n
                    && let Some((_, Nbt::List(effects))) = fields.iter_mut().find(|(k, _)| k == "active_effects")
                {
                    effects.iter_mut().for_each(saved_effect_tick_down);
                }
            });
        }
    }
}
