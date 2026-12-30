//! Behaviours specific to the kinds: activator rail, furnace (fuel,
//! push), TNT (fuse, explosion, fall, rails spared), hopper (suction), spawner
//! (the carried base mob spawner), detector rail (minecarts on it, comparator output), blast of an
//! explosion on the minecarts.

use rc_data::PropKey;
use rc_proto::nbt::Nbt;
use rc_proto_v777::entity::Meta;

use super::{CKind, Cart};
use crate::blocks::entities::HopperReceiver;
use crate::blocks::{P, flag};
use crate::mobs::mob::{Ent, Passenger};
use crate::player::Stack;
use crate::server::Server;

impl Server {
    /// Activator rail under the minecart.
    pub(crate) fn cart_activate(&mut self, c: &mut Cart, powered: bool) {
        match c.kind {
            CKind::Rideable => {
                if powered {
                    if c.is_vehicle() {
                        self.cart_eject(c);
                    }
                    if c.hurt_time == 0 {
                        c.hurt_dir = -c.hurt_dir;
                        c.hurt_time = 10;
                        c.damage = 50.0;
                        c.track.sync_velocity = true;
                        c.sync_hurt();
                    }
                }
            }
            CKind::Hopper => c.enabled = !powered,
            CKind::Tnt => {
                if powered && c.fuse < 0 {
                    self.tnt_cart_prime(c, None);
                }
            }
            CKind::Command => {
                if powered && c.tick_count - c.last_activated >= 4 {
                    c.last_activated = c.tick_count;
                    match self.carts.ticking_index {
                        // Command run on the spot: the minecart is put back in its slot for the duration
                        // of the command (`@s`, `data`, `tp` see it), then taken back with its
                        // changes; the rest of the tick starts from there, like the game.
                        Some(i) if self.carts.list.get(i).is_some_and(Option::is_none) => {
                            self.carts.list[i] = Some(Box::new(c.clone()));
                            self.command_cart_perform(c.id, c.pos, [c.yaw, c.pitch]);
                            if let Some(b) = self.carts.list[i].take() {
                                *c = *b;
                            }
                        }
                        // Outside the minecarts' tick: at the end of the minecart's tick.
                        _ => c.pending_command = Some((c.pos, [c.yaw, c.pitch])),
                    }
                }
            }
            // A boat never rolls on a rail (its own tick).
            CKind::Chest | CKind::Furnace | CKind::Spawner | CKind::Boat(_) => {}
        }
    }

    /// End of the tick specific to the kind.
    pub(crate) fn cart_variant_tick(&mut self, c: &mut Cart) {
        match c.kind {
            CKind::Furnace => {
                if c.fuel > 0 {
                    c.fuel -= 1;
                }
                if c.fuel <= 0 {
                    c.push = [0.0; 3];
                }
                c.set_meta(13, Meta::Bool(c.fuel > 0));
                // Smoke: local particle (nothing sent), but the 1-in-4 draw is also made
                // on the server side and advances the minecart's random.
                if c.fuel > 0 {
                    let _ = c.rng.next_int_bound(4);
                }
            }
            CKind::Tnt => {
                if c.fuse > 0 {
                    c.fuse -= 1;
                } else if c.fuse == 0 {
                    let speed = c.vel[0] * c.vel[0] + c.vel[2] * c.vel[2];
                    self.tnt_cart_explode_lit(c, speed);
                }
                // No "removed" guard: after an explosion (fuse, fall), a hit against a
                // wall causes a second one (quirk of game 26.3).
                if c.horizontal_collision {
                    let speed = c.vel[0] * c.vel[0] + c.vel[2] * c.vel[2];
                    if speed >= f64::from(0.01f32) {
                        self.tnt_cart_explode_lit(c, speed);
                    }
                }
            }
            CKind::Hopper => {
                if !c.removed && c.enabled && !c.consumed && self.cart_hopper_suck(c) {
                    c.consumed = true;
                }
            }
            CKind::Spawner => {
                let players = self.alive_players();
                self.spawner_tick_at(crate::mobs::spawn::SpawnerAt::Cart(c), &players);
            }
            CKind::Rideable | CKind::Chest | CKind::Command | CKind::Boat(_) => {}
        }
    }

