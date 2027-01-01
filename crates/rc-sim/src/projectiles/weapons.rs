//! Weapons and throwing items of the player (`use`, item release, use tick): bow (charge, power,
//! critical, infinity, flame), crossbow (charge, sounds, multishot, piercing, rockets), trident
//! (throw, impulse), snowballs, eggs, pearls, thrown potions, experience bottles,
//! rockets (elytra), item cooldowns (`use_cooldown`).

use rc_proto::nbt::Nbt;
use rc_packets::entity::Meta;

use super::{PKind, Pickup, Proj};
use crate::items::{component, remove_component, set_component};
use crate::mobs::brains::InteractSwing;
use crate::mobs::mob::Ent;
use crate::player::{BODY_SLOT, SADDLE_SLOT, Stack};
use crate::server::Server;

/// Degrees → radians factor in single float: `π / 180`.
const RAD: f32 = (std::f64::consts::PI / 180.0) as f32;

/// Use duration of bows, crossbows and tridents.
pub const USE_DURATION: i32 = 72000;

/// Bow power according to the draw time.
pub fn bow_power(time_held: i32) -> f32 {
    let mut p = time_held as f32 / 20.0;
    p = (p * p + p * 2.0) / 3.0;
    p.min(1.0)
}

/// Explosions of a rocket (`fireworks` component).
pub fn firework_explosions(s: &Stack) -> usize {
    component(s, "minecraft:fireworks").map_or(0, |f| crate::nbtio::list(f.get("explosions")).len())
}

pub fn firework_has_explosion(s: &Stack) -> bool {
    firework_explosions(s) > 0
}

/// The rocket's flight duration: the item's default (1) without a patch, 0 when its stored
/// component leaves the field out (its default value).
fn flight_duration(s: &Stack) -> i32 {
    match component(s, "minecraft:fireworks") {
        Some(f) => i32::from(crate::items::flight_duration(f)),
        None => 1,
    }
}

/// Aiming vector (tabulated sines).
pub fn view_vector(pitch: f32, yaw: f32) -> [f32; 3] {
    let f = pitch * RAD;
    let g = -yaw * RAD;
    let (h, i) = (rc_physics::cos_t(g), rc_physics::sin_t(g));
    let (j, k) = (rc_physics::cos_t(f), rc_physics::sin_t(f));
    [i * j, -k, h * j]
}

/// Rotation of a vector around a unit axis (JOML quaternion, floats).
pub(crate) fn rotate_axis(v: [f32; 3], angle: f32, axis: [f32; 3]) -> [f32; 3] {
    let half = f64::from(angle) * 0.5;
    let s = half.sin() as f32;
    let (qx, qy, qz, qw) = (axis[0] * s, axis[1] * s, axis[2] * s, half.cos() as f32);
    // Rotation of a vector by a quaternion: expanded formula of JOML.
    let (xx, yy, zz, ww) = (qx * qx, qy * qy, qz * qz, qw * qw);
    let (xy, xz, yz) = (qx * qy, qx * qz, qy * qz);
    let (xw, yw, zw) = (qx * qw, qy * qw, qz * qw);
    let k = 1.0 / (xx + yy + zz + ww);
    let [x, y, z] = v;
    [
        ((xx - yy - zz + ww) * k) * x + (2.0 * (xy - zw) * k) * y + (2.0 * (xz + yw) * k) * z,
        (2.0 * (xy + zw) * k) * x + ((yy - xx - zz + ww) * k) * y + (2.0 * (yz - xw) * k) * z,
        (2.0 * (xz - yw) * k) * x + (2.0 * (yz + xw) * k) * y + ((zz - xx - yy + ww) * k) * z,
    ]
}

impl Proj {
    /// Normalised direction, triangular inaccuracy, power; rotation.
    pub fn shoot(&mut self, d: [f64; 3], pow: f32, unc: f32) {
        let mut v = crate::mobs::mth::normalize(d);
        for c in &mut v {
            *c += self.rng.triangle(0.0, 0.017_227_5 * f64::from(unc));
        }
        let v = v.map(|c| c * f64::from(pow));
        self.vel = v;
        self.needs_sync = true;
        let sd = (v[0] * v[0] + v[2] * v[2]).sqrt();
        self.yaw = (crate::mobs::mth::atan2(v[0], v[2]) * super::DEG) as f32;
        self.pitch = (crate::mobs::mth::atan2(v[1], sd) * super::DEG) as f32;
        self.life = 0;
    }
}

/// Living flags of a player: uses an item (1), off hand (2), spin attack (4).
pub(crate) fn living_flags_of(vit: &crate::vitals::Vitals, proj: &super::PlayerProj) -> i8 {
    let hand = vit.using.as_ref().map_or(0, |(hand, _)| if *hand == 1 { 3 } else { 1 });
    hand | if proj.spin > 0 { 4 } else { 0 }
}

impl Server {
    /// Known movement of the player added to the shot (vertical zero on the ground).
    fn known_movement(&self) -> [f64; 3] {
        let m = self.player_known_movement();
        [m[0], if self.on_ground { 0.0 } else { m[1] }, m[2]]
    }

    /// The shot from a rotation from the player.
    pub(crate) fn shoot_from_player(&self, p: &mut Proj, pitch: f32, yaw: f32, y_off: f32, pow: f32, unc: f32) {
        let xd = -rc_physics::sin_t(yaw * RAD) * rc_physics::cos_t(pitch * RAD);
        let yd = -rc_physics::sin_t((pitch + y_off) * RAD);
        let zd = rc_physics::cos_t(yaw * RAD) * rc_physics::cos_t(pitch * RAD);
        p.shoot([f64::from(xd), f64::from(yd), f64::from(zd)], pow, unc);
        let m = self.known_movement();
        p.vel = [p.vel[0] + m[0], p.vel[1] + m[1], p.vel[2] + m[2]];
    }

