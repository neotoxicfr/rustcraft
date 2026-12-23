//! Use of minecarts: right click (mounting, chest, hopper, furnace fuel), hits and
//! breaking, contents dropped, menus, loot, passengers
//! (player and mobs), dismounting, placing on a rail.

use rc_client::Event;
use rc_data::PropKey;
use smallvec::SmallVec;

use super::{CKind, Cart, SEAT};
use crate::menus::Menu;
use crate::mobs::brains::InteractSwing;
use crate::mobs::mob::{Ent, Mob, Passenger, add_player_passenger};
use crate::mobs::recent::vibration::Src;
use crate::player::Stack;
use crate::server::Server;

/// Clockwise rotation of a horizontal direction.
fn clockwise(d: [i32; 2]) -> [i32; 2] {
    [-d[1], d[0]]
}

/// The dismount offsets according to the direction.
pub(crate) fn offsets_for(fwd: [i32; 2]) -> [[i32; 2]; 8] {
    let right = clockwise(fwd);
    let left = [-right[0], -right[1]];
    let back = [-fwd[0], -fwd[1]];
    [
        right,
        left,
        [back[0] + right[0], back[1] + right[1]],
        [back[0] + left[0], back[1] + left[1]],
        [fwd[0] + right[0], fwd[1] + right[1]],
        [fwd[0] + left[0], fwd[1] + left[1]],
        back,
        fwd,
    ]
}

impl Server {
    // ---------- Right click ----------

    /// Player interaction with entity `id`; true if it is a minecart (handled here).
    pub(crate) fn cart_interact(&mut self, id: i32, hand: i32) -> bool {
        let Some((i, mut c)) = self.cart_take(id) else { return false };
        self.cart_use(&mut c, hand);
        self.cart_put(i, c);
        self.broadcast_menus();
        true
    }

    /// `interact` of the kind (spectator: only the menu of a container opens).
    fn cart_use(&mut self, c: &mut Cart, hand: i32) {
        if self.game_mode == 3 {
            if c.kind.container_size() > 0 {
                self.cart_open_menu(c);
            }
            return;
        }
        let slot = if hand == 0 { 36 + self.held as usize } else { 45 };
        match c.kind {
            CKind::Boat(_) => {
                if !self.boat_leash_interact(c, slot) {
                    self.boat_use(c);
                }
            }
            CKind::Rideable => {
                if !self.sneaking && !c.is_vehicle() && self.player_start_riding_cart(c) {
                    self.mobs.interaction_swing = InteractSwing::ServerOnly;
                }
            }
            CKind::Chest | CKind::Hopper => {
                self.mobs.interaction_swing = InteractSwing::Predicted;
                let opened = self.cart_open_menu(c);
                if opened && c.kind == CKind::Chest {
                    self.game_event_src("minecraft:container_open", c.pos, Some(Src::Living(Ent::Player)), None);
                    self.anger_nearby_piglins(true);
                }
            }
            CKind::Furnace => {
                self.mobs.interaction_swing = InteractSwing::Predicted;
                let fuel = self.slots[slot].as_ref().is_some_and(|s| self.item_tag(&s.id, "minecraft:furnace_minecart_fuel"));
                if fuel && c.fuel + 3600 <= 32000 {
                    c.fuel += 3600;
                    if c.fuel > 0 {
                        c.push = [c.pos[0] - self.pos[0], 0.0, c.pos[2] - self.pos[2]];
                    }
                    if self.game_mode != 1
                        && let Some(s) = self.slots[slot].as_mut()
                    {
                        s.count -= 1;
                        if s.count <= 0 {
                            self.slots[slot] = None;
                        }
                    }
                }
            }
            // TNT, spawner: nothing; command block: screen on the client side only.
            CKind::Command if self.can_use_game_master_blocks() => {
                self.mobs.interaction_swing = InteractSwing::Predicted;
            }
            CKind::Tnt | CKind::Spawner | CKind::Command => {}
        }
    }

    // ---------- Hits, damage, breaking ----------

    /// Player hit on entity `id`; true if it is a minecart (the player's attack against a
    /// non-living entity: no critical hit, no weapon damage, knockback by push).
    pub(crate) fn cart_attacked(&mut self, id: i32) -> bool {
        let Some((i, mut c)) = self.cart_take(id) else { return false };
        if self.game_mode != 3 && !self.life.vit.dead {
            self.player_attack_cart(&mut c);
        }
        self.cart_put(i, c);
        true
    }