    // ---------- Furnace ----------

    /// The furnace minecart's slowdown before the common slowdown: push projected
    /// onto the speed, × 0.8 + push (× 0.1 in water), otherwise × 0.98.
    pub(crate) fn furnace_slowdown(&mut self, c: &mut Cart, v: [f64; 3]) -> [f64; 3] {
        let p = c.push;
        if p[0] * p[0] + p[1] * p[1] + p[2] * p[2] > 1.0e-7 {
            let hp = p[0] * p[0] + p[2] * p[2];
            let hv = v[0] * v[0] + v[2] * v[2];
            if hp > 1.0e-4 && hv > 0.001 {
                // Projection of the push onto `v`, normalised, then set back to the length of the push.
                let vl = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
                let dot = p[0] * v[0] + p[1] * v[1] + p[2] * v[2];
                let proj = [v[0] * dot / vl, v[1] * dot / vl, v[2] * dot / vl];
                let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                c.push = crate::mobs::mth::normalize(proj).map(|x| x * len);
            }
            let q = c.push;
            let mut n = [v[0] * 0.8 + q[0], v[1] * 0.0 + q[1], v[2] * 0.8 + q[2]];
            if c.in_water {
                n = n.map(|x| x * 0.1);
            }
            n
        } else {
            [v[0] * 0.98, 0.0, v[2] * 0.98]
        }
    }

    // ---------- TNT ----------

    /// Source that lights the TNT: a direct projectile only if it burns, otherwise a damage
    /// type of fire or explosion.
    pub(crate) fn tnt_ignited_by(&self, ty: &str) -> bool {
        match self.carts.direct {
            Some(burning) => burning,
            None => self.dmg_tag(ty, "minecraft:is_fire") || self.dmg_tag(ty, "minecraft:is_explosion"),
        }
    }

    /// `f` with the direct source of the damage set (burning projectile or not), then restored.
    pub(crate) fn with_direct<R>(&mut self, direct: Option<bool>, f: impl FnOnce(&mut Server) -> R) -> R {
        let saved = std::mem::replace(&mut self.carts.direct, direct);
        let r = f(self);
        self.carts.direct = saved;
        r
    }

    /// Fuse of 80 ticks (if the `tnt_explodes` rule allows it), author kept,
    /// event 70, priming sound.
    pub(crate) fn tnt_cart_prime(&mut self, c: &mut Cart, source: Option<Option<Ent>>) {
        if !self.rule("minecraft:tnt_explodes", true) {
            return;
        }
        c.fuse = 80;
        if let Some(by) = source
            && c.ignition.is_none()
        {
            c.ignition = Some(by.map(|e| self.as_passenger(e)));
        }
        self.cart_event(c, 70);
        if !c.silent {
            self.world_sound("minecraft:entity.tnt.primed", 4, c.pos, 1.0, 1.0);
        }
    }

    /// [`Self::tnt_cart_explode`] with the source that lit the minecart as its author. The player
    /// who lit it is often not the one installed when it blows up (a guest's hit, the minecart
    /// ticked with the host): the explosion runs with that player installed. A player who left
    /// the game, or another one standing in another world, is credited with nothing.
    pub(crate) fn tnt_cart_explode_lit(&mut self, c: &mut Cart, speed_sqr: f64) {
        let by = match c.ignition.flatten() {
            Some(Passenger::Mob(id)) => Some(Ent::Mob(id)),
            Some(Passenger::Player(id)) if id == self.player_id => Some(Ent::Player),
            Some(Passenger::Player(id)) => {
                let here = |p: &crate::lan::ctx::PlayerCtx| p.player_id == id && self.stands_here(&p.client_world);
                let seat = self.kept_players().find(|(_, p)| here(p)).map(|(seat, _)| seat);
                if let Some(seat) = seat {
                    let walk_player = self.installed_seat();
                    self.switch_installed_player(seat);
                    self.tnt_cart_explode(c, Some(Ent::Player), speed_sqr);
                    self.switch_installed_player(walk_player);
                    return;
                }
                None
            }
            Some(Passenger::Other(_)) | None => None,
        };
        self.tnt_cart_explode(c, by, speed_sqr);
    }