    /// Inventory slot of hand `hand` (0 main, 1 off hand).
    pub(crate) fn hand_slot(&self, hand: i32) -> usize {
        if hand == 0 { 36 + self.held as usize } else { crate::player::OFF_HAND_SLOT }
    }

    /// Something in the main hand or the off hand: sneaking then, a click on a block leaves the
    /// block alone (no menu opened, no block reaction), whichever hand clicks.
    pub(crate) fn either_hand_holds_something(&self) -> bool {
        self.slots[self.hand_slot(0)].is_some() || self.slots[self.hand_slot(1)].is_some()
    }

    pub(crate) fn infinite_materials(&self) -> bool {
        self.game_mode == 1
    }

    /// `use_item` of throwing items; true if the item is handled here.
    pub(crate) fn proj_use_item(&mut self, hand: i32) -> bool {
        if self.game_mode == 3 || self.life.vit.dead {
            return false;
        }
        let slot = self.hand_slot(hand);
        let Some(s) = self.slots[slot].clone() else { return false };
        let id = s.id.trim_start_matches("minecraft:").to_owned();
        // Blank map (S8, `maps.rs`).
        if id == "map" {
            if !self.on_cooldown(&s) && self.empty_map_use(slot) {
                self.mobs.interaction_swing = InteractSwing::Predicted;
                self.s8_used(&s.id); // S9
            }
            return true;
        }
        // G5-F10: Eye of Ender thrown towards the located structure.
        if id == "ender_eye" {
            return self.on_cooldown(&s) || self.ender_eye_use(hand);
        }
        let handled = matches!(
            id.as_str(),
            "bow"
                | "crossbow"
                | "trident"
                | "snowball"
                | "ice_ball"
                | "egg"
                | "blue_egg"
                | "brown_egg"
                | "ender_pearl"
                | "splash_potion"
                | "lingering_potion"
                | "experience_bottle"
                | "firework_rocket"
                | "fishing_rod"
                | "wind_charge"
        );
        if !handled {
            return false;
        }
        if self.on_cooldown(&s) {
            return true;
        }
        let used = match id.as_str() {
            "bow" => self.bow_use(hand, &s),
            "crossbow" => self.crossbow_use(hand, &s),
            "trident" => self.trident_use(hand, &s),
            "fishing_rod" => self.fishing_rod_use(hand),
            "firework_rocket" => self.firework_use(hand),
            "wind_charge" => self.wind_charge_use(hand, &s), // F14
            _ => self.proj_throw(hand, &s),
        };
        // Bow, crossbow and trident have a use that lasts: their "used" statistic, remainder and
        // cooldown come with a successful release (`proj_release`), never at the start.
        if used && !matches!(id.as_str(), "bow" | "crossbow" | "trident") {
            // An instant use: the stack's remainder and cooldown, read before the throw.
            self.mobs.interaction_swing = InteractSwing::Predicted;
            self.apply_after_use_effects(slot, &s);
            self.s8_used(&s.id);
        }
        self.broadcast_menus();
        true
    }

    /// Click of a rocket or a map on a block; true when the item was used (a map refused by the
    /// banner is not, and does nothing else).
    pub(crate) fn proj_use_on(&mut self, hand: i32, pos: [i32; 3], face: usize, at: [f32; 3]) -> bool {
        let slot = self.hand_slot(hand);
        let Some(s) = self.slots[slot].clone() else { return false };
        // Adventure: use on the block goes through `can_place_on` (refusal handled further on).
        if self.game_mode == 2 && !self.adventure_can_place_on(Some(&s), pos) {
            return false;
        }
        let map = crate::maps::is_map_item(&s.id);
        if !map && (s.id != "minecraft:firework_rocket" || self.proj_player.fall_flying) {
            return false;
        }
        // On cooldown, the item does nothing on the block either.
        if self.on_cooldown(&s) {
            return false;
        }
        if map {
            let used = self.map_use_on_banner(slot, pos);
            if used == crate::maps::BannerUse::Done {
                self.award_stat("minecraft:used", &s.id, 1);
                self.apply_after_use_effects(slot, &s);
            }
            return used == crate::maps::BannerUse::Done;
        }
        let d = super::physics::FACES[face.min(5)];
        let c = [
            f64::from(pos[0]) + f64::from(at[0]),
            f64::from(pos[1]) + f64::from(at[1]),
            f64::from(pos[2]) + f64::from(at[2]),
        ];
        let at = [c[0] + f64::from(d[0]) * 0.15, c[1] + f64::from(d[1]) * 0.15, c[2] + f64::from(d[2]) * 0.15];
        let mut one = s.clone();
        one.count = 1;
        let p = self.new_firework(at, one, Some(self.uuid), false);
        self.proj_spawn(p, &s);
        // Creative: the stack count is given back after use on a block.
        if self.game_mode != 1
            && let Some(st) = &mut self.slots[slot]
        {
            st.count -= 1;
            if st.count <= 0 {
                self.slots[slot] = None;
            }
        }
        self.award_stat("minecraft:used", &s.id, 1);
        // The stack's remainder and cooldown, as it was before the use.
        self.apply_after_use_effects(slot, &s);
        self.broadcast_menus();
        true
    }

    // ---------- Cooldowns ----------