    fn player_attack_cart(&mut self, c: &mut Cart) {
        let weapon = self.player_weapon();
        let mut base = self.player_base_damage();
        let speed = self.player_attribute("minecraft:attack_speed");
        let delay = (1.0 / speed * 20.0) as f32;
        let scale = ((self.mobs.attack_ticker as f32 + 0.5) / delay).clamp(0.0, 1.0);
        // Sharpness: the only weapon bonus valid against any entity.
        let sharp = weapon.as_ref().map_or(0, |w| self.life.items.enchantment(w, "minecraft:sharpness"));
        let ench = if sharp > 0 { 0.5 * sharp as f32 + 0.5 } else { 0.0 };
        let magic = scale * ench;
        base *= 0.2 + scale * scale * 0.8;
        self.mobs.attack_ticker = 0;
        if base <= 0.0 && magic <= 0.0 {
            return;
        }
        let full = scale > 0.9;
        let sprint_kb = self.life.vit.sprinting && full;
        if sprint_kb {
            self.world_sound("minecraft:entity.player.attack.knockback", 7, self.pos, 1.0, 1.0);
        }
        // G5-F04: damage source of the weapon; the mace's fall bonus counts against any entity (its
        // smash effects and fall reset only follow a hit on a living one).
        let fall = self.life.vit.fall;
        let smash = weapon.as_ref().is_some_and(|w| w.id == crate::mace::MACE)
            && crate::mace::can_smash(fall, self.proj_player.fall_flying);
        let ty = self.weapon_damage_type(weapon.as_ref(), smash, "minecraft:player_attack");
        if smash {
            let me = crate::progress::pred::Who::E(crate::commands::ents::E::Player);
            let mut own = self.life.rng;
            let ctx = self.damage_ctx(&ty, me, c.pos, Some(me), true);
            base += self.mace_bonus(weapon.as_ref(), fall, true, &ctx, &mut own);
        }
        let total = base + magic;
        // Never a critical hit against a non-living entity.
        let sweep = self.sweep_allowed(full, false, sprint_kb, weapon.as_ref());
        let hurt = self.cart_hurt(c, &ty, total, Some(Ent::Player));
        if hurt {
            let kb_ench = weapon.as_ref().map_or(0, |w| self.life.items.enchantment(w, "minecraft:knockback")) as f32;
            let kb = kb_ench + if sprint_kb { 0.5 } else { 0.0 };
            if kb > 0.0 {
                let r = self.yaw * crate::mobs::mth::DEG;
                let (s, co) = (crate::mobs::mth::sin(r), crate::mobs::mth::cos(r));
                c.vel[0] += f64::from(-s * kb);
                c.vel[1] += 0.1;
                c.vel[2] += f64::from(co * kb);
                c.needs_sync = true;
                self.life.vit.sprinting = false;
            }
            if sweep {
                self.world_sound("minecraft:entity.player.attack.sweep", 7, self.pos, 1.0, 1.0);
                self.sweep_attack(&c.bbox(), None, base, scale, &ty, weapon.as_ref());
            } else {
                let s = if full { "minecraft:entity.player.attack.strong" } else { "minecraft:entity.player.attack.weak" };
                self.world_sound(s, 7, self.pos, 1.0, 1.0);
            }
            if magic > 0.0 {
                let _ = self.send(Event::Entity(rc_client::EntityEvent::Animate { id: c.id, action: 2 }));
            }
            // Non-living target: the player forgets their last victim (wolf that helps them).
            self.set_last_hurt_mob(Some(Ent::Player), None);
            // G5-F04: the weapon's after-hit effects still run on a non-living target (Wind Burst).
            self.player_weapon_post_attack(crate::commands::ents::E::Other(c.id), c.pos, &ty, weapon.as_ref());
            let invul = self.abilities().invulnerable;
            self.life.vit.exhaust(0.1, invul);
        } else {
            self.world_sound("minecraft:entity.player.attack.nodamage", 7, self.pos, 1.0, 1.0);
        }
    }

    /// A lightning bolt strikes `area`: each minecart whose box touches it takes the common strike
    /// of the game, one more fire tick (8 s of fire, which also thaws it, when that brings the
    /// counter to 0) then 5 points of lightning damage, enough to break it (5 × 10 > 40).
    pub(crate) fn carts_struck_by_lightning(&mut self, area: &rc_physics::Aabb) {
        if self.carts.list.is_empty() {
            return;
        }
        let struck: Vec<i32> =
            self.carts.list.iter().flatten().filter(|c| !c.removed && c.bbox().intersects(area)).map(|c| c.id).collect();
        for id in struck {
            let Some((i, mut c)) = self.cart_take(id) else { continue };
            c.fire += 1;
            if c.fire == 0 {
                c.fire = 160;
                self.cart_set_frozen(&mut c, 0);
            }
            self.cart_hurt(&mut c, "minecraft:lightning_bolt", 5.0, None);
            self.cart_put(i, c);
        }
    }

