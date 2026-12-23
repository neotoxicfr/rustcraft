//! The player's spear on the integrated server, after game 26.3: the stab of a left click
//! (`player_action` 8, `piercing_weapon` component), the charge while the use is held
//! (`kinetic_weapon` component), and the weapon's enchantment effects after a piercing attack
//! (Lunge, `ench_fx::player_post_piercing_attack`). Both find their targets along the weapon's
//! reach like the spears of mobs (`mobs::piglins::spear`).
//!
//! Targets: mobs, the parts of the Ender dragon (never the dragon's own box), the other players of
//! the local network, the projectiles a hit sends back, and shulker bullets.
//! Known differences: the other non-living entities (minecarts, boats, primed TNT, falling blocks,
//! decorations, End crystals, interaction entities) are not reached; a dismount only takes a rider
//! off a mob; the speed of a projectile target other than a shulker bullet is its velocity.
//! Also the reach of the plain clicks and hits, whatever the entity (`click_in_reach`,
//! `hit_in_reach`).

use rc_client::{EntityEvent, Event};
use rc_data::KineticParams;

use crate::commands::ents::E;
use crate::ench_fx::Side;
use crate::mobs::cubes::view_vector;
use crate::mobs::end::dragon::{PART_SIZES, part_box};
use crate::mobs::mob::{Ent, Mob, Passenger};
use crate::mobs::mth::{DEG, block_of, cos, dist2, sin};
use crate::mobs::species::Kind;
use crate::player::Stack;
use crate::projectiles::PKind;
use crate::server::Server;

#[cfg(test)]
#[path = "player_spear_tests.rs"]
mod tests;

#[cfg(test)]
mod charge_alloc_tests {
    use std::sync::Arc;

    use crate::player::Stack;

    /// Steady state, a tick of the charge with nothing in reach allocates nothing: the reach is
    /// read on the held stack in place (the whole stack, its identifier included, was copied
    /// every tick).
    #[test]
    fn charge_tick_with_nothing_in_reach_allocates_nothing() {
        let data = Arc::new(rc_testdata::version_data().expect("version data 26.3 missing"));
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-spear-alloc-{}", std::process::id())));
        let mut w = crate::newworld::NewWorld::new("spear");
        w.preset = crate::newworld::Preset::Flat;
        w.seed = 0;
        w.generate_structures = false;
        crate::newworld::create_world(&dir, &data, &w).expect("world creation");
        let mut p = crate::blocks::probe::Probe::open(&dir, data);
        p.s.pos = [0.5, -60.0, 0.5];
        p.s.loaded = true;
        p.s.game_mode = 0;
        p.s.yaw = 0.0;
        p.s.pitch = 0.0;
        let spear = Stack { id: "minecraft:iron_spear".to_owned(), count: 1, components: None };
        let kin = p.s.kinetic_weapon(&spear).expect("iron spear without kinetic weapon");
        let slot = 36 + p.s.held as usize;
        p.s.slots[slot] = Some(spear);
        let left = super::KINETIC_USE_TICKS - kin.delay - 1;
        p.s.player_kinetic_tick(0, left, &kin);
        let before = crate::test_alloc::allocations();
        p.s.player_kinetic_tick(0, left - 1, &kin);
        assert_eq!(crate::test_alloc::allocations() - before, 0, "allocations in a charge tick");
    }
}

/// Use duration of an item with a kinetic weapon: it lasts until released.
pub(crate) const KINETIC_USE_TICKS: i32 = 72_000;

/// Knockback every stab deals before the weapon's own.
const STAB_BASE_KNOCKBACK: f32 = 0.4;

/// Sound category of the player's sounds.
const PLAYERS: i32 = 7;

const MAIN_HAND: i32 = 0;

/// Mob kinds a stab cannot take off their vehicle.
const CANNOT_BE_DISMOUNTED: &str = "#minecraft:cannot_be_dismounted_by_item_usage";

/// Something the stab or the charge can hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpearTarget {
    Mob(i32),
    /// A part of the Ender dragon `dragon` (index in its parts, the head first).
    DragonPart { dragon: i32, part: usize },
    /// Another player of the local network (entity id).
    OtherPlayer(i32),
    /// A projectile a hit sends back along the player's gaze, or a shulker bullet (entity id).
    Projectile(i32),
}

impl SpearTarget {
    /// Living targets count for the `spear_mobs` criterion.
    fn living(self) -> bool {
        matches!(self, SpearTarget::Mob(_) | SpearTarget::OtherPlayer(_))
    }

    /// The charge remembers and stabs the dragon itself for any of its parts.
    fn charge_target(self) -> SpearTarget {
        match self {
            SpearTarget::DragonPart { dragon, .. } => SpearTarget::Mob(dragon),
            t => t,
        }
    }
}

/// What one stab does to its target.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StabEffects {
    pub damage: f32,
    pub deals_damage: bool,
    pub deals_knockback: bool,
    pub dismounts: bool,
}