    fn cooldown_group(&self, s: &Stack) -> Option<(String, i32)> {
        let c = component(s, "minecraft:use_cooldown")
            .map(|n| {
                let secs = n.get("seconds").and_then(crate::mobs::mob::f64_of).unwrap_or(0.0);
                (secs, n.get("cooldown_group").and_then(Nbt::as_str).map(str::to_owned))
            })
            .or_else(|| {
                let v = self.life.items.default_component(s, "minecraft:use_cooldown")?;
                Some((v["seconds"].as_f64().unwrap_or(0.0), v["cooldown_group"].as_str().map(str::to_owned)))
            })?;
        let ticks = (c.0 * 20.0) as i32;
        (ticks > 0).then(|| (c.1.unwrap_or_else(|| s.id.clone()), ticks))
    }

    pub(crate) fn on_cooldown(&self, s: &Stack) -> bool {
        let group = self.cooldown_group(s).map_or_else(|| s.id.clone(), |g| g.0);
        let now = self.proj_player.ticks;
        self.proj_player.cooldowns.iter().any(|(g, _, end)| *g == group && *end > now)
    }

    pub(crate) fn apply_use_cooldown(&mut self, s: &Stack) {
        if let Some((g, t)) = self.cooldown_group(s) {
            self.add_cooldown(&g, t);
        }
    }

    pub(crate) fn add_cooldown(&mut self, group: &str, ticks: i32) {
        let now = self.proj_player.ticks;
        self.proj_player.cooldowns.retain(|c| c.0 != group);
        self.proj_player.cooldowns.push((group.to_owned(), now, now + ticks));
        // `cooldown` packet to the player (veil on the client's slots).
        let _ = self.send(rc_client::Event::Cooldown { group: group.to_owned(), ticks });
    }

    // ---------- Bow ----------

    /// Projectile available for a weapon: inventory slot.
    fn find_ammo(&self, weapon: &Stack) -> Option<(Option<usize>, Stack)> {
        let crossbow = weapon.id == "minecraft:crossbow";
        let is_arrow = |s: &Stack| self.life.items.has_tag("minecraft:arrows", &s.id);
        let held_ok = |s: &Stack| is_arrow(s) || (crossbow && s.id == "minecraft:firework_rocket");
        for slot in [45, 36 + self.held as usize] {
            if let Some(s) = &self.slots[slot]
                && held_ok(s)
            {
                return Some((Some(slot), s.clone()));
            }
        }
        // The whole inventory: hotbar, bag, then feet, legs, chest, head, off hand, body and saddle.
        for slot in (36..45).chain(9..36).chain([8, 7, 6, 5, 45, BODY_SLOT, SADDLE_SLOT]) {
            if let Some(s) = &self.slots[slot]
                && is_arrow(s)
            {
                return Some((Some(slot), s.clone()));
            }
        }
        self.infinite_materials().then(|| (None, Stack { id: "minecraft:arrow".into(), count: 1, components: None }))
    }

    fn bow_use(&mut self, hand: i32, w: &Stack) -> bool {
        if !self.infinite_materials() && self.find_ammo(w).is_none() {
            return false;
        }
        self.start_using(hand, USE_DURATION);
        true
    }

    /// `draw`: projectiles taken (multishot: free copies beyond the first).
    fn draw(&mut self, weapon: &Stack, ammo_slot: Option<usize>, ammo: &Stack) -> Vec<Stack> {
        let n = self.ench_value(
            weapon,
            "minecraft:projectile_count",
            1.0,
            &super::ench::Ctx { tool: Some(weapon), ..Default::default() },
        ) as i32;
        let mut out = Vec::new();
        for i in 0..n.max(1) {
            let force_inf = i > 0;
            let use_n = if !force_inf && !self.infinite_materials() {
                let ctx = super::ench::Ctx { tool: Some(ammo), ..Default::default() };
                self.ench_value(weapon, "minecraft:ammo_use", 1.0, &ctx) as i32
            } else {
                0
            };
            let have = ammo_slot.and_then(|s| self.slots[s].as_ref()).map_or(ammo.count, |s| s.count);
            if use_n > have {
                continue;
            }
            if use_n == 0 {
                let mut c = ammo.clone();
                c.count = 1;
                set_component(&mut c, "minecraft:intangible_projectile", Nbt::Compound(Vec::new()));
                out.push(c);
                continue;
            }
            let mut used = ammo.clone();
            used.count = use_n;
            if let Some(s) = ammo_slot
                && let Some(st) = &mut self.slots[s]
            {
                st.count -= use_n;
                if st.count <= 0 {
                    self.slots[s] = None;
                }
            }
            out.push(used);
        }
        out
    }

    /// Item release (packet "release use"); true if handled.
    pub(crate) fn proj_release(&mut self) -> bool {
        let Some((hand, left)) = self.life.vit.using else { return false };
        let slot = self.hand_slot(hand);
        let Some(w) = self.slots[slot].clone() else { return false };
        // Another item took the place of the one in use since the last tick: its use ends without
        // a release (the time counted is the other item's).
        if w.id != self.life.vit.use_item {
            return false;
        }
        let held = USE_DURATION - left;
        let released = match w.id.as_str() {
            "minecraft:bow" => self.bow_release(hand, &w, held),
            "minecraft:trident" => self.trident_release(hand, &w, held),
            // The crossbow loads while in use; its release only counts once fully charged.
            "minecraft:crossbow" => held >= self.charge_duration(&w) && Self::is_charged(&w),
            _ => return false,
        };
        if released {
            // A successful release ends the use: remainder and cooldown of the stack before it.
            self.apply_after_use_effects(slot, &w);
        }
        self.use_stack_emptied(slot); // thrown trident only: the end does not vibrate
        self.stop_using();
        self.broadcast_menus();
        true
    }