    /// Damage received (TNT included); true if the hit lands.
    pub(crate) fn cart_hurt(&mut self, c: &mut Cart, ty: &str, amount: f32, by: Option<Ent>) -> bool {
        if c.removed {
            return true;
        }
        // TNT minecart hit by a flaming arrow: explosion (handled by the projectile).
        if (c.invulnerable || c.invulnerable_time > 0) && !self.dmg_tag(ty, "minecraft:bypasses_invulnerability") {
            let creative = by == Some(Ent::Player) && self.game_mode == 1;
            if !creative {
                return false;
            }
        }
        c.hurt_dir = -c.hurt_dir;
        c.hurt_time = 10;
        c.track.sync_velocity = true;
        c.damage += amount * 10.0;
        c.sync_hurt();
        let src = by.map(Src::Living).or(Some(Src::Other));
        self.game_event_src("minecraft:entity_damage", c.pos, src, None);
        let creative = by == Some(Ent::Player) && self.game_mode == 1;
        let source_destroys = c.kind == CKind::Tnt && self.tnt_ignited_by(ty);
        if (creative || c.damage <= 40.0) && !source_destroys {
            if creative {
                self.cart_discard(c);
            }
        } else {
            self.cart_destroy(c, ty, by);
        }
        true
    }

    /// Break caused by a damage source: TNT primed or dropped, otherwise item dropped; contents afterwards.
    pub(crate) fn cart_destroy(&mut self, c: &mut Cart, ty: &str, by: Option<Ent>) {
        if c.kind == CKind::Tnt {
            let speed = c.vel[0] * c.vel[0] + c.vel[2] * c.vel[2];
            if !self.tnt_ignited_by(ty) && speed < f64::from(0.01f32) {
                self.cart_destroy_drop(c);
            } else if c.fuse < 0 {
                // The short fuse is set even when the `tnt_explodes` rule refused the priming, like
                // the game: the minecart then vanishes without a blast when it runs out.
                self.tnt_cart_prime(c, Some(by));
                c.fuse = c.rng.next_int_bound(20) + c.rng.next_int_bound(20);
            }
            return;
        }
        self.cart_destroy_drop(c);
        if c.kind.container_size() > 0 && self.rule("minecraft:entity_drops", true) {
            // Contents already dropped by the death; piglins angered if the player hit themselves (neither
            // projectile, nor explosion of which they are the author).
            let direct_player =
                by == Some(Ent::Player) && self.carts.direct.is_none() && !self.dmg_tag(ty, "minecraft:is_explosion");
            if direct_player {
                self.anger_nearby_piglins(true);
            }
        }
    }

    /// Break that drops the item: killed (contents dropped), then the minecart's item with its name.
    pub(crate) fn cart_destroy_drop(&mut self, c: &mut Cart) {
        self.cart_kill(c);
        if self.rule("minecraft:entity_drops", true) {
            let mut s = Stack { id: c.kind.drop_item().to_owned(), count: 1, components: None };
            if let Some(n) = c.nbt.get("CustomName").cloned() {
                crate::items::set_component(&mut s, "minecraft:custom_name", n);
            }
            self.cart_spawn_at_location(c, s);
        }
    }

    /// Item dropped at the minecart's position (no offset), default
    /// delay.
    pub(crate) fn cart_spawn_at_location(&mut self, c: &Cart, s: Stack) {
        self.spawn_item_random(c.pos, s, 10);
    }

    /// `kill`: removed as killed (the contents of a container fall), then `entity_die` event.
    pub(crate) fn cart_kill(&mut self, c: &mut Cart) {
        self.cart_discard(c);
        self.game_event_src("minecraft:entity_die", c.pos, Some(Src::Other), None);
    }

    /// Removal that destroys (killed or discarded): contents dropped by a container, then the lead
    /// of a held boat.
    pub(crate) fn cart_discard(&mut self, c: &mut Cart) {
        if c.removed {
            return;
        }
        c.removed = true;
        if c.kind.container_size() > 0 {
            self.cart_unpack_loot(c, false);
            let items: Vec<Stack> = c.items.iter_mut().filter_map(Option::take).collect();
            for s in items {
                self.drop_contents(c.pos, s);
            }
        }
        self.boat_leash_drop(c, true);
    }

    // ---------- Menus and loot ----------

    /// Opening of the menu (spectator: refused while the loot is sealed); true if opened.
    pub(crate) fn cart_open_menu(&mut self, c: &mut Cart) -> bool {
        if c.loot.is_some() && self.game_mode == 3 {
            self.tell_spectator_cannot_open();
            return false;
        }
        self.cart_unpack_loot(c, true);
        let window = {
            self.life.counter = self.life.counter % 100 + 1;
            self.life.counter
        };
        // A chest of three rows, or the hopper's five slots.
        let menu_type = if c.kind.has_chest() { 2 } else { 16 };
        let mut m = Menu::container(window, menu_type, c.items.clone(), false);
        m.cart = Some(c.id);
        let title = self.cart_display(c);
        self.open_menu(m, Some(title));
        self.life.menu.is_some()
    }