    /// Power 4 + factor × random × 1.5 × min(√v², 5); removed.
    pub(crate) fn tnt_cart_explode(&mut self, c: &mut Cart, by: Option<Ent>, speed_sqr: f64) {
        if self.rule("minecraft:tnt_explodes", true) {
            let speed = speed_sqr.sqrt().min(5.0);
            let r = c.rng.next_double();
            let power = (f64::from(c.power_base) + f64::from(c.speed_factor) * r * 1.5 * speed) as f32;
            let ty = if by.is_some() { "minecraft:player_explosion" } else { "minecraft:explosion" };
            let primed = c.fuse > -1;
            c.removed = true;
            let src = Some(crate::mobs::recent::vibration::Src::Other);
            self.game_event_src("minecraft:explode", c.pos, src, None);
            self.blast_direct_next(by, c.id, |s| s.cart_to_nbt(c)); // L10-COMBAT
            self.proj.blast_by_next = Some(c.uuid);
            self.proj.blast_name_next = by.is_none().then(|| {
                let own = c.nbt.get("CustomName").and_then(rc_text::from_nbt);
                self.thing_display("minecraft:tnt_minecart", c.uuid, own)
            });
            self.explode_with(
                None,
                by,
                Some(c.id),
                c.pos,
                power,
                false,
                ty,
                crate::mobs::explode::Blast::TntCart { primed },
            );
        } else if c.fuse > -1 {
            self.cart_discard(c);
        }
    }

    // ---------- Hopper ----------

    /// Like a hopper block, from the hopper's point (half a block above the minecart): the
    /// container block above (composter and bottom-face rules included), otherwise a container
    /// vehicle there, otherwise the dropped items in the suction zone; when that takes nothing,
    /// the dropped items touching the minecart's box widened by 0.25.
    pub(crate) fn cart_hopper_suck(&mut self, c: &mut Cart) -> bool {
        let (x, y, z) = (c.pos[0], c.pos[1] + 0.5, c.pos[2]);
        let up = [x.floor() as i32, (y + 1.0).floor() as i32, z.floor() as i32];
        let from_above = match self.hopper_take_from_block(up, &mut HopperReceiver::Cart(c)) {
            Some(moved) => moved,
            None => {
                let vehicles = rc_physics::Aabb { min: [x - 0.5, y + 0.5, z - 0.5], max: [x + 0.5, y + 1.5, z + 0.5] };
                match self.cart_container_in(&vehicles) {
                    Some(cid) => self.hopper_pull_from_cart(&mut HopperReceiver::Cart(c), cid),
                    None => {
                        // Suction zone (column from 11/16 to 2 above the bottom centre lowered by 0.5).
                        let zone = rc_physics::Aabb {
                            min: [x - 0.5, y - 0.5 + 11.0 / 16.0, z - 0.5],
                            max: [x + 0.5, y + 1.5, z + 0.5],
                        };
                        self.cart_take_items(c, &zone)
                    }
                }
            }
        };
        if from_above {
            return true;
        }
        let b = c.bbox();
        let grown = rc_physics::Aabb { min: [b.min[0] - 0.25, b.min[1], b.min[2] - 0.25], max: [b.max[0] + 0.25, b.max[1], b.max[2] + 0.25] };
        self.cart_take_items(c, &grown)
    }