    /// Shot of a drawn bow; true when the release succeeds (ammunition, drawn long enough).
    fn bow_release(&mut self, hand: i32, w: &Stack, held: i32) -> bool {
        let Some((slot, ammo)) = self.find_ammo(w) else { return false };
        let pow = bow_power(held);
        if pow < 0.1 {
            return false;
        }
        let drawn = self.draw(w, slot, &ammo);
        if !drawn.is_empty() {
            self.weapon_shoot(hand, w, drawn, pow * 3.0, 1.0, pow == 1.0);
        }
        let pitch = 1.0 / (self.life.rng.next_float() * 0.4 + 1.2) + pow * 0.5;
        self.play_sound("minecraft:entity.arrow.shoot", 7, self.pos, 1.0, pitch);
        self.s8_used(&w.id); // S9
        true
    }

    /// Arrow created by the player (the creation of an item's arrow + the base arrow constructor):
    /// author the player, pickup allowed.
    fn create_arrow(&mut self, ammo: &Stack, weapon: Option<&Stack>) -> Proj {
        let pos = [self.pos[0], self.player_eye_y() - f64::from(0.1f32), self.pos[2]];
        let mut p = self.new_arrow(pos, ammo, weapon);
        p.owner = Some(self.uuid);
        if p.pickup == Pickup::Disallowed {
            p.pickup = Pickup::Allowed;
        }
        p
    }

    /// New arrow at `pos` (picked-up stack, weapon, piercing, colour), without an author: common to the
    /// player and the mobs (`mobs/arrows.rs`, `mobs/illagers/crossbow.rs`).
    pub(crate) fn new_arrow(&mut self, pos: [f64; 3], ammo: &Stack, weapon: Option<&Stack>) -> Proj {
        let kind = if ammo.id == "minecraft:spectral_arrow" { PKind::SpectralArrow } else { PKind::Arrow };
        let id = self.proj_new_id();
        let mut pick = ammo.clone();
        pick.count = 1;
        let mut p = Proj::new(kind, id, pos, pick.clone());
        if component(&pick, "minecraft:intangible_projectile").is_some() {
            remove_component(&mut p.item, "minecraft:intangible_projectile");
            p.pickup = Pickup::CreativeOnly;
        }
        if let Some(w) = weapon {
            p.weapon = Some(w.clone());
            let ctx = super::ench::Ctx { tool: Some(&p.item), ..Default::default() };
            let pierce = self.ench_value(w, "minecraft:projectile_piercing", 0.0, &ctx) as i32;
            if pierce > 0 {
                p.pierce = pierce.clamp(0, 127) as u8;
            }
        }
        if kind == PKind::Arrow {
            p.set_meta(11, Meta::Int(super::hits::arrow_color(&p.item)));
        }
        p
    }

    /// Fan of the multishot, wear per projectile.
    fn weapon_shoot(&mut self, hand: i32, w: &Stack, list: Vec<Stack>, power: f32, unc: f32, crit: bool) {
        let max_angle = self.ench_value(
            w,
            "minecraft:projectile_spread",
            0.0,
            &super::ench::Ctx { tool: Some(w), ..Default::default() },
        );
        let n = list.len();
        let step = if n == 1 { 0.0 } else { 2.0 * max_angle / (n - 1) as f32 };
        let offset = ((n - 1) % 2) as f32 * step / 2.0;
        let mut dir = 1.0f32;
        let crossbow = w.id == "minecraft:crossbow";
        let slot = self.hand_slot(hand);
        for (i, ammo) in list.into_iter().enumerate() {
            let angle = offset + dir * i.div_ceil(2) as f32 * step;
            dir = -dir;
            let mut p = if crossbow && ammo.id == "minecraft:firework_rocket" {
                let pos = [self.pos[0], self.player_eye_y() - f64::from(0.15f32), self.pos[2]];
                self.new_firework(pos, ammo.clone(), Some(self.uuid), true)
            } else {
                let mut a = self.create_arrow(&ammo, Some(w));
                if crit {
                    a.crit = true;
                }
                if crossbow {
                    a.hit_sound = "minecraft:item.crossbow.hit";
                }
                a
            };
            if crossbow {
                let view = view_vector(self.pitch, self.yaw);
                let up = view_vector(self.pitch - 90.0, self.yaw);
                let shot = rotate_axis(view, angle * RAD, up);
                p.shoot(shot.map(f64::from), power, unc);
                let pitch = if i == 0 {
                    1.0
                } else {
                    let high = (i & 1) == 1;
                    1.0 / (self.life.rng.next_float() * 0.5 + 1.8) + if high { 0.63 } else { 0.43 }
                };
                self.play_sound("minecraft:item.crossbow.shoot", 7, self.pos, 1.0, pitch);
            } else {
                self.shoot_from_player(&mut p, self.pitch, self.yaw + angle, 0.0, power, unc);
            }
            self.proj_spawn(p, &ammo);
            let wear = if crossbow && ammo.id == "minecraft:firework_rocket" { 3 } else { 1 };
            self.hurt_item(slot, wear);
            if self.slots[slot].is_none() {
                break;
            }
        }
    }

    /// Addition, then spawn effects (flame) of the stack and of
    /// the weapon.
    pub(crate) fn proj_spawn(&mut self, mut p: Proj, pickup: &Stack) {
        self.projectile_spawned_effects(&mut p, pickup);
        if let Some(w) = p.weapon.clone()
            && w.id != pickup.id
        {
            self.projectile_spawned_effects(&mut p, &w);
        }
        self.proj_add(p);
    }

    // ---------- Crossbow ----------

    pub(crate) fn charged(s: &Stack) -> Vec<Stack> {
        component(s, "minecraft:charged_projectiles")
            .map(|n| crate::nbtio::list(Some(n)).iter().filter_map(Stack::from_nbt).collect())
            .unwrap_or_default()
    }