    /// Displayed name of the minecart (custom name, otherwise type name), entity hover.
    fn cart_display(&self, c: &Cart) -> rc_text::Component {
        let base = match c.nbt.get("CustomName").and_then(rc_text::from_nbt) {
            Some(n) => n,
            None => rc_text::Component::translate(format!("entity.{}", c.kind.name().replace(':', ".")), Vec::new()),
        };
        let mut out = base.clone();
        out.style.hover = Some(std::sync::Arc::new(rc_text::HoverEvent::Entity {
            id: c.kind.name().to_owned(),
            uuid: c.uuid,
            name: Some(base),
        }));
        out.style.insertion = Some(std::sync::Arc::from(crate::nbtio::uuid_text(c.uuid)));
        out
    }

    /// Loot drawn: minecart position, player's luck.
    pub(crate) fn cart_unpack_loot(&mut self, c: &mut Cart, by_player: bool) {
        let Some(table) = c.loot.take() else { return };
        if by_player {
            self.s9_container_loot(&table); // S9: `player_generates_container_loot`
        }
        let mut items = std::mem::take(&mut c.items);
        self.fill_loot(&table, c.loot_seed, by_player, &mut items, c.block_pos());
        c.items = items;
    }

    /// Menu still valid: minecart present, within range + 4.
    pub(crate) fn cart_menu_valid(&self, id: i32) -> bool {
        let Some(c) = self.cart_ref(id) else { return false };
        let b = c.bbox();
        let eye = [self.pos[0], self.player_eye_y(), self.pos[2]];
        let p = [eye[0].clamp(b.min[0], b.max[0]), eye[1].clamp(b.min[1], b.max[1]), eye[2].clamp(b.min[2], b.max[2])];
        let r = self.player_attribute("minecraft:entity_interaction_range") + 4.0;
        crate::mobs::mth::dist2(eye, p) < r * r
    }

    /// Closing of the menu of a chest minecart or a chest boat: `container_close` event.
    pub(crate) fn cart_menu_closed(&mut self, id: i32) {
        if let Some(c) = self.cart_ref(id)
            && c.kind.has_chest()
        {
            let pos = c.pos;
            self.game_event_src("minecraft:container_close", pos, Some(Src::Living(Ent::Player)), None);
        }
    }

    // ---------- Passengers ----------

    /// Is the player a passenger (mob, minecart or cushion)?
    pub(crate) fn player_riding_any(&self) -> bool {
        self.mobs.mounts.riding.vehicle.is_some() || self.pcart.vehicle.is_some() || self.deco.seat.is_some()
    }

    /// Seat of passenger `who` (feet): position + 0.1875 (0 for a villager or a wandering
    /// trader) − attachment of the passenger (player: 0.6). A boat has its own seats. `rider`:
    /// the mob `who` names (`None` for a player).
    pub(crate) fn cart_seat(c: &Cart, who: Passenger, rider: Option<&Mob>) -> [f64; 3] {
        use crate::mobs::species::Kind;
        if let CKind::Boat(t) = c.kind {
            return crate::boat::riding::boat_seat(c, t, who, rider);
        }
        let lowered = rider.is_some_and(|r| matches!(r.kind, Kind::Villager | Kind::WanderingTrader));
        let point = if lowered { 0.0 } else { SEAT };
        let a = crate::mobs::mounts::riding::vehicle_attach(rider);
        [c.pos[0], c.pos[1] + point - a, c.pos[2]]
    }

    /// Room for one more passenger: an empty minecart; a boat with a free seat, its eyes out of
    /// the water.
    pub(crate) fn vehicle_can_add_passenger(&self, c: &Cart) -> bool {
        if c.kind.is_boat() { self.boat_can_add_passenger(c) } else { !c.is_vehicle() }
    }

    /// The player gets into the minecart or the boat.
    pub(crate) fn player_start_riding_cart(&mut self, c: &mut Cart) -> bool {
        if self.pcart.vehicle == Some(c.id) || self.sneaking || self.mobs.mounts.riding.boarding_cooldown > 0 {
            return false;
        }
        if !self.vehicle_can_add_passenger(c) {
            return false;
        }
        self.player_gets_off_first();
        self.pcart.vehicle = Some(c.id);
        self.player_stands_up_to_ride();
        self.tell_players_aboard(c.id, None);
        // The server puts a player in front of the mobs, so that it pilots a boat.
        let me = self.player_passenger();
        add_player_passenger(&mut c.passengers, me);
        self.game_event_at("minecraft:entity_mount", c.pos, Some(Ent::Player));
        let seat = Self::cart_seat(c, me, None);
        self.teleport_to(seat);
        self.last_good = seat;
        // The vehicle's last accepted position, for the pilot's `move_vehicle`.
        self.mobs.mounts.riding.start_from(c.pos);
        true
    }