/// `piercing_weapon` component: what its stab does besides the damage, and its sounds.
struct StabSettings {
    deals_knockback: bool,
    dismounts: bool,
    sound: Option<String>,
    hit_sound: Option<String>,
}

/// Reach of the held weapon for the player: (minimum, maximum), and the margin added to the
/// boxes of the targets.
struct WeaponReach {
    reach: (f64, f64),
    margin: f64,
}

/// Sound of a component field: an identifier, or an object with `sound_id`.
fn sound_name(v: &serde_json::Value) -> Option<String> {
    v.as_str().or_else(|| v["sound_id"].as_str()).map(crate::commands::args::id)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Server {
    // ---------- Components of the held item ----------

    /// The stack's patch for component `name`: `Some(None)` when the patch removes it,
    /// `Some(Some(json))` when it carries its own, `None` when the item's default applies. One walk
    /// of the patch without building the `!name` key: the charge asks every tick.
    fn patched_component(s: &Stack, name: &str) -> Option<Option<serde_json::Value>> {
        let Some(rc_proto::nbt::Nbt::Compound(entries)) = &s.components else { return None };
        entries.iter().find_map(|(key, value)| {
            if key == name {
                Some(Some(crate::commands::cmds_s9b::nbt_to_json(value)))
            } else {
                (key.strip_prefix('!') == Some(name)).then_some(None)
            }
        })
    }

    /// The stack's `kinetic_weapon` component. The item's default is read from its compiled
    /// prototype, without a copy: the charge reads it every tick.
    pub(crate) fn kinetic_weapon(&self, s: &Stack) -> Option<KineticParams> {
        match Self::patched_component(s, "minecraft:kinetic_weapon") {
            Some(patch) => patch.map(|k| KineticParams::from_component(&k)),
            None => self.life.items.info(&s.id)?.kinetic_params,
        }
    }

    /// The stack's `attack_range` component: min, max, creative min and max reach, margin, mob factor.
    pub(crate) fn attack_range(&self, s: &Stack) -> Option<[f32; 6]> {
        match Self::patched_component(s, "minecraft:attack_range") {
            Some(patch) => patch.map(|r| rc_data::attack_range_from_component(&r)),
            None => self.life.items.info(&s.id)?.attack_range,
        }
    }

    /// The stack's `minimum_attack_charge` (0 without).
    fn minimum_attack_charge(&self, s: &Stack) -> f32 {
        match Self::patched_component(s, "minecraft:minimum_attack_charge") {
            Some(patch) => patch.and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
            None => self.life.items.info(&s.id).map_or(0.0, |i| i.min_attack_charge),
        }
    }

    /// Does the stack carry a `piercing_weapon` component (its left click stabs)?
    pub(crate) fn has_piercing_weapon(&self, s: &Stack) -> bool {
        match Self::patched_component(s, "minecraft:piercing_weapon") {
            Some(patch) => patch.is_some(),
            None => self.life.items.info(&s.id).is_some_and(|i| i.piercing),
        }
    }

    fn piercing_weapon(&self, s: &Stack) -> Option<StabSettings> {
        let v = self.comp_json(s, "minecraft:piercing_weapon")?;
        Some(StabSettings {
            deals_knockback: v["deals_knockback"].as_bool().unwrap_or(true),
            dismounts: v["dismounts"].as_bool().unwrap_or(false),
            sound: sound_name(&v["sound"]),
            hit_sound: sound_name(&v["hit_sound"]),
        })
    }

    /// Attack animation of the stack (kind 0 none, 1 whack, 2 stab; duration in ticks); a whack
    /// of 6 ticks without one.
    pub(crate) fn attack_animation(&self, s: Option<&Stack>) -> [u8; 2] {
        self.swing_animation(s, "minecraft:attack_animation", |i| i.attack_anim)
    }

    /// Interact animation of the stack (the swing after a right click), like the attack one.
    pub(crate) fn interact_animation(&self, s: Option<&Stack>) -> [u8; 2] {
        self.swing_animation(s, "minecraft:interact_animation", |i| i.interact_anim)
    }

    /// Swing animation of the stack: its patched `component`, otherwise the item's default
    /// (`default_of`); a whack of 6 ticks for an empty hand.
    fn swing_animation(&self, s: Option<&Stack>, component: &str, default_of: fn(&rc_data::ItemInfo) -> [u8; 2]) -> [u8; 2] {
        let Some(s) = s else { return [1, 6] };
        match Self::patched_component(s, component) {
            Some(patch) => {
                let v = patch.unwrap_or_default();
                let kind = match v["type"].as_str() {
                    Some("none") => 0,
                    Some("stab") => 2,
                    _ => 1,
                };
                [kind, v["duration"].as_u64().unwrap_or(6).min(255) as u8]
            }
            None => self.life.items.info(&s.id).map_or([1, 6], default_of),
        }
    }

    // ---------- Attack charge ----------

    /// Ticks of a full attack charge with the held item (20 / attack speed).
    fn attack_strength_delay(&self) -> f32 {
        (1.0 / self.player_attribute("minecraft:attack_speed") * 20.0) as f32
    }

    /// Attack charge of the player, 0 to 1, half a tick ahead like the game's hits.
    fn attack_strength_scale(&self) -> f32 {
        ((self.mobs.attack_ticker as f32 + 0.5) / self.attack_strength_delay()).clamp(0.0, 1.0)
    }

    /// The item cannot attack yet: its minimum attack charge is above the charge the player will
    /// have `tolerance` ticks from now.
    pub(crate) fn cannot_attack_with_item(&self, s: Option<&Stack>, tolerance: i32) -> bool {
        let required = s.map_or(0.0, |s| self.minimum_attack_charge(s));
        required > 0.0 && ((self.mobs.attack_ticker + tolerance) as f32 / self.attack_strength_delay()) < required
    }

    /// The attack packet is ignored: the main hand stabs instead (piercing weapon), or its item
    /// cannot attack yet.
    pub(crate) fn melee_attack_refused(&self) -> bool {
        let main = self.slots[36 + self.held as usize].as_ref();
        main.is_some_and(|s| self.has_piercing_weapon(s)) || self.cannot_attack_with_item(main, 5)
    }

    /// Box and block of the entity `id` named by a click or a hit (a part of the Ender dragon has
    /// its own); `None` when this world has no such entity.
    fn clicked_box(&self, id: i32) -> Option<(rc_physics::Aabb, [i32; 3])> {
        if let Some((_, b)) = self.dragon_part_box(id) {
            let feet = [(b.min[0] + b.max[0]) / 2.0, b.min[1], (b.min[2] + b.max[2]) / 2.0];
            return Some((b, block_of(feet)));
        }
        if let Some(m) = self.mob_ref(id) {
            return Some((m.bbox(), m.block_pos()));
        }
        if let Some((_, pos, b, ..)) = self.lan_player(id) {
            return Some((b, block_of(pos)));
        }
        if let Some(p) = self.proj.list.iter().find(|p| p.id == id && !p.removed) {
            return Some((p.bbox(), block_of(p.pos)));
        }
        if let Some(e) = self.bs.entities.list.iter().find(|e| e.id == id && !e.removed) {
            return Some((Self::entity_box(e), block_of(e.pos)));
        }
        if let Some(c) = self.mobs.end.crystals.iter().find(|c| c.id == id && !c.removed) {
            return Some((c.bbox(), c.block_pos()));
        }
        let e = self.e_of_net(id)?;
        let b = self.other(id).and_then(Self::interaction_box).unwrap_or_else(|| self.e_bbox(e));
        Some((b, block_of(self.e_pos(e))))
    }

    /// Distance from the player's eyes to the box of the entity `id`, whose block has to be inside
    /// the world border (`None` otherwise).
    fn distance_to_clicked(&self, id: i32) -> Option<f64> {
        let (b, block) = self.clicked_box(id)?;
        let eye = [self.pos[0], self.player_eye_y(), self.pos[2]];
        let nearest = std::array::from_fn(|a| eye[a].clamp(b.min[a], b.max[a]));
        Self::block_in_border(self.border_bounds(), block).then(|| dist2(eye, nearest).sqrt())
    }

    /// A right click on the entity `id` is accepted: strictly within the player's entity reach
    /// plus 3 blocks. Asked once per packet, whatever the entity.
    pub(crate) fn click_in_reach(&self, id: i32) -> bool {
        let range = self.player_attribute("minecraft:entity_interaction_range") + 3.0;
        self.distance_to_clicked(id).is_some_and(|d| d < range)
    }

    /// A hit on the entity `id` is accepted: within the reach of the weapon in the main hand (the
    /// player's own without one) widened by 3 blocks on both sides, bounds included.
    pub(crate) fn hit_in_reach(&self, id: i32) -> bool {
        let WeaponReach { reach: (min, max), margin } =
            self.player_weapon_reach(self.slots[36 + self.held as usize].as_ref());
        // The weapon's own numbers add up in single precision, like the game's.
        let min = f64::from(min as f32 - margin as f32) - 3.0;
        let max = f64::from(max as f32 + margin as f32) + 3.0;
        self.distance_to_clicked(id).is_some_and(|d| (min..=max).contains(&d))
    }

    /// Base damage and enchantment bonus against `target` of a stab of type `ty` with the weapon of
    /// `hand` (the bonus is read on the main hand's weapon, whatever the hand): both reduced by the
    /// attack charge (the base by 0.2 + 0.8 × charge², the bonus by the charge) unless that hand is
    /// the one in use (the charge of a held spear hits at full strength).
    pub(crate) fn stab_damage(&mut self, hand: i32, base: f32, ty: &str, target: Side<'_>) -> (f32, f32) {
        let main = self.slots[36 + self.held as usize].clone();
        let bonus = self.player_blow_value(target, ty, main.as_ref(), "minecraft:damage", base) - base;
        if self.life.vit.using.is_some_and(|(h, _)| h == hand) {
            return (base, bonus);
        }
        let charge = self.attack_strength_scale();
        (base * (0.2 + charge * charge * 0.8), bonus * charge)
    }

    /// The weapon's own knockback after the stab's 0.4: the attack knockback attribute after the
    /// enchantments of the main hand, halved.
    pub(crate) fn stab_weapon_knockback(&mut self, ty: &str, target: Side<'_>) -> f32 {
        let main = self.slots[36 + self.held as usize].clone();
        let own = self.player_attribute("minecraft:attack_knockback") as f32;
        self.player_blow_value(target, ty, main.as_ref(), "minecraft:knockback", own) / 2.0
    }

    /// Wear of a stab that touched a living target (the weapon's `weapon` component).
    pub(crate) fn stab_weapon_wear(&mut self, slot: usize, weapon: Option<&Stack>) {
        if let Some(w) = weapon {
            let per = self.weapon_wear(w);
            if per > 0 {
                self.hurt_item(slot, per);
            }
        }
    }

    // ---------- Targets ----------

    /// Reach of the held weapon: its `attack_range` (the creative bounds in creative mode),
    /// otherwise the player's entity interaction range without a margin.
    fn player_weapon_reach(&self, weapon: Option<&Stack>) -> WeaponReach {
        match weapon.and_then(|w| self.attack_range(w)) {
            Some([min, max, creative_min, creative_max, margin, _]) => {
                let (lo, hi) = if self.game_mode == 1 { (creative_min, creative_max) } else { (min, max) };
                WeaponReach { reach: (f64::from(lo), f64::from(hi)), margin: f64::from(margin) }
            }
            None => {
                let range = self.player_attribute("minecraft:entity_interaction_range") as f32;
                WeaponReach { reach: (0.0, f64::from(range)), margin: 0.0 }
            }
        }
    }

    /// The mob that carries the player `id` riding `vehicle` without being steered by it.
    fn carrying_mob(&self, id: i32, vehicle: Option<i32>) -> Option<&Mob> {
        let v = self.mob_ref(vehicle?)?;
        let steers = Self::player_controls(v) && v.mount.passengers.first() == Some(&Passenger::Player(id));
        (!steers).then_some(v)
    }

    /// The minecart (nobody steers one) or boat that carries the player `id` riding `vehicle`
    /// without being piloted by it.
    fn carrying_cart(&self, id: i32, vehicle: Option<i32>) -> Option<&crate::minecart::Cart> {
        let c = self.cart_ref(vehicle?)?;
        let pilots = crate::boat::riding::player_pilots(c) && c.passengers.first() == Some(&Passenger::Player(id));
        (!pilots).then_some(c)
    }

    /// Movement known to the server of a minecart or a boat: that of the player piloting the
    /// boat, otherwise its own.
    pub(crate) fn known_movement_of_cart(&self, c: &crate::minecart::Cart) -> [f64; 3] {
        self.pilot_of_cart(c).unwrap_or_else(|| c.known_movement(self.minecart_improvements))
    }

    /// Movement received from the player piloting the boat `c` (`None`: nobody does).
    pub(crate) fn pilot_of_cart(&self, c: &crate::minecart::Cart) -> Option<[f64; 3]> {
        if !crate::boat::riding::player_pilots(c) {
            return None;
        }
        match c.passengers.first() {
            Some(&Passenger::Player(id)) => self.received_movement(id),
            _ => None,
        }
    }

    /// Movement last received from the client of the player `id`, installed or not.
    pub(crate) fn received_movement(&self, id: i32) -> Option<[f64; 3]> {
        if id == self.player_id {
            return Some(self.proj_player.known_move);
        }
        self.other_player(id).map(|c| c.proj_player.known_move)
    }

    /// Movement known to the server of the vehicle that carries the player `id` without being
    /// steered by it.
    fn carried_movement(&self, id: i32, mob: Option<i32>, cart: Option<i32>) -> Option<[f64; 3]> {
        self.carrying_cart(id, cart)
            .map(|c| self.known_movement_of_cart(c))
            .or_else(|| self.carrying_mob(id, mob).map(|v| self.known_movement_of(v)))
    }

    /// Movement of the player known to the server (that of a vehicle it does not steer), per tick.
    pub(crate) fn player_known_movement(&self) -> [f64; 3] {
        self.carried_movement(self.player_id, self.mobs.mounts.riding.vehicle, self.pcart.vehicle)
            .unwrap_or(self.proj_player.known_move)
    }

    /// The same for another player in game, from its kept state.
    pub(crate) fn other_known_movement(&self, c: &crate::lan::ctx::PlayerCtx) -> [f64; 3] {
        self.carried_movement(c.player_id, c.ride.vehicle, c.pcart.vehicle).unwrap_or(c.proj_player.known_move)
    }

    /// Speed of the player known to the server (that of a vehicle it does not steer), per tick.
    pub(crate) fn player_known_speed(&self) -> [f64; 3] {
        let steered = |first: Option<&Passenger>| match first {
            Some(&Passenger::Player(id)) => self.received_movement(id),
            _ => None,
        };
        if let Some(c) = self.carrying_cart(self.player_id, self.pcart.vehicle) {
            return self.pilot_of_cart(c).unwrap_or(c.known_speed);
        }
        match self.carrying_mob(self.player_id, self.mobs.mounts.riding.vehicle) {
            Some(v) if Self::player_controls(v) => steered(v.mount.passengers.first()).unwrap_or(v.pig.known_speed),
            Some(v) => v.pig.known_speed,
            None => self.proj_player.known_move,
        }
    }

    /// A mob the spear can hit: alive, not invulnerable (a primed sulfur cube is hit all the
    /// same), not riding with the player. Never the Ender dragon itself, whose parts are hit
    /// instead.
    pub(crate) fn spear_can_hit_mob(&self, o: &Mob) -> bool {
        Self::spear_touches_mob(o) && !self.player_same_root(o)
    }

    /// The same whoever holds the spear, the vehicles left aside.
    pub(crate) fn spear_touches_mob(o: &Mob) -> bool {
        o.kind != Kind::EnderDragon && o.alive() && (!o.is_invulnerable() || o.is_primed())
    }

    /// The parts of the Ender dragon `o` along the reach (`hits`), the head first. A part is not
    /// invulnerable by itself and rides nothing: the dragon's own flags do not matter.
    pub(crate) fn dragon_parts_hit(&self, o: &Mob, hits: impl Fn(&rc_physics::Aabb) -> bool) -> Vec<SpearTarget> {
        let Some(d) = o.end.dragon.as_ref().filter(|_| o.kind == Kind::EnderDragon && o.alive()) else {
            return Vec::new();
        };
        (0..PART_SIZES.len())
            .filter(|&part| hits(&part_box(d, part)))
            .map(|part| SpearTarget::DragonPart { dragon: o.id, part })
            .collect()
    }

    /// A projectile the spear can hit: one a hit sends back, or a shulker bullet.
    fn spear_can_hit_projectile(p: &crate::projectiles::Proj) -> bool {
        !p.removed && (p.kind == PKind::ShulkerBullet || crate::mobs::fireballs::redirectable_by_hit(p))
    }

    /// Can the current player hurt the other player of seat `who` (`pvp` rule, friendly fire)?
    fn may_harm_other_player(&mut self, who: Option<usize>) -> bool {
        let me = self.name.clone();
        !self.as_player(who, |sv| sv.refuses_player_damage(&me))
    }

    /// Targets along the reach of the held weapon, from the player's eye along its gaze: mobs,
    /// then the other players, then the projectiles, then the dragon parts (listed last, like the
    /// game's search).
    fn player_spear_targets(&mut self, weapon: Option<&Stack>) -> Vec<SpearTarget> {
        let use_search_area = crate::mobs::piglins::spear::use_spear_search_area();
        self.player_spear_targets_with(weapon, use_search_area)
    }

    /// [`Self::player_spear_targets`], the search box used or not (the bench measures both).
    pub(crate) fn player_spear_targets_with(&mut self, weapon: Option<&Stack>, use_search_area: bool) -> Vec<SpearTarget> {
        let r = self.player_weapon_reach(weapon);
        self.spear_targets_within(r, use_search_area)
    }

    /// [`Self::player_spear_targets_with`] once the weapon's reach is known (the charge reads it
    /// from the held stack without copying the stack).
    fn spear_targets_within(&mut self, r: WeaponReach, use_search_area: bool) -> Vec<SpearTarget> {
        let eye = [self.pos[0], self.player_eye_y(), self.pos[2]];
        let look = view_vector(self.pitch, self.yaw);
        let Some(seg) = self.weapon_reach_segment(eye, look, r.reach, self.player_known_movement()) else {
            return Vec::new();
        };
        let area = seg.prefilter(r.margin, use_search_area);
        let hits = |s: &Self, bb: &rc_physics::Aabb| {
            area.is_none_or(|a| a.intersects(bb)) && s.reach_segment_hits(&seg, bb, r.margin)
        };
        // The species bound of `touches` skips the far mobs before their box is even built, and
        // before the vehicle walk of a mounted charge.
        let mut out: Vec<SpearTarget> = self
            .mobs
            .list
            .iter()
            .filter(|o| {
                area.is_none_or(|a| o.touches(&a))
                    && self.spear_can_hit_mob(o)
                    && self.reach_segment_hits(&seg, &o.bbox(), r.margin)
            })
            .map(|o| SpearTarget::Mob(o.id))
            .collect();
        for p in self.lan_peers() {
            if p.game_mode != 3 && hits(self, &p.bbox) && self.may_harm_other_player(p.who) {
                out.push(SpearTarget::OtherPlayer(p.id));
            }
        }
        let projectiles = self.proj.list.iter().filter(|p| Self::spear_can_hit_projectile(p));
        out.extend(projectiles.filter(|p| hits(self, &p.bbox())).map(|p| SpearTarget::Projectile(p.id)));
        for o in self.mobs.list.iter().filter(|o| o.kind == Kind::EnderDragon) {
            out.extend(self.dragon_parts_hit(o, |bb| hits(self, bb)));
        }
        out
    }

    /// Speed of a target for the charge, blocks per second.
    fn spear_target_motion(&mut self, t: SpearTarget) -> [f64; 3] {
        let per_tick = match t {
            SpearTarget::Mob(id) | SpearTarget::DragonPart { dragon: id, .. } => {
                self.mob_ref(id).map_or([0.0; 3], |o| self.mob_known_speed(o))
            }
            // Another player in a vehicle it does not steer moves at the vehicle's speed.
            SpearTarget::OtherPlayer(id) => match self.lan_player(id) {
                Some((who, ..)) => self.as_player(who, |sv| sv.player_known_speed()),
                None => [0.0; 3],
            },
            SpearTarget::Projectile(id) => self.proj.list.iter().find(|p| p.id == id).map_or([0.0; 3], |p| {
                p.bullet.as_deref().map_or(p.vel, |b| b.known_speed)
            }),
        };
        per_tick.map(|c| c * 20.0)
    }

    // ---------- Stab ----------

    /// Stab of a left click (`player_action` 8): nothing for a spectator, nor with an item that
    /// cannot attack yet or carries no piercing weapon. Otherwise every target along the weapon's
    /// reach is stabbed with the player's attack damage; then the attack charge restarts, whether or
    /// not the arm is free to swing, the weapon's after-stab enchantment effects run (Lunge), the
    /// hit sound plays for everyone when something was hit and the weapon's sound for the others,
    /// who also see the arm swing unless a swing keeps it busy.
    pub(crate) fn player_stab(&mut self) {
        if self.game_mode == 3 {
            return;
        }
        let weapon = self.slots[36 + self.held as usize].clone();
        if self.cannot_attack_with_item(weapon.as_ref(), 5) {
            return;
        }
        let Some(piercing) = weapon.as_ref().and_then(|w| self.piercing_weapon(w)) else { return };
        let fx = StabEffects {
            damage: self.player_attribute("minecraft:attack_damage") as f32,
            deals_damage: true,
            deals_knockback: piercing.deals_knockback,
            dismounts: piercing.dismounts,
        };
        let mut hit_something = false;
        for target in self.player_spear_targets(weapon.as_ref()) {
            hit_something |= self.player_stab_target(target, MAIN_HAND, fx);
        }
        self.mobs.attack_ticker = 0;
        self.player_post_piercing_attack();
        let pos = self.pos;
        if hit_something && let Some(s) = &piercing.hit_sound {
            self.world_sound(s, PLAYERS, pos, 1.0, 1.0);
        }
        if let Some(s) = &piercing.sound {
            self.play_sound_for_others(s, PLAYERS, pos, 1.0, 1.0);
        }
        self.swing_arm(0, self.attack_animation(weapon.as_ref()), false);
    }

    /// One stab of the weapon of `hand` on `target`; true if it touched it.
    fn player_stab_target(&mut self, target: SpearTarget, hand: i32, fx: StabEffects) -> bool {
        match target {
            SpearTarget::Mob(id) => self.player_stab_mob_by_id(id, None, hand, fx),
            SpearTarget::DragonPart { dragon, part } => self.player_stab_mob_by_id(dragon, Some(part), hand, fx),
            SpearTarget::OtherPlayer(id) => self.player_stab_other_player(id, hand, fx),
            SpearTarget::Projectile(id) => self.player_stab_projectile(id, hand, fx),
        }
    }

    /// [`Self::player_stab_mob`] on the mob of entity `id`, taken out of the list for the time of
    /// the stab; `part`: the dragon part stabbed.
    fn player_stab_mob_by_id(&mut self, id: i32, part: Option<usize>, hand: i32, fx: StabEffects) -> bool {
        let Some(i) = self.mob_index(id) else { return false };
        let Some(mut m) = self.mobs.list.take(i) else { return false };
        // A dragon part is a hit on a part: the dragon's hurt reads which one.
        self.mobs.end.part_attack = part.is_some();
        let touched = self.player_stab_mob(&mut m, part, hand, fx);
        self.mobs.end.part_attack = false;
        self.mobs.list.put(i, m);
        touched
    }

    /// Stab on projectile `id`. One a hit sends back is only sent back, by a stab that knocks
    /// back; nothing else touches it. A shulker bullet is destroyed by a stab that deals damage
    /// (its own hurt) and pushed by one that only knocks back; touched either way, it counts as a
    /// hit on a non-living target: the last target forgotten, the exhaustion.
    fn player_stab_projectile(&mut self, id: i32, hand: i32, fx: StabEffects) -> bool {
        let Some(i) = self.proj.list.iter().position(|p| p.id == id && !p.removed) else { return false };
        if self.proj.list[i].kind != PKind::ShulkerBullet {
            return fx.deals_knockback && self.deflect_by_player_hit(i);
        }
        let ty = self.weapon_damage_type(self.slots[self.hand_slot(hand)].as_ref(), false, "minecraft:player_attack");
        let bullet = (E::Other(id), self.proj.list[i].pos);
        let magic = self.stab_damage(hand, fx.damage, &ty, Side::Other(bullet.0, bullet.1)).1;
        let destroyed = fx.deals_damage && self.bullet_destroy(id);
        if fx.deals_knockback {
            let own = self.stab_weapon_knockback(&ty, Side::Other(bullet.0, bullet.1));
            self.stab_push_entity(i, own);
        }
        if !destroyed && !fx.deals_knockback {
            return false;
        }
        if magic > 0.0 {
            let _ = self.send(Event::Entity(EntityEvent::Animate { id, action: 2 }));
        }
        self.set_last_hurt_mob(Some(Ent::Player), None);
        let invulnerable = self.abilities().invulnerable;
        self.life.vit.exhaust(0.1, invulnerable);
        true
    }

    /// The two knockbacks of a stab on a non-living entity (projectile `i`), 0.4 then the weapon's `own`:
    /// each pushes it along the player's yaw and 0.1 up (nothing left to push once destroyed), and
    /// stops the player's sprint.
    fn stab_push_entity(&mut self, i: usize, own: f32) {
        let (s, c) = (sin(self.yaw * DEG), cos(self.yaw * DEG));
        for power in [STAB_BASE_KNOCKBACK, own] {
            if power <= 0.0 {
                continue;
            }
            let p = &mut self.proj.list[i];
            if !p.removed {
                // The game multiplies in single precision before widening.
                let (xa, za) = (f64::from(-s * power), f64::from(c * power));
                p.vel = [p.vel[0] + xa, p.vel[1] + 0.1, p.vel[2] + za];
                p.needs_sync = true;
            }
            self.player_gave_knockback();
        }
    }

    /// Stab of the weapon of `hand` on mob `m` (held out of the list), or on its dragon `part`:
    /// damage of the stab type, knockbacks, dismount; then, if any of them happened, the
    /// enchantment spark, the last target, the after-hit effects of a hurt, the weapon's wear, the
    /// statistics, the damage particles and the exhaustion.
    fn player_stab_mob(&mut self, m: &mut Mob, part: Option<usize>, hand: i32, fx: StabEffects) -> bool {
        let slot = self.hand_slot(hand);
        let weapon = self.slots[slot].clone();
        let ty = self.weapon_damage_type(weapon.as_ref(), false, "minecraft:player_attack");
        let (base, magic) = self.stab_damage(hand, fx.damage, &ty, Side::Mob(m));
        let total = if fx.deals_damage { base + magic } else { 0.0 };
        let health_before = m.health;
        let hurt = fx.deals_damage && {
            self.mobs.end.part = part;
            let hurt = self.mob_hurt(m, &ty, total, Some(Ent::Player), Some(self.pos));
            self.mobs.end.part = None;
            hurt
        };
        if fx.deals_knockback {
            self.stab_knockback_mob(m, total, &ty, part.is_some());
        }
        // A dragon part rides nothing.
        let dismounted = fx.dismounts && part.is_none() && self.dismount_by_item(m);
        if !hurt && !fx.deals_knockback && !dismounted {
            return false;
        }
        if magic > 0.0 {
            let target = part.map_or(m.id, |k| m.id + 1 + k as i32);
            let _ = self.send(Event::Entity(EntityEvent::Animate { id: target, action: 2 }));
        }
        self.set_last_hurt_mob(Some(Ent::Player), (!self.mobs.end.part_attack).then_some(Ent::Mob(m.id)));
        if hurt {
            let mut hit = crate::ench_fx::Hit {
                ty: &ty,
                victim: crate::ench_fx::Side::Mob(m),
                attacker: Some(crate::ench_fx::Side::Player),
                proj: None,
                direct: true,
            };
            self.post_attack(&mut hit, weapon.as_ref());
        }
        self.stab_weapon_wear(slot, weapon.as_ref());
        // A dragon part is not a living entity: no damage statistic nor damage particles (the
        // weapon's use still counts, on the dragon).
        let dealt = if part.is_some() { 0.0 } else { health_before - m.health };
        self.s9_player_hit(dealt, weapon.as_ref());
        if dealt > 2.0 {
            let at = [m.pos()[0], m.pos()[1] + f64::from(m.height()) * 0.5, m.pos()[2]];
            self.particles("minecraft:damage_indicator", at, [0.1, 0.0, 0.1], 0.2, (dealt * 0.5) as i32);
        }
        let invulnerable = self.abilities().invulnerable;
        self.life.vit.exhaust(0.1, invulnerable);
        true
    }

    /// The two knockbacks of a stab on a mob, along the player's yaw: 0.4, then the weapon's own;
    /// each one that pushes stops the player's sprint. On a dragon part, the push goes to the part,
    /// never to the dragon.
    fn stab_knockback_mob(&mut self, m: &mut Mob, damage: f32, ty: &str, on_dragon_part: bool) {
        let (xd, zd) = (f64::from(sin(self.yaw * DEG)), f64::from(-cos(self.yaw * DEG)));
        let own = self.stab_weapon_knockback(ty, Side::Mob(m));
        for (power, from_effect) in [(STAB_BASE_KNOCKBACK, false), (own, true)] {
            if power > 0.0 {
                if !on_dragon_part {
                    self.mob_knockback(m, f64::from(power), xd, zd, Some(Ent::Player), damage, from_effect);
                }
                self.player_gave_knockback();
            }
        }
    }

    /// A stab takes mob `m` off its vehicle (a mob, a minecart, a boat) unless its kind resists it;
    /// true if it did.
    pub(crate) fn dismount_by_item(&mut self, m: &mut Mob) -> bool {
        m.mount.vehicle.is_some()
            && !self.entity_in(m.kind, &[CANNOT_BE_DISMOUNTED.to_owned()])
            && self.mob_leave_vehicle(m)
    }

    /// The same for the installed player.
    pub(crate) fn player_dismount_by_item(&mut self) -> bool {
        !self.entity_type_in("minecraft:player", CANNOT_BE_DISMOUNTED.trim_start_matches('#'))
            && self.player_leave_any_vehicle()
    }

    // ---------- Charge ----------

    /// Start of the charge (`use_item` with a kinetic weapon): a use held until release (the
    /// memory of the entities hit emptied when no use was running), and the weapon's sound for
    /// the others.
    pub(crate) fn start_kinetic_use(&mut self, hand: i32, s: &Stack) {
        if self.life.vit.using.is_none() {
            self.life.vit.kinetic_hits.clear();
        }
        self.start_using(hand, KINETIC_USE_TICKS);
        if let Some(sound) = self.comp_json(s, "minecraft:kinetic_weapon").and_then(|k| sound_name(&k["sound"])) {
            self.play_sound_for_others(&sound, PLAYERS, self.pos, 1.0, 1.0);
        }
    }

    /// One tick of the charge, before the use counts down (`left` ticks left). Past the weapon's
    /// delay, each target along the reach not hit within the weapon's contact cooldown is
    /// remembered, then stabbed when the speeds meet one of the weapon's conditions (dismount,
    /// knockback, damage): damage = the player's base attack damage + the relative speed × the
    /// weapon's multiplier. A stab that touched shows the hit feedback (entity event 2) and counts
    /// for `spear_mobs`.
    pub(crate) fn player_kinetic_tick(&mut self, hand: i32, left: i32, kin: &KineticParams) {
        let used = KINETIC_USE_TICKS - left - kin.delay;
        if used < 0 {
            return;
        }
        // The reach read on the held stack in place: the charge runs every tick.
        let reach = self.player_weapon_reach(self.slots[self.hand_slot(hand)].as_ref());
        let look = view_vector(self.pitch, self.yaw);
        let own_speed = dot(look, self.player_known_speed().map(|c| c * 20.0));
        let base = self.base_attr("minecraft:attack_damage") as f32;
        let mut affected = false;
        let use_search_area = crate::mobs::piglins::spear::use_spear_search_area();
        for target in self.spear_targets_within(reach, use_search_area) {
            // Several parts of one dragon: the first one hits the dragon, the others find it
            // remembered.
            let target = target.charge_target();
            if !self.remember_charge_hit(target, kin.contact_cooldown) {
                continue;
            }
            let relative = (own_speed - dot(look, self.spear_target_motion(target))).max(0.0);
            // A player's conditions take the speeds as they are (a mob's are scaled by 0.2).
            let met = |c: Option<(i32, f32, f32)>| {
                c.is_some_and(|(ticks, speed, rel)| used <= ticks && own_speed >= f64::from(speed) && relative >= f64::from(rel))
            };
            let [dismounts, deals_knockback, deals_damage] = kin.conditions.map(met);
            if dismounts || deals_knockback || deals_damage {
                // The game floors to an int before adding to the single-precision base.
                let damage = base + (relative * f64::from(kin.damage_multiplier)).floor() as i32 as f32;
                let fx = StabEffects { damage, deals_damage, deals_knockback, dismounts };
                affected |= self.player_stab_target(target, hand, fx);
            }
        }
        if affected {
            let _ = self.send(Event::Entity(EntityEvent::Event { id: self.player_id, event: 2 }));
            self.trigger_spear_mobs();
        }
    }

    /// Remembers that the charge hits `target` now; false (nothing remembered) when it was hit
    /// less than `cooldown` ticks ago.
    fn remember_charge_hit(&mut self, target: SpearTarget, cooldown: i32) -> bool {
        let now = self.time;
        let hits = &mut self.life.vit.kinetic_hits;
        match hits.iter_mut().find(|(t, _)| *t == target) {
            Some((_, at)) if now - *at < i64::from(cooldown) => false,
            Some((_, at)) => {
                *at = now;
                true
            }
            None => {
                hits.push((target, now));
                true
            }
        }
    }

    /// `spear_mobs`: the number of living entities the charge in progress has hit.
    fn trigger_spear_mobs(&mut self) {
        if !self.trig_active("minecraft:spear_mobs") {
            return;
        }
        let count = self.life.vit.kinetic_hits.iter().filter(|(t, _)| t.living()).count() as i64;
        self.trigger("minecraft:spear_mobs", &|_, c| c["count"].as_i64().is_none_or(|n| count >= n));
    }
}