    /// Whether `charged` would find a projectile, told without building any.
    fn is_charged(s: &Stack) -> bool {
        crate::nbtio::list(component(s, "minecraft:charged_projectiles"))
            .iter()
            .any(|v| Stack::decodes_to(v, None) == Some(false))
    }

    fn crossbow_use(&mut self, hand: i32, w: &Stack) -> bool {
        let charged = Self::charged(w);
        if !charged.is_empty() {
            let power = if charged.iter().any(|s| s.id == "minecraft:firework_rocket") { 1.6 } else { 3.15 };
            let slot = self.hand_slot(hand);
            if let Some(st) = &mut self.slots[slot] {
                remove_component(st, "minecraft:charged_projectiles");
            }
            let weapon = self.slots[slot].clone().unwrap_or_else(|| w.clone());
            self.weapon_shoot(hand, &weapon, charged, power, 1.0, true);
            self.s8_shot_crossbow(&weapon); // S9
            self.s8_used(&weapon.id);
            return true;
        }
        if self.find_ammo(w).is_some() {
            self.proj_player.xbow_sounds = (false, false);
            self.start_using(hand, USE_DURATION);
            return true;
        }
        false
    }

    /// Charge duration of the crossbow `w` (1.25 s modified by its enchantments).
    pub(crate) fn charge_duration(&self, w: &Stack) -> i32 {
        let d = self.ench_value(w, "minecraft:crossbow_charge_time", 1.25, &super::ench::Ctx::default());
        (d.max(0.0) * 20.0).floor() as i32
    }

    /// Loading sound `part` ("start", "mid", "end") of the crossbow `w`: that of its enchantments, which
    /// may leave one out, otherwise `default`.
    pub(crate) fn charging_sound(&self, w: &Stack, part: &str, default: &str) -> Option<String> {
        match self.ench_highest(w, "minecraft:crossbow_charging_sounds") {
            Some(v) => v[part].as_str().map(str::to_owned),
            None => Some(default.to_owned()),
        }
    }

    /// Use tick of the items in use (crossbow: sounds and loading).
    pub(crate) fn proj_use_tick(&mut self) {
        let Some((hand, left)) = self.life.vit.using else { return };
        let slot = self.hand_slot(hand);
        // Read in place: a bow, and most ticks of a crossbow, have nothing to start here.
        let Some(w) = self.slots[slot].as_ref().filter(|w| w.id == "minecraft:crossbow") else { return };
        let pct = (USE_DURATION - left) as f32 / self.charge_duration(w).max(1) as f32;
        if pct < 0.2 {
            self.proj_player.xbow_sounds = (false, false);
        }
        let played = self.proj_player.xbow_sounds;
        let (start, middle) = (pct >= 0.2 && !played.0, pct >= 0.5 && !played.1);
        let load = pct >= 1.0 && !Self::is_charged(w);
        if !(start || middle || load) {
            return;
        }
        let w = w.clone();
        if start {
            self.proj_player.xbow_sounds.0 = true;
            if let Some(s) = self.charging_sound(&w, "start", "minecraft:item.crossbow.loading_start") {
                self.play_sound(&s, 7, self.pos, 0.5, 1.0);
            }
        }
        if middle {
            self.proj_player.xbow_sounds.1 = true;
            if let Some(s) = self.charging_sound(&w, "mid", "minecraft:item.crossbow.loading_middle") {
                self.play_sound(&s, 7, self.pos, 0.5, 1.0);
            }
        }
        if load
            && let Some((aslot, ammo)) = self.find_ammo(&w)
        {
            let drawn = self.draw(&w, aslot, &ammo);
            if !drawn.is_empty() {
                let list = Nbt::List(drawn.iter().map(|s| s.to_nbt(None)).collect());
                if let Some(st) = &mut self.slots[slot] {
                    set_component(st, "minecraft:charged_projectiles", list);
                }
                if let Some(s) = self.charging_sound(&w, "end", "minecraft:item.crossbow.loading_end") {
                    let pitch = 1.0 / (self.life.rng.next_float() * 0.5 + 1.0) + 0.2;
                    self.play_sound(&s, 7, self.pos, 1.0, pitch);
                }
                self.broadcast_menus();
            }
        }
    }

    // ---------- Trident ----------

    fn next_damage_breaks(&self, s: &Stack) -> bool {
        self.life.items.damageable(s) && self.life.items.damage(s) + 1 >= self.life.items.max_damage(s)
    }

    fn riptide(&self, s: &Stack) -> f32 {
        self.ench_value(s, "minecraft:trident_spin_attack_strength", 0.0, &super::ench::Ctx::default())
    }

    /// Player in water or under rain.
    fn player_wet(&self) -> bool {
        // G6-F12: same test as the conduit (box touching water, rain at the top of the box).
        self.player_in_water_or_rain()
    }

    fn trident_use(&mut self, hand: i32, s: &Stack) -> bool {
        if self.next_damage_breaks(s) || (self.riptide(s) > 0.0 && !self.player_wet()) {
            return false;
        }
        self.start_using(hand, USE_DURATION);
        true
    }