    /// Dismounting the vehicle (teleport, death, dimension change): the player leaves their
    /// minecart without a dismount spot (position set by the caller), mount delay reset to 0.
    pub(crate) fn cart_remove_player(&mut self) {
        let Some(id) = self.pcart.vehicle.take() else { return };
        self.mobs.mounts.riding.boarding_cooldown = 0;
        if let Some((i, mut c)) = self.cart_take(id) {
            let me = self.player_passenger();
            c.passengers.retain(|p| *p != me);
            self.tell_left_vehicle(c.id, self.cart_passenger_ids(&c));
            self.game_event_at("minecraft:entity_dismount", c.pos, Some(Ent::Player));
            self.cart_put(i, c);
        }
    }

    /// The player gets off their minecart (→ dismount spot).
    pub(crate) fn player_stop_riding_cart(&mut self) {
        let Some(id) = self.pcart.vehicle.take() else { return };
        // The delay a passenger gets on leaving is cleared at once for a player.
        self.mobs.mounts.riding.boarding_cooldown = 0;
        let target = match self.cart_take(id) {
            Some((i, mut c)) => {
                let me = self.player_passenger();
                c.passengers.retain(|p| *p != me);
                self.tell_left_vehicle(c.id, self.cart_passenger_ids(&c));
                let t = self.player_dismount_point(&c);
                self.game_event_at("minecraft:entity_dismount", c.pos, Some(Ent::Player));
                self.cart_put(i, c);
                t
            }
            None => self.pos,
        };
        self.set_down_from_vehicle(target);
    }

    /// Where the player gets off vehicle `c`: freed around themself when the vehicle is gone or in
    /// a portal, otherwise the minecart's or the boat's own dismount spot, for their standing,
    /// crouching then swimming box.
    fn player_dismount_point(&self, c: &Cart) -> [f64; 3] {
        if self.cart_gone_or_portal(c) {
            let (w, h, _) = self.player_dims();
            return self.cart_dismount_free(c, self.pos, w, h);
        }
        let sizes = self.player_dismount_sizes();
        if c.kind.is_boat() {
            return self.boat_dismount_location(c, self.player_dims().0 as f32, self.yaw, &sizes);
        }
        let [standing, crouching, swimming] = sizes;
        let poses: [(f32, f32, &[i32]); 3] = [
            (standing.0, standing.1, &[0, 1, -1]),
            (crouching.0, crouching.1, &[0, 1, -1]),
            (swimming.0, swimming.1, &[0, 1]),
        ];
        self.cart_dismount_location(c, &poses)
    }

    /// A mob gets into the minecart or the boat.
    pub(crate) fn cart_mob_start_riding(&mut self, c: &mut Cart, m: &mut Mob) -> bool {
        if m.mount.vehicle == Some(c.id) || m.mount.boarding_cooldown > 0 || !self.vehicle_can_add_passenger(c) {
            return false;
        }
        m.mount.vehicle = Some(c.id);
        c.passengers.push(Passenger::Mob(m.id));
        self.game_event_src("minecraft:entity_mount", c.pos, Some(Src::Living(Ent::Mob(m.id))), None);
        // Its lead falls where it stood.
        self.leash_drop(m, true, true);
        m.set_pos(Self::cart_seat(c, Passenger::Mob(m.id), Some(m)));
        m.old = m.pos();
        self.tell_players_aboard(c.id, Some(m));
        true
    }

    /// `/ride … mount <minecart>`: forced mounting (seat not checked) of the player or a mob.
    pub(crate) fn cart_ride_forced(&mut self, cid: i32, target: crate::commands::ents::E) -> bool {
        use crate::commands::ents::E;
        let Some((ci, mut c)) = self.cart_take(cid) else { return false };
        let ok = match target {
            E::Player => {
                if self.mobs.mounts.riding.vehicle.is_some() {
                    self.player_stop_riding();
                }
                self.pcart.vehicle = Some(c.id);
                self.player_stands_up_to_ride();
                self.tell_players_aboard(c.id, None);
                let me = self.player_passenger();
                add_player_passenger(&mut c.passengers, me);
                let seat = Self::cart_seat(&c, me, None);
                self.teleport_to(seat);
                self.last_good = seat;
                self.mobs.mounts.riding.start_from(c.pos);
                true
            }
            E::Mob(r) => match self.mob_index(r).and_then(|i| self.mobs.list.take(i).map(|m| (i, m))) {
                Some((i, mut m)) => {
                    m.mount.vehicle = Some(c.id);
                    c.passengers.push(Passenger::Mob(m.id));
                    self.leash_drop(&mut m, true, true);
                    m.set_pos(Self::cart_seat(&c, Passenger::Mob(m.id), Some(&m)));
                    m.old = m.pos();
                    m.needs_sync = true;
                    self.mobs.list.put(i, m);
                    self.tell_players_aboard(c.id, None);
                    true
                }
                None => false,
            },
            _ => false,
        };
        self.cart_put(ci, c);
        ok
    }