    /// Dropped items touching `zone`: the first one taken whole stops the search.
    fn cart_take_items(&mut self, c: &mut Cart, zone: &rc_physics::Aabb) -> bool {
        let hit = |p: [f64; 3]| {
            let h = 0.125;
            p[0] + h > zone.min[0]
                && p[0] - h < zone.max[0]
                && p[1] + 0.25 > zone.min[1]
                && p[1] < zone.max[1]
                && p[2] + h > zone.min[2]
                && p[2] - h < zone.max[2]
        };
        // Nothing below adds to the list or takes from it (a removal is only marked).
        for i in 0..self.life.drops.len() {
            let d = &self.life.drops[i];
            if d.is_removed() || !hit(d.pos) {
                continue;
            }
            self.cart_unpack_loot(c, false);
            // A full minecart under an item meets it again every tick: nothing copied for it.
            let d = &self.life.drops[i];
            if d.stack.count > 0 && !self.cart_has_room(c, &d.stack) {
                continue;
            }
            let (id, count) = (d.id, d.stack.count);
            let stack = d.stack.clone();
            match self.cart_insert(c, stack) {
                None => {
                    let d = &mut self.life.drops[i];
                    d.stack.count = 0;
                    d.mark_removed();
                    return true;
                }
                Some(r) if r.count != count => {
                    self.life.drops[i].stack.count = r.count;
                    let net = self.net(Some(&r));
                    let _ = self.send(rc_client::Event::Entity(rc_client::EntityEvent::Data {
                        id,
                        values: vec![(8, Meta::Item(net))],
                    }));
                }
                Some(_) => {}
            }
        }
        false
    }

    /// Whether [`Self::cart_insert`] would take at least one item of `s` (loot already drawn).
    fn cart_has_room(&self, c: &Cart, s: &Stack) -> bool {
        let max = self.life.items.max_stack(s);
        c.items.iter().any(|slot| slot.as_ref().is_none_or(|cur| cur.count < max && crate::items::same(cur, s)))
    }

    /// Insertion of an item into a container by a hopper towards the minecart: empty slot taken whole, otherwise merge;
    /// returns what did not fit. A stack above its maximum size put into an empty slot is cut to
    /// that size and its excess lost, like the game.
    pub(crate) fn cart_insert(&mut self, c: &mut Cart, mut s: Stack) -> Option<Stack> {
        self.cart_unpack_loot(c, false);
        for i in 0..c.items.len() {
            if s.count <= 0 {
                break;
            }
            match &mut c.items[i] {
                slot @ None => {
                    let max = self.life.items.max_stack(&s);
                    let mut put = s.clone();
                    put.count = put.count.min(max);
                    *slot = Some(put);
                    s.count = 0;
                }
                Some(cur) if crate::items::same(cur, &s) => {
                    let space = self.life.items.max_stack(&s) - cur.count;
                    let n = s.count.min(space).max(0);
                    cur.count += n;
                    s.count -= n;
                }
                Some(_) => {}
            }
        }
        (s.count > 0).then_some(s)
    }

    // ---------- Hoppers (blocks) ----------

    /// Container vehicle (chest or hopper minecart, chest boat) in cell `p` (draw among those
    /// present).
    pub(crate) fn cart_container_at(&mut self, p: P) -> Option<i32> {
        let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        self.cart_container_in(&rc_physics::Aabb { min: [x, y, z], max: [x + 1.0, y + 1.0, z + 1.0] })
    }

    /// Container vehicle touching the box `b` (draw among those present).
    pub(crate) fn cart_container_in(&mut self, b: &rc_physics::Aabb) -> Option<i32> {
        // Called every tick by any hopper without a neighbouring container block: two passes without
        // allocation (count, then take the nth).
        let hit = |c: &&Cart| !c.removed && c.kind.container_size() > 0 && c.bbox().intersects(b);
        let n = self.carts.list.iter().flatten().map(|c| &**c).filter(hit).count();
        if n == 0 {
            return None;
        }
        let k = self.bs.rng.next_int_bound(n as i32) as usize;
        self.carts.list.iter().flatten().map(|c| &**c).filter(hit).nth(k).map(|c| c.id)
    }

    /// Hopper (block or minecart) under a container vehicle: one item from the first slot that
    /// passes.
    pub(crate) fn hopper_pull_from_cart(&mut self, into: &mut HopperReceiver, cid: i32) -> bool {
        let Some((ci, mut c)) = self.cart_take(cid) else { return false };
        self.cart_unpack_loot(&mut c, false);
        let mut moved = false;
        for i in 0..c.items.len() {
            let Some(s) = c.items[i].clone() else { continue };
            if self.hopper_receive_one(into, &s.to_nbt(None)) {
                if let Some(x) = c.items[i].as_mut() {
                    x.count -= 1;
                    if x.count <= 0 {
                        c.items[i] = None;
                    }
                }
                moved = true;
                break;
            }
        }
        self.cart_put(ci, c);
        moved
    }