    /// Throw or impulse of a trident; true when the release succeeds.
    fn trident_release(&mut self, hand: i32, s: &Stack, held: i32) -> bool {
        if held < 10 {
            return false;
        }
        let r = self.riptide(s);
        let riding = self.player_riding_any();
        if r > 0.0 && !(self.player_wet() && !riding) {
            return false;
        }
        if self.next_damage_breaks(s) {
            return false;
        }
        let sound = self
            .ench_highest(s, "minecraft:trident_sound")
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "minecraft:item.trident.throw".to_owned());
        let slot = self.hand_slot(hand);
        // Damage without breaking.
        if self.game_mode != 1
            && let Some(st) = self.slots[slot].clone()
        {
            self.hurt_item(slot, 1);
            if self.slots[slot].is_none() {
                self.slots[slot] = Some(st);
            }
        }
        if r == 0.0 {
            let Some(mut thrown) = self.slots[slot].clone() else { return false };
            thrown.count = 1;
            if !self.infinite_materials()
                && let Some(st) = &mut self.slots[slot]
            {
                st.count -= 1;
                if st.count <= 0 {
                    self.slots[slot] = None;
                }
            }
            let id = self.proj_new_id();
            let pos = [self.pos[0], self.player_eye_y() - f64::from(0.1f32), self.pos[2]];
            let mut p = Proj::new(PKind::Trident, id, pos, thrown.clone());
            p.owner = Some(self.uuid);
            p.pickup = if self.infinite_materials() { Pickup::CreativeOnly } else { Pickup::Allowed };
            let ctx = super::ench::Ctx { this: Some("minecraft:trident"), ..Default::default() };
            p.loyalty =
                self.ench_value(&thrown, "minecraft:trident_return_acceleration", 0.0, &ctx).clamp(0.0, 127.0) as u8;
            p.set_meta(11, Meta::Byte(p.loyalty as i8));
            p.set_meta(12, Meta::Bool(crate::mobs::aquatic::trident::glints(&self.life.items, &thrown)));
            self.shoot_from_player(&mut p, self.pitch, self.yaw, 0.0, 2.5, 1.0);
            let at = p.pos;
            self.proj_spawn(p, &thrown);
            self.play_sound(&sound, 7, at, 1.0, 1.0);
            self.s8_used(&s.id); // S9
            return true;
        }
        self.s8_used(&s.id); // S9
        // Impulse: the client pushes the player; the server does the same to the velocity it keeps,
        // without sending it, and arms the spin attack.
        self.player_push(rc_physics::riptide_push(self.yaw, self.pitch, r));
        self.proj_player.spin = 20;
        self.proj_player.spin_damage = 8.0;
        self.proj_player.spin_item = self.slots[slot].clone();
        self.proj_player.spin_slot = slot;
        crate::mobs::surface::parrot::remove_from_shoulders(self);
        // From the ground, both sides first lift the player: its next movement packet then tells
        // the impulse alone, and leaves a ground already left (no jump counted).
        if self.on_ground {
            self.pos[1] += self.player_carried([0.0, f64::from(1.199_999_9_f32), 0.0])[1];
            self.on_ground = false;
        }
        self.send_living_flags();
        self.play_sound(&sound, 7, self.pos, 1.0, 1.0);
        true
    }

    /// Living flags of the player (data 8): uses an item (1), off hand (2),
    /// spin attack (4).
    fn living_flags(&self) -> i8 {
        living_flags_of(&self.life.vit, &self.proj_player)
    }

    /// Sends the living flags of the player.
    pub(crate) fn send_living_flags(&mut self) {
        let f = self.living_flags();
        self.proj_player.flags_sent = f;
        let _ = self.send(rc_client::Event::Entity(rc_client::EntityEvent::Data {
            id: self.player_id,
            values: vec![(8, Meta::Byte(f))],
        }));
    }

    /// End of tick: sends the flags again if they changed. A use stopped by the server
    /// (shield disarmed, meal finished…) thus also stops the one the client predicts.
    pub(crate) fn sync_living_flags(&mut self) {
        if self.living_flags() != self.proj_player.flags_sent {
            self.send_living_flags();
        }
    }

    /// What the obstacles leave of a movement `d` of the player from where it stands.
    fn player_carried(&self, d: [f64; 3]) -> [f64; 3] {
        let world = self.world_for_room(self.room_for_player());
        rc_physics::collide::resolve(&world, &self.player_aabb(), d, self.on_ground, 0.6)
    }

    /// The zone the spinning player sweeps this tick: from where it stands, carried by its
    /// velocity up to the obstacles. The game's server slows the impulse down by itself, at the
    /// rate of the player's client: that velocity is the last movement received.
    fn spin_swept_box(&self) -> rc_physics::Aabb {
        let b = self.player_aabb();
        let d = self.player_carried(self.proj_player.known_move);
        b.union(&b.offset(d[0], d[1], d[2]))
    }

    /// A living entity of the player's world in `area`: a mob (dying ones too), an armor stand or
    /// a mannequin, another player.
    fn spin_target(&self, area: &rc_physics::Aabb) -> Option<i32> {
        use crate::decoration::DKind;
        let mob = self.mobs.list.iter().find(|m| !m.removed && m.touches(area)).map(|m| m.id);
        mob.or_else(|| {
            let living = |k: DKind| matches!(k, DKind::Stand | DKind::Mannequin);
            self.deco_touching(area, false).into_iter().find(|d| living(d.1)).map(|d| d.0)
        })
        .or_else(|| {
            self.lan_others_here()
                .find(|c| !c.vit.dead && c.game_mode != 3 && crate::mobs::guest_box(c).intersects(area))
                .map(|c| c.player_id)
        })
    }

    /// Inventory slot of the stack a landed hit wears: during a spin attack the trident that
    /// launched it, in the slot it was released from or where it was moved since (`None`: no longer
    /// carried); otherwise the main hand.
    pub(crate) fn hit_wear_slot(&self) -> Option<usize> {
        let spinning = self.proj_player.spin_item.as_ref().filter(|_| self.proj_player.spin > 0);
        let Some(item) = spinning else { return Some(self.hand_slot(0)) };
        let from = self.proj_player.spin_slot;
        if self.slots[from].as_ref().is_some_and(|s| s.id == item.id) {
            return Some(from);
        }
        self.slots.iter().position(|s| s.as_ref() == Some(item))
    }

    /// Spin attack: the first living entity in the zone swept this tick takes the player's full
    /// melee hit (base damage of the impulse, its trident as the weapon: type, charge,
    /// enchantments, after-hit effects); the attack stops at the first hit, against a wall with
    /// nobody touched, or after 20 ticks.
    pub(crate) fn spin_attack_tick(&mut self) {
        if self.proj_player.spin <= 0 {
            return;
        }
        let area = self.spin_swept_box();
        if let Some(id) = self.spin_target(&area) {
            if let Some(i) = self.mob_index(id) {
                if let Some(mut m) = self.mobs.list.take(i) {
                    self.player_attack_mob(&mut m);
                    self.mobs.list.put(i, m);
                }
            } else if !self.deco_attacked(id) {
                self.player_attack(id); // another player, within the rules of a hit between players
            }
            self.proj_player.spin = 0;
            self.mobs.player_vel = self.mobs.player_vel.map(|v| v * -0.2);
        } else if self.proj_player.horizontal_collision && !self.spin_box_holds_an_entity(&area) {
            // Against a wall (as the client reports it) with nothing at all touched: the spin
            // ends. Any entity in the zone (a ground item, a stuck arrow, a frame) keeps it going,
            // as in the game.
            self.proj_player.spin = 0;
        } else {
            self.proj_player.spin -= 1;
        }
        if self.proj_player.spin == 0 {
            self.proj_player.spin_item = None;
            self.send_living_flags();
        }
    }

    /// True when an entity other than the spinning player, of any family and not a spectator,
    /// touches `area`: mobs, ground items, orbs, projectiles, falling blocks,
    /// minecarts and boats, decorations, the other players.
    fn spin_box_holds_an_entity(&self, area: &rc_physics::Aabb) -> bool {
        // The count below includes the player itself whenever it is not a spectator.
        let own = usize::from(self.game_mode != 3);
        self.entities_in(area, false, None, false) > own
            || !self.deco_touching(area, false).is_empty()
            || self.lan_others_here().any(|c| c.game_mode != 3 && crate::mobs::guest_box(c).intersects(area))
    }

    // ---------- Thrown items ----------

    fn proj_throw(&mut self, hand: i32, s: &Stack) -> bool {
        let (kind, sound, cat, y_off, pow) = match s.id.trim_start_matches("minecraft:") {
            "snowball" => (PKind::Snowball, "minecraft:entity.snowball.throw", 6, 0.0, 1.5),
            "ice_ball" => (PKind::IceBall, "minecraft:entity.ice_ball.throw", 7, 0.0, 1.5),
            "egg" | "blue_egg" | "brown_egg" => (PKind::Egg, "minecraft:entity.egg.throw", 7, 0.0, 1.5),
            "ender_pearl" => (PKind::EnderPearl, "minecraft:entity.ender_pearl.throw", 6, 0.0, 1.5),
            "splash_potion" => (PKind::SplashPotion, "minecraft:entity.splash_potion.throw", 7, -20.0, 0.5),
            "lingering_potion" => (PKind::LingeringPotion, "minecraft:entity.lingering_potion.throw", 6, -20.0, 0.5),
            "experience_bottle" => (PKind::XpBottle, "minecraft:entity.experience_bottle.throw", 6, -20.0, 0.7),
            _ => return false,
        };
        let pitch = 0.4 / (self.life.rng.next_float() * 0.4 + 0.8);
        self.play_sound(sound, cat, self.pos, 0.5, pitch);
        let id = self.proj_new_id();
        let pos = [self.pos[0], self.player_eye_y() - f64::from(0.1f32), self.pos[2]];
        let mut one = s.clone();
        one.count = 1;
        let mut p = Proj::new(kind, id, pos, one.clone());
        p.owner = Some(self.uuid);
        let net = self.net(Some(&one));
        p.set_meta(8, Meta::Item(net));
        self.shoot_from_player(&mut p, self.pitch, self.yaw, y_off, pow, 1.0);
        self.proj_spawn(p, &one);
        let slot = self.hand_slot(hand);
        if !self.infinite_materials()
            && let Some(st) = &mut self.slots[slot]
        {
            st.count -= 1;
            if st.count <= 0 {
                self.slots[slot] = None;
            }
        }
        true
    }

    // ---------- Rockets ----------

    /// New rocket.
    pub(crate) fn new_firework(&mut self, pos: [f64; 3], item: Stack, owner: Option<u128>, at_angle: bool) -> Proj {
        let id = self.proj_new_id();
        let mut p = Proj::new(PKind::Firework, id, pos, item.clone());
        p.owner = owner;
        p.vel = [p.rng.triangle(0.0, 0.002297), 0.05, p.rng.triangle(0.0, 0.002297)];
        let flights = 1 + flight_duration(&item);
        p.fw_lifetime = 10 * flights + p.rng.next_int_bound(6) + p.rng.next_int_bound(7);
        p.at_angle = at_angle;
        let net = self.net(Some(&item));
        p.set_meta(8, Meta::Item(net));
        p.set_meta(10, Meta::Bool(at_angle));
        p
    }

    /// Rocket used while gliding: attached to the player, whose leads all break.
    fn firework_use(&mut self, hand: i32) -> bool {
        if !self.proj_player.fall_flying {
            return false;
        }
        let slot = self.hand_slot(hand);
        let Some(s) = self.slots[slot].clone() else { return false };
        self.break_leads_held_by_player();
        let mut one = s.clone();
        one.count = 1;
        let mut p = self.new_firework(self.pos, one, Some(self.uuid), false);
        p.attached = Some(Ent::Player);
        p.set_meta(9, Meta::OptionalInt(Some(self.player_id)));
        self.proj_spawn(p, &s);
        if !self.infinite_materials()
            && let Some(st) = &mut self.slots[slot]
        {
            st.count -= 1;
            if st.count <= 0 {
                self.slots[slot] = None;
            }
        }
        true
    }

    // ---------- Elytra ----------

    /// `START_FALL_FLYING`: glide if the player can glide (glider worn, in the air).
    pub(crate) fn start_fall_flying(&mut self) {
        let can = !self.proj_player.fall_flying && !self.player_in_liquid() && self.player_can_glide().is_some();
        // Refusal: a flight in progress ends, and the official server switches the flag off then
        // on again so that the client predicting the glide receives the current value.
        if !can {
            self.life.fx.resend_flags = true;
            if self.lan.is_some() {
                self.entity_data.borrow_mut().tell_flags_again();
            }
        }
        self.proj_player.fall_flying = can;
        self.proj_player.glide_blocked = [false; 2];
        if can {
            self.proj_player.fall_fly_ticks = 0;
        }
    }

    /// Player touching water or lava.
    fn player_in_liquid(&self) -> bool {
        let (water, lava, _) = self.player_fluids();
        water > 0.0 || lava > 0.0
    }

    /// Slot of the glider the player can glide with now: in the air, out of creative flight, riding
    /// nothing, without Levitation. Checked at the start and at every tick of a flight.
    fn player_can_glide(&self) -> Option<usize> {
        if self.on_ground || self.flying || self.player_riding_any() || self.life.fx.has("minecraft:levitation") {
            return None;
        }
        self.glider_slot()
    }

    /// Slot carrying a usable glider: an item that goes there, not about to break.
    fn glider_slot(&self) -> Option<usize> {
        // Presence only, nothing built: read at every tick of a flight.
        let glider = |s: &Stack| {
            component(s, "minecraft:glider").is_some()
                || component(s, "!minecraft:glider").is_none()
                    && !self.life.items.defaults(&s.id)["minecraft:glider"].is_null()
        };
        let worn = crate::attrs::SLOTS.iter().enumerate().find(|&(k, slot)| {
            self.equip_stack(k)
                .is_some_and(|s| glider(s) && self.stack_equips_to(s, slot) && !self.next_damage_breaks(s))
        });
        worn.map(|(k, _)| crate::player::equipment_slot(self.held, k))
    }

    /// Gliding: fall bounded, vibration at the 10th tick of the flight and every 10 ticks, glider
    /// wear at the 20th and every 20 ticks, end when the player can no longer glide, then the
    /// movement.
    pub(crate) fn fall_flying_tick(&mut self) {
        if !self.proj_player.fall_flying {
            return;
        }
        // Not falling fast (0.5 per tick): the distance comes back to 1, however high the flight
        // started; also on the tick that ends it.
        if self.proj_player.known_move[1] > -0.5 && self.life.vit.fall > 1.0 {
            self.life.vit.fall = 1.0;
        }
        let Some(slot) = self.player_can_glide() else {
            self.proj_player.fall_flying = false;
            return;
        };
        self.proj_player.fall_fly_ticks += 1;
        let t = self.proj_player.fall_fly_ticks;
        if t % 10 == 0 {
            if (t / 10) % 2 == 0 {
                self.hurt_item(slot, 1);
                self.broadcast_menus();
            }
            let pos = self.pos;
            self.game_event_at("minecraft:elytra_glide", pos, Some(Ent::Player));
        }
        self.glide_move();
    }

    /// The movement of a gliding tick, which only the server judges: nothing in a liquid (the
    /// player swims), the end of the flight in a climbable block, otherwise a wall hurts for the
    /// horizontal speed it takes away (10 per block per tick, minus 3), without a sound for the
    /// player itself. The game's server works out its own velocity for the player; here it is the
    /// client's last movement, less the axes the previous tick already stopped against a wall.
    fn glide_move(&mut self) {
        if self.player_in_liquid() {
            return;
        }
        if self.player_on_climbable() {
            self.proj_player.fall_flying = false;
            return;
        }
        let stopped = std::mem::take(&mut self.proj_player.glide_blocked);
        let k = self.proj_player.known_move;
        let last = [if stopped[0] { 0.0 } else { k[0] }, k[1], if stopped[1] { 0.0 } else { k[2] }];
        let gravity = self.player_attribute("minecraft:gravity");
        let slow = last[1] <= 0.0 && self.life.fx.has("minecraft:slow_falling");
        let gravity = if slow { gravity.min(0.01) } else { gravity };
        let v = rc_physics::glide_velocity(last, self.yaw, self.pitch, gravity);
        let world = self.world_for_room(self.room_for_player());
        let step = self.player_attribute("minecraft:step_height");
        let got = rc_physics::collide::resolve(&world, &self.player_aabb(), v, false, step);
        let blocked = [0, 2].map(|a| (got[a] - v[a]).abs() >= f64::from(1.0e-5f32));
        self.proj_player.glide_blocked = blocked;
        if blocked == [false; 2] {
            return;
        }
        let left = (if blocked[0] { 0.0 } else { v[0] }).hypot(if blocked[1] { 0.0 } else { v[2] });
        let damage = ((last[0].hypot(last[2]) - left) * 10.0 - 3.0) as f32;
        if damage > 0.0 {
            self.player_fall_damage_sound(f64::from(damage.trunc()));
            self.hurt("minecraft:fly_into_wall", damage);
        }
    }
}