    /// `/ride <mob> dismount` of a minecart.
    pub(crate) fn cart_dismount_mob(&mut self, cid: i32, mob: i32) {
        let Some((ci, mut c)) = self.cart_take(cid) else { return };
        if let Some(i) = self.mob_index(mob)
            && let Some(mut m) = self.mobs.list.take(i)
        {
            self.cart_mob_dismount(&mut c, &mut m);
            self.mobs.list.put(i, m);
        }
        self.cart_put(ci, c);
    }

    /// A mob gets off the minecart.
    pub(crate) fn cart_mob_dismount(&mut self, c: &mut Cart, m: &mut Mob) {
        c.passengers.retain(|p| *p != Passenger::Mob(m.id));
        m.mount.vehicle = None;
        m.mount.boarding_cooldown = 60;
        // Emitted by the mob at the vehicle, before it is set down (dead or alive, as in the game).
        self.game_event_src("minecraft:entity_dismount", c.pos, Some(Src::Living(Ent::Mob(m.id))), None);
        let (w, h) = (m.width(), m.height());
        let poses: [(f32, f32, &[i32]); 1] = [(w, h, &[0, 1, -1])];
        let t = if m.removed {
            m.pos()
        } else if self.cart_gone_or_portal(c) {
            self.cart_dismount_free(c, m.pos(), f64::from(w), f64::from(h))
        } else if c.kind.is_boat() {
            self.boat_dismount_location(c, w, m.yaw, &[(w, h)])
        } else {
            self.cart_dismount_location(c, &poses)
        };
        m.set_pos(t);
        m.old = t;
        m.needs_sync = true;
    }

    /// Everyone gets off, the last passenger first (the game's order: it shows in the order of the
    /// dismount game events and of the seats freed on a two-seat boat).
    pub(crate) fn cart_eject(&mut self, c: &mut Cart) {
        let list = c.passengers.iter().rev().copied().collect();
        self.cart_passengers_get_off(c, list);
    }

    /// The passengers `list` of `c` get off in that order.
    fn cart_passengers_get_off(&mut self, c: &mut Cart, list: Vec<Passenger>) {
        for p in list {
            match p {
                // Each player gets off in its own state; its entry goes even when no player holds
                // it any more.
                Passenger::Player(id) => {
                    c.passengers.retain(|q| *q != p);
                    let _ = self.on_player_by_id(id, |sv| sv.player_leaves_removed_cart(c));
                }
                Passenger::Mob(id) => {
                    if let Some(i) = self.mob_index(id)
                        && let Some(mut m) = self.mobs.list.take(i)
                    {
                        self.cart_mob_dismount(c, &mut m);
                        self.mobs.list.put(i, m);
                    } else {
                        c.passengers.retain(|q| *q != p);
                    }
                }
            }
        }
    }

    /// The installed player gets off minecart `c`, out of the list (its entry already gone):
    /// dismount spot, game event, no remount delay. Its own vehicle may already be cleared (a removed
    /// minecart is no longer found by the player's tick); a player seated elsewhere since stays.
    fn player_leaves_removed_cart(&mut self, c: &Cart) {
        if self.pcart.vehicle.is_some_and(|v| v != c.id) {
            return;
        }
        self.pcart.vehicle = None;
        // The delay a passenger gets on leaving is cleared at once for a player.
        self.mobs.mounts.riding.boarding_cooldown = 0;
        self.tell_left_vehicle(c.id, self.cart_passenger_ids(c));
        let t = self.player_dismount_point(c);
        self.game_event_at("minecraft:entity_dismount", c.pos, Some(Ent::Player));
        self.set_down_from_vehicle(t);
    }

    /// Minecart or boat removed: its passengers get off, the first one first.
    pub(crate) fn cart_release_passengers(&mut self, c: &Cart) {
        let mut c = c.clone();
        let list = c.passengers.clone();
        self.cart_passengers_get_off(&mut c, list);
    }