    /// Hopper `p` that pours into a container minecart: one item, first slot that passes.
    pub(crate) fn hopper_push_into_cart(&mut self, p: P, cid: i32) -> bool {
        let Some((ci, mut c)) = self.cart_take(cid) else { return false };
        self.cart_unpack_loot(&mut c, false);
        let full = c.items.iter().all(|s| s.as_ref().is_some_and(|s| s.count >= self.life.items.max_stack(s)));
        let mut moved = false;
        if !full {
            let mut slots = self.slots(p);
            for i in 0..slots.len() {
                let Some(it) = slots[i].clone() else { continue };
                let Some(st) = Stack::from_nbt(&it) else { continue };
                if self.cart_insert(&mut c, Stack { count: 1, ..st }).is_none() {
                    let n = crate::nbtio::int(&it, "count").unwrap_or(1) - 1;
                    if n <= 0 {
                        slots[i] = None;
                    } else if let Some(x) = &mut slots[i] {
                        crate::nbtio::set(x, "count", Nbt::Int(n as i32));
                    }
                    self.store_slots(p, &slots);
                    moved = true;
                    break;
                }
            }
        }
        self.cart_put(ci, c);
        moved
    }

    /// A dropper pours one `item` into the container vehicle `cid`: the first slot that takes it
    /// (sealed loot drawn first). True if it went in.
    pub(crate) fn pour_one_into_cart(&mut self, cid: i32, item: &Stack) -> bool {
        let Some((ci, mut c)) = self.cart_take(cid) else { return false };
        self.cart_unpack_loot(&mut c, false);
        let poured = self.cart_insert(&mut c, Stack { count: 1, ..item.clone() }).is_none();
        self.cart_put(ci, c);
        poured
    }

    // ---------- Detector rail ----------

    /// Minecarts (never boats) on the detector rail `p` (box reduced by 0.2).
    fn carts_on_detector(&self, p: P) -> impl Iterator<Item = &Cart> {
        let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        let b = rc_physics::Aabb { min: [x + 0.2, y, z + 0.2], max: [x + 0.8, y + 0.8, z + 0.8] };
        self.carts
            .list
            .iter()
            .flatten()
            .filter(move |c| !c.removed && !c.kind.is_boat() && c.bbox().intersects(&b))
            .map(|b| &**b)
    }

    /// Minecart entered an unpowered detector rail.
    pub(crate) fn detector_rail_inside(&mut self, p: P) {
        let s = self.get(p);
        if self.view().kind(s) == crate::blocks::Kind::DetectorRail && !self.view().get_bool(s, PropKey::Powered) {
            self.detector_check(p, s);
        }
    }

    /// Scheduled tick of the powered detector rail.
    pub(crate) fn detector_rail_tick(&mut self, s: u32, p: P) {
        if self.view().get_bool(s, PropKey::Powered) {
            self.detector_check(p, s);
        }
    }

    /// State updated (connected rails, neighbours, below), tick at 20 if pressed,
    /// comparator output notified.
    fn detector_check(&mut self, p: P, s: u32) {
        // The ticking minecart is out of the list: it counts too (caller in progress).
        let pressed = self.carts_on_detector(p).next().is_some() || self.detector_ticking_cart(p);
        let was = self.view().get_bool(s, PropKey::Powered);
        let b = self.view().block(s);
        if pressed != was {
            let ns = self.view().set_bool(s, PropKey::Powered, pressed);
            self.set_block(p, ns, flag::ALL);
            for q in self.rail_connections(p, ns) {
                let qs = self.get(q);
                let qb = self.view().block(qs);
                self.neighbor_changed(qs, q, qb, false, None);
            }
            self.update_neighbors_at(p, b);
            self.update_neighbors_at([p[0], p[1] - 1, p[2]], b);
        }
        if pressed {
            self.schedule_tick(p, b, 20);
        }
        self.update_neighbour_for_output_signal(p, b);
    }