    /// Passengers of the minecart ticked after it, then seated.
    pub(crate) fn cart_tick_passengers(&mut self, id: i32) {
        // On the stack for a minecart or a boat (two seats at most); a longer list, read from a save,
        // is copied whole.
        let Some(list) = self.cart_ref(id).map(|c| SmallVec::<[Passenger; 2]>::from_slice(&c.passengers)) else {
            return;
        };
        for p in list {
            match p {
                // Each seated player (host or guest) is ticked in its own state, once; an entry
                // whose player is gone or sits elsewhere (left for another world) leaves the list.
                Passenger::Player(player) => {
                    let seated = |sv: &mut Server| {
                        let here = sv.pcart.vehicle == Some(id);
                        if here {
                            sv.player_cart_ride_tick(id);
                        }
                        here
                    };
                    if self.on_player_by_id(player, seated) != Some(true)
                        && let Some(c) = self.cart_mut(id)
                    {
                        c.passengers.retain(|q| *q != p);
                    }
                }
                Passenger::Mob(pid) => {
                    let Some(i) = self.mob_index(pid) else { continue };
                    let Some(mut r) = self.mobs.list.take(i) else { continue };
                    if r.removed || r.mount.vehicle != Some(id) {
                        if let Some((ci, mut c)) = self.cart_take(id) {
                            self.cart_mob_dismount(&mut c, &mut r);
                            self.cart_put(ci, c);
                        }
                        self.mobs.list.put(i, r);
                        continue;
                    }
                    r.vel = [0.0; 3];
                    self.tick_mob(&mut r);
                    if r.mount.vehicle == Some(id)
                        && let Some(c) = self.cart_ref(id)
                    {
                        if c.kind.is_boat() {
                            self.boat_seat_mob(c, &mut r);
                        } else {
                            r.set_pos(Self::cart_seat(c, p, Some(&r)));
                        }
                    }
                    r.fall_distance = 0.0;
                    self.mobs.list.put(i, r);
                    self.tick_passengers(pid);
                }
            }
        }
    }

    /// Tick of the player riding a minecart: sneaking → gets off (no tick of its own then);
    /// otherwise its world part (mining, demo), then seated.
    fn player_cart_ride_tick(&mut self, id: i32) {
        if self.sneaking {
            self.player_stop_riding_cart();
            return;
        }
        if self.cart_ref(id).is_some() {
            self.passenger_world_tick();
        }
        let Some(c) = self.cart_ref(id) else {
            self.pcart.vehicle = None;
            return;
        };
        let seat = Self::cart_seat(c, self.player_passenger(), None);
        let boat = c.kind.is_boat();
        let vehicle_pos = c.pos;
        let before = self.pos;
        if self.teleport.is_none() {
            self.pos = seat;
            self.last_good = seat;
        }
        if boat {
            // Each tick the server takes the boat's position as the last good one of its pilot.
            self.mobs.mounts.riding.start_from(vehicle_pos);
        }
        // Travel statistic.
        self.riding_stats(before, Some(if boat { "boat_one_cm" } else { "minecart_one_cm" }));
    }

    /// Player and minecarts after the tick: minecart gone → dismount; pushes of the player.
    pub(crate) fn cart_player_tick(&mut self) {
        if let Some(id) = self.pcart.vehicle
            && self.cart_ref(id).is_none()
        {
            self.pcart.vehicle = None;
        }
        if self.cmd.ticking.runs() {
            self.player_pushes_carts();
        }
    }

    /// Dismount spot: poses (width,
    /// height, vertical offsets) in order, cells around according to the direction of movement,
    /// otherwise the top of the box.
    pub(crate) fn cart_dismount_location(&self, c: &Cart, poses: &[(f32, f32, &[i32])]) -> [f64; 3] {
        let (dx, dz) = crate::mobs::mth::facing(c.yaw);
        // The direction it moves in: its yaw's own for the improved behaviour.
        let fwd = match self.minecart_improvements {
            true => [dx, dz],
            false => clockwise(if c.flipped { [-dx, -dz] } else { [dx, dz] }),
        };
        let offsets = offsets_for(fwd);
        let v = c.block_pos();
        let w = self.world();
        for &(width, height, heights) in poses {
            let reach = f64::from(width.min(1.0) / 2.0);
            for &oy in heights {
                for o in offsets {
                    let t = [v[0] + o[0], v[1] + oy, v[2] + o[1]];
                    let floor = self.dismount_floor_height(t);
                    if !floor.is_finite() || floor >= 1.0 {
                        continue;
                    }
                    let loc = [f64::from(t[0]) + 0.5, f64::from(t[1]) + floor, f64::from(t[2]) + 0.5];
                    let b = rc_physics::Aabb {
                        min: [loc[0] - reach, loc[1], loc[2] - reach],
                        max: [loc[0] + reach, loc[1] + f64::from(height), loc[2] + reach],
                    };
                    if rc_physics::is_free(&w, &b) {
                        return loc;
                    }
                }
            }
        }
        [c.pos[0], c.bbox().max[1], c.pos[2]]
    }