    /// Comparator output of a powered detector rail: success of a command block minecart, otherwise
    /// fill of a container minecart, otherwise 0.
    pub(crate) fn detector_analog(&self, p: P, s: u32) -> i32 {
        if !self.view().get_bool(s, PropKey::Powered) {
            return 0;
        }
        if let Some(c) = self.carts_on_detector(p).find(|c| c.kind == CKind::Command) {
            return crate::nbtio::int(&c.nbt, "SuccessCount").unwrap_or(0) as i32;
        }
        if let Some(c) = self.carts_on_detector(p).find(|c| matches!(c.kind, CKind::Chest | CKind::Hopper)) {
            return self.cart_signal(c);
        }
        0
    }

    /// Minecart being ticked (out of the list) placed on detector `p` (a boat never presses it).
    fn detector_ticking_cart(&self, p: P) -> bool {
        self.carts.ticking.is_some_and(|(t, kind)| {
            if kind.is_boat() {
                return false;
            }
            let b = super::bbox_of(kind, t);
            let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
            let d = rc_physics::Aabb { min: [x + 0.2, y, z + 0.2], max: [x + 0.8, y + 0.8, z + 0.8] };
            b.intersects(&d)
        })
    }

    // ---------- Explosions ----------

    /// Blast on the minecarts: damage (the TNT minecart
    /// is primed), push according to the visible part; ignored if a mob is the author and
    /// `mob_griefing` is false.
    pub(crate) fn carts_explosion_hit(&mut self, center: [f64; 3], radius: f32, exclude: Option<i32>, ty: &str, by: Option<Ent>) {
        if matches!(by, Some(Ent::Mob(_))) && !self.rule("minecraft:mob_griefing", true) {
            return;
        }
        // No entity is touched by an explosion without a radius (`explosion_power:0`), like the
        // game: at its very centre the relative distance would not be a number.
        if radius < 1.0e-5 {
            return;
        }
        let diameter = f64::from(radius * 2.0);
        for i in 0..self.carts.list.len() {
            let Some(c) = &self.carts.list[i] else { continue };
            if c.removed || Some(c.id) == exclude {
                continue;
            }
            let offset = [c.pos[0] - center[0], c.pos[1] - center[1], c.pos[2] - center[2]];
            let dist = (offset[0] * offset[0] + offset[1] * offset[1] + offset[2] * offset[2]).sqrt() / diameter;
            if dist > 1.0 {
                continue;
            }
            // Taken out of the list while it is hurt (the hurt reads the server).
            let Some(mut c) = self.carts.list[i].take() else { continue };
            let eye = c.pos[1] + f64::from(0.595f32);
            // A minecart at the centre is still hurt (zero push), like the game.
            let dir = crate::mobs::mth::normalize([c.pos[0] - center[0], eye - center[1], c.pos[2] - center[2]]);
            let exposure = f64::from(self.seen_percent(center, &c.bbox()));
            let power = (1.0 - dist) * exposure;
            let damage = ((power * power + power) / 2.0 * 7.0 * diameter + 1.0) as f32;
            if self.blast_may_hurt_object(c.uuid) {
                self.cart_hurt(&mut c, ty, damage, by);
            }
            c.vel = [c.vel[0] + dir[0] * power, c.vel[1] + dir[1] * power, c.vel[2] + dir[2] * power];
            c.needs_sync = true;
            self.carts.list[i] = Some(c);
        }
    }

    /// Knockback alone of a burst (wind) on the minecarts, × `mult`.
    pub(crate) fn carts_blast_push(&mut self, center: [f64; 3], radius: f32, mult: f64) {
        // Same exception as [`Self::carts_explosion_hit`].
        if radius < 1.0e-5 {
            return;
        }
        let double = f64::from(radius * 2.0);
        for i in 0..self.carts.list.len() {
            let Some(c) = &self.carts.list[i] else { continue };
            if c.removed {
                continue;
            }
            let dist = crate::mobs::mth::dist2(c.pos, center).sqrt() / double;
            if dist > 1.0 {
                continue;
            }
            let dir = crate::mobs::mth::normalize([c.pos[0] - center[0], c.pos[1] + f64::from(0.595f32) - center[1], c.pos[2] - center[2]]);
            let kp = (1.0 - dist) * f64::from(self.seen_percent(center, &c.bbox())) * mult;
            let Some(c) = self.carts.list[i].as_mut() else { continue };
            c.vel = [c.vel[0] + dir[0] * kp, c.vel[1] + dir[1] * kp, c.vel[2] + dir[2] * kp];
            c.needs_sync = true;
        }
    }