    /// Minecart removed, or placed in a portal block: the dismount does not look for a cell
    /// around it.
    fn cart_gone_or_portal(&self, c: &Cart) -> bool {
        c.removed || self.btag_id(c.block_pos(), crate::tag_bits::TagId::Portals)
    }

    /// Dismount in that case: passenger raised to the height of the minecart, then nearest free centre
    /// in their own w × h × w box (boxes of more than 4 blocks: kept as is).
    fn cart_dismount_free(&self, c: &Cart, at: [f64; 3], w: f64, h: f64) -> [f64; 3] {
        let t = [at[0], at[1].max(c.pos[1]), at[2]];
        if w > 4.0 || h > 4.0 {
            return t;
        }
        let center = [t[0], t[1] + h / 2.0, t[2]];
        let allowed = (
            [center[0] - w / 2.0, center[1] - h / 2.0, center[2] - w / 2.0],
            [center[0] + w / 2.0, center[1] + h / 2.0, center[2] + w / 2.0],
        );
        self.free_position(allowed, center, w, h).map_or(t, |p| [p[0], p[1] - h / 2.0, p[2]])
    }

    /// Ground height of the block over non-climbable shapes (ladder, vine, open trapdoor
    /// ignored): top of the shape, otherwise that of the one below − 1, otherwise −∞.
    fn dismount_floor_height(&self, p: [i32; 3]) -> f64 {
        let top = |q: [i32; 3]| -> Option<f64> {
            let st = self.st(q);
            let open_trapdoor = self.bname(q).ends_with("_trapdoor") && self.view().get(st, PropKey::Open) == Some("true");
            if self.phys.climbable(st) || open_trapdoor {
                return None;
            }
            self.collision_top(q)
        };
        if let Some(t) = top(p) {
            return t;
        }
        match top([p[0], p[1] - 1, p[2]]) {
            Some(b) if b >= 1.0 => b - 1.0,
            _ => f64::NEG_INFINITY,
        }
    }

    // ---------- Placement ----------

    /// The minecart an item places.
    pub(crate) fn cart_kind_of_item(id: &str) -> Option<CKind> {
        Some(match id {
            "minecraft:minecart" => CKind::Rideable,
            "minecraft:chest_minecart" => CKind::Chest,
            "minecraft:furnace_minecart" => CKind::Furnace,
            "minecraft:tnt_minecart" => CKind::Tnt,
            "minecraft:hopper_minecart" => CKind::Hopper,
            "minecraft:command_block_minecart" => CKind::Command,
            _ => return None,
        })
    }

    /// Placement of a minecart by its item on the block `clicked`: a rail
    /// is required; centre of the rail, + 0.5 on a slope. Returns the identifier of the placed minecart
    /// (the caller removes the item, except in creative), `None` if refused.
    // Called by the use of an item on a block (`item_use_on`, blocks/growth.rs).
    pub(crate) fn place_minecart(&mut self, item: &Stack, clicked: [i32; 3]) -> Option<i32> {
        let kind = Self::cart_kind_of_item(&item.id)?;
        if !self.btag_id(clicked, crate::tag_bits::TagId::Rails) {
            return None;
        }
        let slope = self.rail_shape_at(clicked).is_some_and(|s| s.is_slope());
        let offset = if slope { 0.5 } else { 0.0 };
        let pos = [f64::from(clicked[0]) + 0.5, f64::from(clicked[1]) + 0.0625 + offset, f64::from(clicked[2]) + 0.5];
        self.next_entity += 1;
        let mut c = Cart::new(kind, self.next_entity, pos);
        // Stack components: custom name, custom data, entity data.
        self.apply_stack_to_vehicle(&mut c, item, self.cmd.op > 0);
        self.improved_cart_placed(&mut c);
        if self.improved_place_taken(&c) {
            return None;
        }
        let id = c.id;
        let below = self.st([clicked[0], clicked[1] - 1, clicked[2]]);
        self.cart_add(c);
        let center = clicked.map(|v| f64::from(v) + 0.5);
        self.game_event_src("minecraft:entity_place", center, Some(Src::Living(Ent::Player)), Some(below));
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The passengers of a minecart are read every tick on the stack (before: a copied list).
    #[test]
    fn a_minecart_walks_its_passengers_without_allocating() {
        let (mut p, dir) = crate::tests_g3f13::open("cart-passengers-alloc");
        let mut c = Cart::new(CKind::Rideable, 1_000_000, [30.5, -50.0, 0.5]);
        // A rider no longer in the world: only the walk of the list is left to measure.
        c.passengers = vec![Passenger::Mob(-1)];
        p.s.cart_add(c);
        let before = crate::test_alloc::allocations();
        p.s.cart_tick_passengers(1_000_000);
        assert_eq!(crate::test_alloc::allocations() - before, 0);
        crate::tests_g3f13::finish(p, dir);
    }
}