    // ---------- Command block ----------

    /// Pending command of a command block minecart (put back in the list).
    pub(crate) fn cart_run_pending_command(&mut self, id: i32) {
        let Some(c) = self.cart_mut(id) else { return };
        let Some((pos, rot)) = c.pending_command.take() else { return };
        self.command_cart_perform(id, pos, rot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::probe::Probe;
    use crate::mobs::tests_spawn_paths::add_guest;
    use crate::tests_g3f13::{finish, open};

    /// In the air, beyond the reach of a blast of power 4 around the players.
    const AT: [f64; 3] = [30.5, -50.0, 0.5];

    fn cmd(p: &mut Probe, c: &str) {
        let src = p.s.server_source();
        assert!(p.s.perform(src, c).0, "command refused: {c}");
    }

    fn summon_cart(p: &mut Probe, kind: &str, nbt: &str) -> i32 {
        cmd(p, &format!("summon minecraft:{kind} {} {} {} {{NoGravity:1b{nbt}}}", AT[0], AT[1], AT[2]));
        p.s.carts.list.iter().flatten().last().map(|c| c.id).expect("summoned")
    }

    fn tick(p: &mut Probe) {
        p.s.game_tick();
        p.s.tick += 1;
    }

    /// The installed player breaks the TNT minecart `id` while it rolls, which lights it.
    fn hit_while_rolling(s: &mut Server, id: i32) {
        let (i, mut c) = s.cart_take(id).expect("minecart");
        c.vel = [0.2, 0.0, 0.0];
        s.cart_hurt(&mut c, "minecraft:player_attack", 5.0, Some(Ent::Player));
        c.vel = [0.0; 3];
        s.cart_put(i, c);
    }

    fn mob_kills(s: &Server) -> i32 {
        s.stat_value("minecraft:custom", "minecraft:mob_kills")
    }

    /// A pig killed by a TNT minecart that a guest lit counts for that guest, though the minecart
    /// blows up in a tick run with the host installed; for nobody once the guest left. Before: for
    /// the host, both times.
    #[test]
    fn the_blast_of_a_minecart_is_credited_to_the_guest_who_lit_it() {
        for guest_left in [false, true] {
            let (mut p, dir) = open(&format!("cart-lit-by-guest-{guest_left}"));
            let _keep = add_guest(&mut p.s, "Guest", [20.5, -60.0, 20.5]);
            let id = summon_cart(&mut p, "tnt_minecart", "");
            cmd(&mut p, "summon minecraft:pig 32.5 -50 0.5 {NoGravity:1b,NoAI:1b,Health:1f}");
            p.s.as_guest(0, |s| hit_while_rolling(s, id));
            let c = p.s.cart_mut(id).expect("lit, not broken");
            assert!(c.fuse >= 0, "lit by the hit");
            c.fuse = 0;
            if guest_left {
                p.s.lan.as_mut().expect("open").guests.clear();
            }
            tick(&mut p);
            assert!(p.s.cart_ref(id).is_none(), "blown up");
            assert!(p.s.mobs.list.iter().all(|m| m.health <= 0.0), "pig killed");
            assert_eq!(mob_kills(&p.s), 0, "host not credited (guest left: {guest_left})");
            if !guest_left {
                assert_eq!(p.s.as_guest(0, |s| mob_kills(s)), 1, "guest credited");
            }
            p.s.lan_close();
            finish(p, dir);
        }
    }

    /// An explosion without a radius touches no minecart, not even one at its very centre, where
    /// the relative distance is 0 / 0. Before: that one took a damage that is not a number and
    /// broke, or got such a velocity from a burst.
    #[test]
    fn a_blast_without_a_radius_leaves_the_minecart_at_its_centre_alone() {
        let (mut p, dir) = open("cart-blast-no-radius");
        let other = summon_cart(&mut p, "minecart", "");
        let tnt = summon_cart(&mut p, "tnt_minecart", ",fuse:0,explosion_power:0f");
        tick(&mut p);
        assert!(p.s.cart_ref(tnt).is_none(), "blown up");
        p.s.carts_blast_push(AT, 0.0, 1.0);
        let c = p.s.cart_ref(other).expect("minecart at the centre broken");
        assert_eq!((c.pos, c.vel, c.damage, c.hurt_time), (AT, [0.0; 3], 0.0, 0));
        finish(p, dir);
    }

    /// The `tnt_explodes` rule off, the hit that breaks a rolling TNT minecart still sets its short
    /// fuse: it vanishes without a blast when that runs out, like the game.
    #[test]
    fn without_tnt_explosions_the_broken_minecart_vanishes_after_its_short_fuse() {
        let (mut p, dir) = open("cart-no-tnt");
        cmd(&mut p, "gamerule minecraft:tnt_explodes false");
        let id = summon_cart(&mut p, "tnt_minecart", "");
        hit_while_rolling(&mut p.s, id);
        let fuse = p.s.cart_ref(id).expect("still there").fuse;
        assert!((0..=38).contains(&fuse), "short fuse: {fuse}");
        p.s.mobs.rec.vib.log.clear();
        for _ in 0..=fuse {
            assert!(p.s.cart_ref(id).is_some(), "gone before the end of its fuse");
            tick(&mut p);
        }
        assert!(p.s.cart_ref(id).is_none(), "vanished");
        assert!(!p.s.mobs.rec.vib.log.iter().any(|e| e.0 == "minecraft:explode"), "no blast");
        finish(p, dir);
    }

    /// A hopper minecart under a dropped stack: full, it leaves the stack alone without allocating
    /// (it meets it every tick; before: the list of the stacks met and two copies of each); with
    /// a little room it takes a part and goes on searching; with an empty slot it takes the rest.
    #[test]
    fn a_full_hopper_minecart_leaves_the_dropped_stack_without_allocating() {
        let (mut p, dir) = open("cart-hopper-full");
        let stone = |count| Stack { id: "minecraft:stone".into(), count, components: None };
        cmd(&mut p, "summon minecraft:item 30.5 -50 0.5 {NoGravity:1b,Item:{id:\"minecraft:stone\",count:10}}");
        let mut c = Cart::new(CKind::Hopper, -1, AT);
        c.items.fill(Some(stone(64)));
        let zone = c.bbox();
        let on_ground = |p: &Probe| p.s.life.drops.iter().filter(|d| !d.is_removed()).map(|d| d.stack.count).sum::<i32>();
        assert!(!p.s.cart_take_items(&mut c, &zone));
        let before = crate::test_alloc::allocations();
        assert!(!p.s.cart_take_items(&mut c, &zone), "full");
        assert_eq!(crate::test_alloc::allocations() - before, 0, "allocations of a full minecart");
        assert_eq!(on_ground(&p), 10);
        c.items[2] = Some(stone(60));
        assert!(!p.s.cart_take_items(&mut c, &zone), "a stack taken in part does not end the search");
        assert_eq!((on_ground(&p), c.items[2].as_ref().map(|s| s.count)), (6, Some(64)));
        c.items[4] = None;
        assert!(p.s.cart_take_items(&mut c, &zone), "taken whole");
        assert_eq!((on_ground(&p), c.items[4].as_ref().map(|s| s.count)), (0, Some(6)));
        finish(p, dir);
    }

    /// A stack above its maximum size put into an empty slot loses its excess, like the game.
    #[test]
    fn an_oversized_stack_is_cut_by_the_empty_slot_it_fills() {
        let (mut p, dir) = open("cart-oversized");
        let mut c = Cart::new(CKind::Hopper, -1, AT);
        let rest = p.s.cart_insert(&mut c, Stack { id: "minecraft:stone".into(), count: 65, components: None });
        assert!(rest.is_none(), "nothing left over: {rest:?}");
        assert_eq!(c.items.iter().flatten().map(|s| s.count).collect::<Vec<_>>(), [64]);
        finish(p, dir);
    }
}
