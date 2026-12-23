//! Passengers and vehicles (rider placement): mobs
//! ridden by mobs (zombie horse and its zombie, camel husk and its two
//! riders, trap horses), mounted player; tick of passengers by their vehicle, seat,
//! dismounting, packets of the mounted player (`move_vehicle`, `player_input`, mount jump,
//! inventory), navigation lent by the mount to the rider who steers it.

use rc_client::{EntityEvent, Event};
use rc_proto::Reader;
use rc_proto::varint::read_varint;

use super::super::mob::{Ent, Mob, Passenger, add_player_passenger};
use super::super::mth::{DEG, cos, sin};
use super::super::species::Kind;
use super::{dismounts_underwater, handles, is_camel, saddled};
use crate::server::Server;

/// Mounted player: direct vehicle, delay before remounting, keys held, last safe position of the
/// piloted vehicle.
#[derive(Debug, Clone, Default)]
pub struct PlayerRide {
    pub vehicle: Option<i32>,
    pub boarding_cooldown: i32,
    pub keys: u8,
    /// Closing in progress: the player's vehicle is not written into the chunks.
    pub unloading: bool,
    /// Place of the piloted vehicle after the last movement accepted from its pilot.
    pub last_good: [f64; 3],
    /// Its place at the start of the tick (or when mounted), for the guests' speed check.
    pub first_good: [f64; 3],
    /// Tick of the last answer to a pilot of nothing ([`Server::answer_false_pilot`]).
    pub sent_back_at: u64,
}

impl PlayerRide {
    /// The vehicle stands at `pos` and starts the tick, or the ride, from there.
    pub(crate) fn start_from(&mut self, pos: [f64; 3]) {
        self.last_good = pos;
        self.first_good = pos;
    }
}

/// "Vehicle" attachment of a passenger (declared, ×0.5 for a baby, times its scale) on a vehicle
/// `vehicle_width` wide: a spider sits lower on one no wider than itself.
pub(crate) fn vehicle_attach(rider: Option<&Mob>, vehicle_width: f32) -> f64 {
    let Some(r) = rider else { return 0.6 };
    if matches!(r.kind, Kind::Spider | Kind::CaveSpider) && vehicle_width <= r.width() {
        return if r.kind == Kind::Spider { 0.3125 } else { 0.218_75 } * r.scale;
    }
    // F13: piglins (babies: own attachment).
    if let Some(v) = super::super::piglins::vehicle_attach(r) {
        return v * r.scale;
    }
    let off = match r.kind {
        Kind::Zombie
        | Kind::Husk
        | Kind::ZombieVillager
        | Kind::Skeleton
        | Kind::Stray
        | Kind::Bogged
        | Kind::Parched => -0.7,
        Kind::Giant => -3.75,
        Kind::Phantom => -0.125,
        // F07: illagers (ravager riders), vex.
        Kind::Pillager | Kind::Vindicator | Kind::Evoker | Kind::Illusioner => -0.6,
        Kind::Vex => 0.04,
        // F12: wither skeleton.
        Kind::WitherSkeleton => -0.875,
        _ => 0.0,
    };
    -off * if r.is_baby() { 0.5 } else { 1.0 } * r.scale
}

/// Declared "passenger" attachment point (before rotation), current dimensions.
fn declared_point(v: &Mob) -> [f64; 3] {
    let baby = v.is_baby();
    let point = match v.kind {
        Kind::Horse => [0.0, if baby { f64::from((1.6f32 - 0.125) * 0.7) } else { 1.443_75 }, 0.0],
        Kind::SkeletonHorse | Kind::ZombieHorse => {
            [0.0, if baby { f64::from((1.6f32 - 0.25) * 0.7) } else { 1.318_75 }, 0.0]
        }
        Kind::Donkey | Kind::Mule => {
            let h = if v.kind == Kind::Donkey { 1.5f32 } else { 1.6 };
            if baby {
                [0.0, f64::from((h + 0.031_25) * 0.5), f64::from(-0.3125f32 * 0.5)]
            } else {
                [0.0, if v.kind == Kind::Donkey { 1.1125 } else { 1.2125 }, 0.0]
            }
        }
        Kind::Llama | Kind::TraderLlama => {
            let s = if baby { 0.5 } else { 1.0 };
            [0.0, 1.37 * s, -0.3 * s]
        }
        // F07: ravager (raid rider).
        Kind::Ravager => [0.0, 2.2625, -0.0625],
        // F09: nautiluses (baby: 0.5).
        Kind::Nautilus | Kind::ZombieNautilus => [0.0, if baby { 0.5 } else { f64::from(1.1375f32) }, 0.0],
        // F12: baby strider (own attachment 0.65625; the adult keeps its height).
        Kind::Strider if baby => [0.0, 0.656_25, 0.0],
        // F13: hoglin, zoglin, piglins.
        k if super::super::piglins::handles(k) && super::super::piglins::passenger_point(v).is_some() => {
            super::super::piglins::passenger_point(v).unwrap_or_default()
        }
        // W8c: declared attachments of the pig and the wolf (baby: half).
        Kind::Pig => [0.0, 0.868_75 * if baby { 0.5 } else { 1.0 }, 0.0],
        Kind::Wolf => {
            let s = if baby { 0.5 } else { 1.0 };
            [0.0, 0.818_75 * s, -0.0625 * s]
        }
        _ => return [0.0, f64::from(v.height()), 0.0],
    };
    point.map(|c| c * v.scale)
}

/// Average of the declared "passenger" attachment points, without rotation (where sheared
/// equipment falls).
pub(crate) fn passenger_average(v: &Mob) -> [f64; 3] {
    if v.kind == Kind::HappyGhast {
        let pts: Vec<[f64; 3]> =
            (0..4).filter_map(|r| super::super::recent::happy_ghast::passenger_point(v, r)).collect();
        let n = pts.len().max(1) as f64;
        return std::array::from_fn(|i| pts.iter().map(|p| p[i]).sum::<f64>() / n);
    }
    declared_point(v)
}

/// Rotation by −yaw around Y.
fn y_rot(p: [f64; 3], yaw: f32) -> [f64; 3] {
    let a = -yaw * DEG;
    let (s, c) = (f64::from(sin(a)), f64::from(cos(a)));
    [p[0] * c + p[2] * s, p[1], p[2] * c - p[0] * s]
}

/// Seat height of the camel according to the pose.
pub fn camel_anchor(v: &Mob, front: bool, game_time: i64, height: f32, scale: f32) -> f64 {
    let age_off = if v.is_baby() { 0.093_75 } else { 0.375 };
    let mut base = f64::from(height) - age_off;
    let d = scale * 1.43;
    let drop = d - scale * 0.2;
    let bottom = d - drop;
    let sitting = v.mount.last_pose_tick < 0;
    let time = game_time - v.mount.last_pose_tick.abs();
    let transition = time < if sitting { 40 } else { 52 };
    if transition {
        let duration = if sitting { 40.0 } else { 52.0 };
        let (half, flex) = if sitting {
            (28.0, if front { 0.5 } else { 0.1 })
        } else {
            (if front { 24.0 } else { 32.0 }, if front { 0.6 } else { 0.35 })
        };
        let t = (time as f32).clamp(0.0, duration);
        let first = t < half;
        let part = if first { t / half } else { (t - half) / (duration - half) };
        let flex_pt = d - flex * drop;
        let lerp = |a: f32, b: f32| a + part * (b - a);
        base += f64::from(if sitting {
            if first { lerp(d, flex_pt) } else { lerp(flex_pt, bottom) }
        } else if first {
            lerp(bottom - d, bottom - flex_pt)
        } else {
            lerp(bottom - flex_pt, 0.0)
        });
    }
    if sitting && !transition {
        base += f64::from(bottom);
    }
    base
}

/// Room for one more passenger on mob `v`: three on a camel, four on a happy ghast, one elsewhere.
pub(crate) fn mount_has_room(v: &Mob) -> bool {
    let riders = v.mount.passengers.len();
    if is_camel(v.kind) {
        riders <= 2
    } else {
        riders < super::super::recent::happy_ghast::max_passengers(v).unwrap_or(1)
    }
}

/// Where whatever gets on `v` turns, if `v` is of the horse family, llamas and camels included: as
/// the head of `v` one tick earlier. Just created or read, it has no earlier head yaw yet: south.
pub(crate) fn rider_facing(v: &Mob) -> Option<[f32; 2]> {
    handles(v.kind).then(|| [v.head_yaw_o % 360.0, v.pitch_o.clamp(-90.0, 90.0)])
}

/// Mob `rider`, just put on `v`, turns as [`rider_facing`] says; its head does not.
pub(crate) fn mob_faces_like_mount(rider: &mut Mob, v: &Mob) {
    if let Some([yaw, pitch]) = rider_facing(v) {
        (rider.yaw, rider.pitch) = (yaw, pitch);
    }
}

impl Server {
    /// Attachment point of the passenger of rank `rank`, rotated.
    pub(crate) fn passenger_point(&self, v: &Mob, rank: usize, rider_animal: bool) -> [f64; 3] {
        // F14: happy ghast, four seats.
        if let Some(p) = super::super::recent::happy_ghast::passenger_point(v, rank) {
            return y_rot(p, v.yaw);
        }
        if is_camel(v.kind) {
            let scale = super::age_scale(v) * v.scale as f32;
            let count = v.mount.passengers.len();
            let front = rank == 0;
            let h = v.height();
            let y = if v.removed { 0.01 } else { camel_anchor(v, front, self.time, h, scale) };
            let mut z = 0.5f32;
            if count > 1 {
                if !front {
                    z = -0.7;
                }
                if rider_animal {
                    z += 0.2;
                }
            }
            return y_rot([0.0, y, f64::from(z * scale)], v.yaw);
        }
        let mut p = declared_point(v);
        if handles(v.kind) && !super::is_llama(v.kind) {
            // Rearing: old value of the animation, scale and age scale.
            let a = f64::from(v.mount.stand_anim_o * (v.scale as f32 * super::age_scale(v)));
            p[1] += 0.15 * a;
            p[2] += -0.7 * a;
        }
        if v.kind.is_cube() {
            // A cube's rider sits a little into it.
            p[1] -= 0.015_625 * f64::from(v.cube.size) * f64::from(v.scale as f32 * super::age_scale(v));
        }
        y_rot(p, v.yaw)
    }

    /// Seat of a passenger (feet): vehicle position + point − passenger attachment.
    pub(crate) fn seat_of(&self, v: &Mob, rank: usize, rider: Option<&Mob>) -> [f64; 3] {
        let animal = rider.is_some_and(|r| r.kind.is_animal());
        let p = self.passenger_point(v, rank, animal);
        let a = vehicle_attach(rider, v.width());
        [v.pos()[0] + p[0], v.pos()[1] + p[1] - a, v.pos()[2] + p[2]]
    }

    /// The installed player as a passenger.
    pub(crate) fn player_passenger(&self) -> Passenger {
        Passenger::Player(self.player_id)
    }

    /// Entry of living entity `e` in a passenger list (`Ent::Player`: the installed player's).
    pub(crate) fn as_passenger(&self, e: Ent) -> Passenger {
        match e {
            Ent::Player => self.player_passenger(),
            Ent::Mob(id) => Passenger::Mob(id),
        }
    }

    /// Does a player pilot this vehicle (saddled, player first)?
    pub(crate) fn player_controls(v: &Mob) -> bool {
        ((handles(v.kind) || super::super::sealife::is_nautilus(v.kind))
            && saddled(v)
            && v.mount.passengers.first().is_some_and(|p| p.is_player()))
            // F12: saddled strider (warped fungus on a stick) or pig (carrot on a stick),
            // player first holding its stick.
            || super::super::nether::strider::player_controls(v)
            // F14: harnessed happy ghast, outside immobility.
            || super::super::recent::happy_ghast::player_controls(v)
    }

    /// Does the installed player pilot this vehicle: a player pilots it and that player is the
    /// installed one (its steering packets count; a second player on the mount does not steer).
    pub(crate) fn installed_player_controls(&self, v: &Mob) -> bool {
        Self::player_controls(v) && v.mount.passengers.first() == Some(&self.player_passenger())
    }

    /// Mob that steers this vehicle (→ mob), without AI cut;
    /// a passenger of the `non_controlling_rider` tag does not steer.
    pub(crate) fn mob_controller(v: &Mob) -> Option<i32> {
        if Self::player_controls(v) || v.no_ai {
            return None;
        }
        match v.mount.passengers.first() {
            Some(Passenger::Mob(id)) if !v.mount.passive_riders.contains(id) => Some(*id),
            _ => None,
        }
    }

    /// Cut goal flags: movement, jump, look if a
    /// mob steers.
    pub(crate) fn control_flags(v: &Mob) -> u8 {
        use super::super::goals::{JUMP, LOOK, MOVE};
        if Self::mob_controller(v).is_some() { MOVE | JUMP | LOOK } else { 0 }
    }

    // ---------- Mounting ----------

    /// The player mounts the mount: free space, player first, seat, teleportation.
    pub(crate) fn player_start_riding(&mut self, m: &mut Mob) -> bool {
        if self.mobs.mounts.riding.vehicle == Some(m.id)
            || self.sneaking
            || self.mobs.mounts.riding.boarding_cooldown > 0
        {
            return false;
        }
        if !mount_has_room(m) {
            return false;
        }
        self.player_gets_off_first();
        self.mobs.mounts.riding.vehicle = Some(m.id);
        self.player_stands_up_to_ride();
        self.tell_players_aboard(m.id, None);
        let me = self.player_passenger();
        add_player_passenger(&mut m.mount.passengers, me);
        self.player_faces_like_mount(m);
        // `entity_mount` event to the mount, emitted by the player.
        self.game_event_at("minecraft:entity_mount", m.pos(), Some(Ent::Player));
        let rank = m.mount.passengers.iter().position(|p| *p == me).unwrap_or(0);
        let seat = self.seat_of(m, rank, None);
        self.mobs.mounts.riding.start_from(m.pos());
        self.teleport_to(seat);
        self.last_good = seat;
        // The new rider learns the mount's effects (its client pilots with them).
        self.send_mount_effects_to_new_rider(m);
        self.send_passengers(m);
        true
    }

    /// The installed player on an animal of the horse family looks where it looks, as its own client
    /// shows it; on another mount, it keeps its view.
    pub(crate) fn player_faces_like_mount(&mut self, m: &Mob) {
        if handles(m.kind) {
            (self.yaw, self.pitch) = (m.head_yaw, m.pitch);
        }
    }

    /// Mob that mounts another (forced or not); true if mounted.
    pub(crate) fn mob_start_riding(&mut self, rider: &mut Mob, v: &mut Mob, force: bool) -> bool {
        super::super::end::shulker::asked_to_ride(rider);
        if rider.mount.vehicle == Some(v.id) {
            return false;
        }
        if !force && (rider.mount.boarding_cooldown > 0 || !mount_has_room(v)) {
            return false;
        }
        rider.mount.vehicle = Some(v.id);
        let first = v.mount.passengers.is_empty();
        v.mount.passengers.push(Passenger::Mob(rider.id));
        super::super::recent::happy_ghast::on_passenger_added(self, v, first);
        // G4-F07a: a mob that starts riding drops its lead (item on the ground).
        if super::super::leash::is_leashed(rider) {
            self.leash_drop(rider, true, true);
        }
        if rider.kind.non_controlling_rider() {
            v.mount.passive_riders.push(rider.id);
        }
        let rank = v.mount.passengers.len() - 1;
        rider.set_pos(self.seat_of(v, rank, Some(rider)));
        rider.old = rider.pos();
        mob_faces_like_mount(rider, v);
        self.tell_players_aboard(v.id, Some(rider));
        true
    }

    /// Something just mounted `vehicle`: every player that vehicle carries, even through another
    /// passenger, gets its `started_riding` trigger at its own tick. `rider`: the mob that mounted,
    /// when it is out of the list.
    pub(crate) fn tell_players_aboard(&mut self, vehicle: i32, rider: Option<&Mob>) {
        let aboard = |sv: &Server, mut on: Option<i32>| {
            for _ in 0..16 {
                match on {
                    None => return false,
                    Some(id) if id == vehicle => return true,
                    Some(id) => {
                        on = match rider {
                            Some(r) if r.id == id => r.mount.vehicle,
                            _ => {
                                let mob = sv.mobs.mob_ref_any(id).and_then(|m| m.mount.vehicle);
                                mob.or_else(|| sv.rides.vehicle_of(id))
                            }
                        }
                    }
                }
            }
            false
        };
        if aboard(self, self.player_seat_or_vehicle()) {
            self.prog.ride_started = true;
        }
        let seats: smallvec::SmallVec<[Option<usize>; 8]> =
            self.kept_players().filter(|(_, c)| aboard(self, c.vehicle_id())).map(|(seat, _)| seat).collect();
        for seat in seats {
            self.as_player(seat, |sv| sv.prog.ride_started = true);
        }
    }

    // ---------- Dismounting ----------

    /// Dismount location according to the vehicle's species: own rule (strider, happy ghast),
    /// sides of the equine (leading hand first, then the other, otherwise its position),
    /// neighbouring cells for the other animals, top of the box for the rest.
    pub(crate) fn dismount_location(&self, v: &Mob, width: f32, poses: &[(f32, f32)]) -> [f64; 3] {
        // F12: the strider looks for a lava-free floor around the passenger's gaze.
        if v.kind == Kind::Strider {
            return super::super::nether::strider::dismount_location(self, v, width, poses, self.yaw);
        }
        // F14: happy ghast, top of the box.
        if let Some(p) = super::super::recent::happy_ghast::dismount_location(v) {
            return p;
        }
        // Horse family (camels and llamas included): sides of the animal.
        if handles(v.kind) {
            for side in [90.0f32, -90.0] {
                let dir = escape_vector(f64::from(v.width()), f64::from(width), v.yaw + side);
                if let Some(p) = self.dismount_in_direction(v, dir, width, poses) {
                    return p;
                }
            }
            return v.pos();
        }
        // Other animals (pig, chicken, nautiluses…): cells around, following the facing direction.
        if v.kind.is_animal() {
            return self.animal_dismount_location(v, poses);
        }
        // The rest (spider, ravager…): top of the box.
        [v.pos()[0], v.bbox().max[1], v.pos()[2]]
    }

    /// Dismount from an animal: for each passenger pose, the eight neighbouring cells (right,
    /// left, behind, ahead, in the minecart's diagonal order) at the animal's level, low floor
    /// and free room; otherwise the top of the box.
    fn animal_dismount_location(&self, v: &Mob, poses: &[(f32, f32)]) -> [f64; 3] {
        let (dx, dz) = crate::mobs::mth::facing(v.yaw);
        let offsets = crate::minecart::use_::offsets_for([dx, dz]);
        let b = v.block_pos();
        for &(w, h) in poses {
            for o in offsets {
                let t = [b[0] + o[0], b[1], b[2] + o[1]];
                let floor = self.block_floor_height(t);
                if !(floor.is_finite() && floor < 1.0) {
                    continue;
                }
                let loc = [f64::from(t[0]) + 0.5, f64::from(t[1]) + floor, f64::from(t[2]) + 0.5];
                let bb = Mob::bbox_at(loc, w, h);
                if rc_physics::is_free(&self.world(), &bb) && self.box_in_border(&bb) {
                    return loc;
                }
            }
        }
        [v.pos()[0], v.bbox().max[1], v.pos()[2]]
    }

    fn dismount_in_direction(&self, v: &Mob, dir: [f64; 3], width: f32, poses: &[(f32, f32)]) -> Option<[f64; 3]> {
        let tx = v.pos()[0] + dir[0];
        let ty = v.bbox().min[1];
        let tz = v.pos()[2] + dir[2];
        let limit = v.bbox().max[1] + 0.75;
        for &(w, h) in poses {
            let mut by = ty.floor() as i32;
            let (bx, bz) = (tx.floor() as i32, tz.floor() as i32);
            loop {
                let floor = self.block_floor_height([bx, by, bz]);
                if f64::from(by) + floor > limit {
                    break;
                }
                if floor.is_finite() && floor < 1.0 {
                    let loc = [tx, f64::from(by) + floor, tz];
                    let b = Mob::bbox_at(loc, w.max(width), h);
                    // Free space and within the world border.
                    if rc_physics::is_free(&self.world(), &b) && self.box_in_border(&b) {
                        return Some(loc);
                    }
                }
                by += 1;
                if f64::from(by) >= limit {
                    break;
                }
            }
        }
        None
    }

    /// Top of the shape, otherwise that of the one below − 1 (−∞ if low).
    pub(crate) fn block_floor_height(&self, p: [i32; 3]) -> f64 {
        if let Some(t) = self.collision_top(p) {
            return t;
        }
        match self.collision_top([p[0], p[1] - 1, p[2]]) {
            Some(b) if b >= 1.0 => b - 1.0,
            _ => f64::NEG_INFINITY,
        }
    }

    /// The player dismounts: teleported to the dismount location.
    pub(crate) fn player_stop_riding(&mut self) {
        let Some(target) = self.player_unmount() else { return };
        self.set_down_from_vehicle(target);
    }

    /// Before riding something else, the player gets off what it rides: a mob, a minecart or a
    /// boat, a cushion.
    pub(crate) fn player_gets_off_first(&mut self) {
        self.player_stop_riding();
        self.player_stop_riding_cart();
        self.cushion_stand_up();
    }

    /// The installed player's own client told at once who is left on `vehicle`, which the player has
    /// just left: a client that still believes itself seated ignores the position of the teleport
    /// that follows. The other players learn it at the tracking pass.
    pub(crate) fn tell_left_vehicle(&self, vehicle: i32, passengers: Vec<i32>) {
        let _ = self.send_to_current(Event::Entity(EntityEvent::Passengers { vehicle, passengers }));
    }

    /// The installed player put at `target`, where it gets off: its client keeps its velocity (the
    /// knockback of the hit that unseated it) and its view.
    pub(crate) fn set_down_from_vehicle(&mut self, target: [f64; 3]) {
        use crate::dims::rel;
        self.send_relative_teleport(target, 0.0, 0.0, rel::DELTA | rel::ROTATION);
        self.last_good = target;
    }

    /// The player leaves any mount, mob, cushion or minecart, without being repositioned
    /// (the vehicle's dismount): teleportation, respawn, dimension change; the following position
    /// is set by the caller.
    pub(crate) fn player_remove_vehicle(&mut self) {
        self.player_unmount();
        self.cushion_unseat();
        self.cart_remove_player(); // G5-F06
    }

    /// Exit from the mob vehicle; returns the dismount location.
    fn player_unmount(&mut self) -> Option<[f64; 3]> {
        let vid = self.mobs.mounts.riding.vehicle.take()?;
        self.mobs.mounts.riding.boarding_cooldown = 0; // A forced dismount of the player resets the delay to 0
        let poses = self.player_dismount_sizes();
        let target = match self.mob_index(vid) {
            Some(i) => {
                let mut v = self.mobs.list.take(i).expect("vehicle");
                let me = self.player_passenger();
                v.mount.passengers.retain(|p| *p != me);
                self.remove_mount_effects_from_old_rider(&v);
                self.tell_left_vehicle(v.id, self.passenger_ids(&v));
                super::super::recent::happy_ghast::on_passenger_removed(self, &mut v);
                let t = if v.removed { self.pos } else { self.dismount_location(&v, self.player_dims().0 as f32, &poses) };
                // `entity_dismount` event to the former mount, emitted by the player.
                self.game_event_at("minecraft:entity_dismount", v.pos(), Some(Ent::Player));
                self.mobs.list.put(i, v);
                t
            }
            None => self.pos,
        };
        Some(target)
    }

    /// Variant when the vehicle is already out of the list.
    pub(crate) fn player_dismount_from(&mut self, v: &mut Mob) {
        if self.mobs.mounts.riding.vehicle != Some(v.id) {
            return;
        }
        self.mobs.mounts.riding.vehicle = None;
        self.mobs.mounts.riding.boarding_cooldown = 0; // A forced dismount of the player resets the delay to 0
        let me = self.player_passenger();
        v.mount.passengers.retain(|p| *p != me);
        self.remove_mount_effects_from_old_rider(v);
        self.tell_left_vehicle(v.id, self.passenger_ids(v));
        super::super::recent::happy_ghast::on_passenger_removed(self, v);
        let poses = self.player_dismount_sizes();
        let width = self.player_dims().0 as f32;
        let target = if v.removed { self.pos } else { self.dismount_location(v, width, &poses) };
        self.game_event_at("minecraft:entity_dismount", v.pos(), Some(Ent::Player));
        self.set_down_from_vehicle(target);
    }

    /// The installed player gets off whatever carries it: a mount, a minecart or boat, a cushion;
    /// false on foot.
    pub(crate) fn player_leave_any_vehicle(&mut self) -> bool {
        if self.mobs.mounts.riding.vehicle.is_some() {
            self.player_stop_riding();
        } else if self.pcart.vehicle.is_some() {
            self.player_stop_riding_cart();
        } else if self.deco.seat.is_some() {
            self.cushion_stand_up();
        } else {
            return false;
        }
        true
    }

    /// Mob `m` (out of the list) gets off whatever carries it; false if it rides nothing.
    pub(crate) fn mob_leave_vehicle(&mut self, m: &mut Mob) -> bool {
        let Some(vid) = m.mount.vehicle else { return false };
        if self.rides.carried(m.id) {
            return self.mob_leaves_other(m);
        }
        if let Some(i) = self.mob_index(vid)
            && let Some(mut v) = self.mobs.list.take(i)
        {
            self.mob_dismount_from(m, &mut v);
            self.mobs.list.put(i, v);
            return true;
        }
        let Some((i, mut c)) = self.cart_take(vid) else { return false };
        self.cart_mob_dismount(&mut c, m);
        self.cart_put(i, c);
        true
    }

    /// Game event of mob `rider`, which has just boarded `v`. The riders a spawn sets on their
    /// mount board without it, except those of the skeleton trap and of the camel husk.
    pub(crate) fn mob_mount_event(&mut self, rider: i32, v: &Mob) {
        self.game_event_at("minecraft:entity_mount", v.pos(), Some(Ent::Mob(rider)));
    }

    /// A mob dismounts from its vehicle (out of the list).
    pub(crate) fn mob_dismount_from(&mut self, rider: &mut Mob, v: &mut Mob) {
        v.mount.passengers.retain(|p| *p != Passenger::Mob(rider.id));
        v.mount.passive_riders.retain(|i| *i != rider.id);
        super::super::recent::happy_ghast::on_passenger_removed(self, v);
        rider.mount.vehicle = None;
        rider.mount.boarding_cooldown = 60;
        super::super::end::shulker::got_off(rider);
        // At the vehicle, before the rider is set down (dead or alive, as in the game).
        self.game_event_at("minecraft:entity_dismount", v.pos(), Some(Ent::Mob(rider.id)));
        let poses = [(rider.width(), rider.height())];
        let t = if v.removed || rider.removed { rider.pos() } else { self.dismount_location(v, rider.width(), &poses) };
        rider.place(t);
        rider.old = rider.pos();
        rider.needs_sync = true;
    }

    /// All dismount, the last passenger first (the game's order: it shows in the order of the
    /// dismount game events).
    pub(crate) fn eject_passengers(&mut self, v: &mut Mob) {
        let list = v.mount.passengers.iter().rev().copied().collect();
        self.passengers_get_off(v, list);
    }

    /// The passengers `list` of `v` dismount in that order. Those of a vehicle that goes away do it
    /// from the first to the last.
    pub(crate) fn passengers_get_off(&mut self, v: &mut Mob, list: Vec<Passenger>) {
        for p in list {
            match p {
                // Each player gets off in its own state; its entry goes even when no player holds
                // it any more.
                Passenger::Player(id) => {
                    let _ = self.on_player_by_id(id, |sv| sv.player_dismount_from(v));
                    v.mount.passengers.retain(|q| *q != p);
                }
                Passenger::Mob(id) => {
                    if let Some(i) = self.mob_index(id)
                        && let Some(mut r) = self.mobs.list.take(i)
                    {
                        self.mob_dismount_from(&mut r, v);
                        self.mobs.list.put(i, r);
                    } else {
                        v.mount.passengers.retain(|q| *q != p);
                    }
                }
                Passenger::Other(id) => self.other_leaves_mob(id, v),
            }
        }
    }

    // ---------- Tick ----------

    /// Passenger of a present vehicle: ticked by its vehicle (true), otherwise it dismounts.
    pub(crate) fn ticked_by_vehicle(&mut self, m: &mut Mob) -> bool {
        let Some(vid) = m.mount.vehicle else { return false };
        let me = Passenger::Mob(m.id);
        let ok = self.mob_ref(vid).is_some_and(|v| !v.removed && v.mount.passengers.contains(&me));
        if ok {
            return true;
        }
        // G5-F06: passenger of a minecart, ticked by it.
        if self.cart_ref(vid).is_some_and(|c| c.passengers.contains(&me)) {
            return true;
        }
        if self.rides.carried(m.id) {
            if self.other_pos(vid).is_some() {
                return true;
            }
            self.mob_leaves_other(m);
            return false;
        }
        if let Some(i) = self.mob_index(vid)
            && let Some(mut v) = self.mobs.list.take(i)
        {
            self.mob_dismount_from(m, &mut v);
            self.mobs.list.put(i, v);
        } else {
            m.mount.vehicle = None;
            super::super::end::shulker::got_off(m);
        }
        false
    }

    /// Passengers of vehicle `vid` ticked after it (the passenger's tick → the mounted one's tick),
    /// in list order, then their own passengers.
    pub(crate) fn tick_passengers(&mut self, vid: i32) {
        let Some(list) = self.mob_ref(vid).map(|v| v.mount.passengers.clone()) else { return };
        for p in list {
            match p {
                // Each player passenger is ticked in its own state, once; an entry whose player is
                // gone or rides something else (left for another world) leaves the list.
                Passenger::Player(id) => {
                    let rides = |sv: &mut Server| {
                        let here = sv.mobs.mounts.riding.vehicle == Some(vid);
                        if here {
                            sv.player_ride_tick(vid);
                        }
                        here
                    };
                    if self.on_player_by_id(id, rides) != Some(true)
                        && let Some(v) = self.mobs.get_mut(vid)
                    {
                        v.mount.passengers.retain(|q| *q != p);
                    }
                }
                Passenger::Mob(pid) => {
                    let Some(i) = self.mob_index(pid) else { continue };
                    let Some(mut r) = self.mobs.list.take(i) else { continue };
                    let alive_vehicle = self.mob_ref(vid).is_some_and(|v| !v.removed);
                    if r.removed || r.mount.vehicle != Some(vid) || !alive_vehicle {
                        if let Some(vi) = self.mob_index(vid)
                            && let Some(mut v) = self.mobs.list.take(vi)
                        {
                            self.mob_dismount_from(&mut r, &mut v);
                            self.mobs.list.put(vi, v);
                        }
                        self.mobs.list.put(i, r);
                        continue;
                    }
                    // Zero speed, full tick, then seat.
                    r.vel = [0.0; 3];
                    self.tick_mob(&mut r);
                    // Dismounted during its tick (eyes under water): stays at the dismount location.
                    if r.mount.vehicle == Some(vid)
                        && let Some(v) = self.mob_ref(vid)
                    {
                        let rank = v.mount.passengers.iter().position(|q| *q == p).unwrap_or(0);
                        r.set_pos(self.seat_of(v, rank, Some(&r)));
                        if handles(v.kind) {
                            r.body_yaw = v.body_yaw;
                        }
                    }
                    r.fall_distance = 0.0;
                    self.mobs.list.put(i, r);
                    self.tick_passengers(pid);
                }
                Passenger::Other(id) => self.tick_other_rider(vid, id),
            }
        }
    }

    /// Sneaking → dismounts; otherwise seated on their seat.
    fn player_ride_tick(&mut self, vid: i32) {
        if self.sneaking {
            self.player_stop_riding();
            return;
        }
        // Its world part (mining, demo) at its vehicle's rank, then seated.
        if self.mob_ref(vid).is_some() {
            self.passenger_world_tick();
        }
        let Some(v) = self.mob_ref(vid) else {
            self.mobs.mounts.riding.vehicle = None;
            return;
        };
        let me = self.player_passenger();
        let rank = v.mount.passengers.iter().position(|q| *q == me).unwrap_or(0);
        let seat = self.seat_of(v, rank, None);
        let vehicle_pos = v.pos();
        let key = Self::riding_stat_key(v.kind);
        let before = self.pos;
        if self.teleport.is_none() {
            self.pos = seat;
            self.last_good = seat;
        }
        // Each tick the server takes the mount's position as the last good one of its pilot: a rider
        // who takes over from the one who left, or the pilot of a teleported mount, starts there.
        self.mobs.mounts.riding.start_from(vehicle_pos);
        // G5-F06: travel statistic.
        self.riding_stats(before, key);
    }

    /// Tick of the player outside a vehicle: remount delay.
    pub(crate) fn riding_player_tick(&mut self) {
        if self.mobs.mounts.riding.boarding_cooldown > 0 {
            self.mobs.mounts.riding.boarding_cooldown -= 1;
        }
        if let Some(v) = self.mobs.mounts.riding.vehicle
            && self.mob_ref(v).is_none_or(|m| m.removed)
        {
            self.player_stop_riding();
        }
        // Eyes under water (outside a bubble column) on an animal of the `dismounts_underwater` tag:
        // the player dismounts.
        if let Some(v) = self.mobs.mounts.riding.vehicle
            && let Some(k) = self.mob_ref(v).map(|m| m.kind)
            && dismounts_underwater(k)
        {
            let eye = super::super::mth::block_of([self.pos[0], self.player_eye_y(), self.pos[2]]);
            if self.mob_fluid(eye) == super::super::env::Fluid::Water && self.bname(eye) != "minecraft:bubble_column" {
                self.player_stop_riding();
            }
        }
    }

    /// Same rule for a passenger mob, called by its base tick when its eyes
    /// are in water outside a bubble column.
    pub(crate) fn mob_underwater_dismount(&mut self, m: &mut Mob) {
        let Some(vid) = m.mount.vehicle else { return };
        let Some(i) = self.mob_index(vid) else { return };
        if !self.mobs.list.get(i).is_some_and(|v| dismounts_underwater(v.kind)) {
            return;
        }
        let Some(mut v) = self.mobs.list.take(i) else { return };
        self.mob_dismount_from(m, &mut v);
        self.mobs.list.put(i, v);
    }

    /// Same rule for an armor stand or a mannequin `id`; true if it got off.
    pub(crate) fn other_underwater_dismount(&mut self, id: i32) -> bool {
        let vehicle = self.rides.vehicle_of(id).and_then(|v| self.mob_ref(v));
        vehicle.is_some_and(|v| dismounts_underwater(v.kind)) && self.other_leaves_vehicle(id)
    }

    /// Mount piloted by the player: no server AI or movement; rotation taken from
    /// the player; the camel stands up if the player moves forward.
    pub(crate) fn tick_ridden(&mut self, m: &mut Mob) {
        // F12: strider or pig dash.
        super::super::nether::strider::tick_boost(m);
        if super::super::recent::happy_ghast::tick_ridden(self, m) {
            // F14: the happy ghast catches up 8% of the yaw difference.
            m.vel = [0.0; 3];
            return;
        }
        if is_camel(m.kind) {
            if !super::camel::refuse_to_move(self, m) {
                m.yaw = self.yaw;
                m.pitch = self.pitch * 0.5;
            }
            let forward = self.mobs.mounts.riding.keys & 1 != 0 && self.mobs.mounts.riding.keys & 2 == 0;
            if forward && m.mount.last_pose_tick < 0 && !super::camel::in_transition(self, m) {
                super::camel::stand_up(self, m);
            }
        } else if super::super::sealife::is_nautilus(m.kind) {
            // F09: the nautilus turns by half the difference toward the rider's gaze.
            m.yaw += super::super::mth::wrap(self.yaw - m.yaw) * 0.5;
            m.pitch = self.pitch * 0.5;
        } else {
            m.yaw = self.yaw;
            m.pitch = self.pitch * 0.5;
        }
        m.body_yaw = m.yaw;
        m.head_yaw = m.yaw;
        if self.mobs.mounts.riding.keys & 1 == 0 {
            m.mount.gallop_counter = 0;
        }
        m.vel = [0.0; 3];
    }

    // ---------- Lent navigation ----------

    /// The steering rider borrows the mount's navigation and movement control for the duration
    /// of its goals, and again for its brain and custom step: every request the game makes there
    /// goes to the mount's. Returns the lender's id.
    pub(crate) fn borrow_vehicle_nav(&mut self, rider: &mut Mob) -> Option<i32> {
        let i = self.steered_mount_index(rider)?;
        let v = self.mobs.list.get_mut(i)?;
        std::mem::swap(&mut rider.nav, &mut v.nav);
        std::mem::swap(&mut rider.move_ctl, &mut v.move_ctl);
        Some(v.id)
    }

    /// Place in the mob list of the mount `rider` steers.
    pub(crate) fn steered_mount_index(&self, rider: &Mob) -> Option<usize> {
        let i = self.mob_index(rider.mount.vehicle?)?;
        let steered = Self::mob_controller(self.mobs.list.get(i)?) == Some(rider.id);
        steered.then_some(i)
    }

    /// The mount `rider` steers: the one whose navigation its goals borrow.
    pub(crate) fn steered_mount(&self, rider: &Mob) -> Option<&Mob> {
        self.mobs.list.get(self.steered_mount_index(rider)?)
    }

    pub(crate) fn return_vehicle_nav(&mut self, rider: &mut Mob, vid: Option<i32>) {
        let Some(vid) = vid else { return };
        let Some(i) = self.mob_index(vid) else { return };
        let Some(v) = self.mobs.list.get_mut(i) else { return };
        std::mem::swap(&mut rider.nav, &mut v.nav);
        std::mem::swap(&mut rider.move_ctl, &mut v.move_ctl);
    }

    // ---------- Network ----------

    /// List of passengers (network ids; each player by its own id).
    pub(crate) fn passenger_ids(&self, v: &Mob) -> Vec<i32> {
        v.mount.passengers.iter().map(|p| p.id()).collect()
    }

    pub(crate) fn send_passengers(&self, v: &mut Mob) {
        let ids = self.passenger_ids(v);
        v.mount.sent_passengers = ids.clone();
        let _ = self.send(Event::Entity(EntityEvent::Passengers { vehicle: v.id, passengers: ids }));
    }

    /// End of tick: list changed → `set_passengers`. Compared in place: a ridden mount whose riders
    /// stay builds no list.
    pub(crate) fn track_passengers(&self, v: &mut Mob) {
        if !v.mount.passengers.iter().map(|p| p.id()).eq(v.mount.sent_passengers.iter().copied()) {
            self.send_passengers(v);
        }
    }

    /// Pairing: passengers of the vehicle, vehicle of the passenger, mount attributes.
    pub(crate) fn pair_mount(&self, m: &mut Mob) {
        if !m.mount.passengers.is_empty() {
            self.send_passengers(m);
        }
        // The vehicle may be a mob, a minecart or a boat: told again now that its rider is known.
        if let Some(vid) = m.mount.vehicle
            && let Some(ids) = self
                .mob_ref(vid)
                .map(|v| self.passenger_ids(v))
                .or_else(|| self.cart_ref(vid).map(|c| self.cart_passenger_ids(c)))
        {
            let _ = self.send(Event::Entity(EntityEvent::Passengers { vehicle: vid, passengers: ids }));
        }
        // Any mob: syncable attributes.
        self.send_mount_attributes(m);
    }

    /// Attributes useful to the client for piloting (speed, jump, HP, walk, fall).
    /// Attributes synchronized with the client (pairing, then at every change): those the game
    /// marks as such, modeled or kept as is (scale…).
    pub(crate) fn send_mount_attributes(&self, m: &mut Mob) {
        self.send_mob_attributes(m, false);
    }

    /// Sending of the syncable attributes: all (`changed_only` false) or only those whose
    /// fingerprint changed since the last send (end-of-tick tracking, like the game).
    pub(crate) fn send_mob_attributes(&self, m: &mut Mob, changed_only: bool) {
        use rc_proto_v777::play::{Attribute, Modifier};
        let prints = super::super::mob::syncable_fingerprint(&m.attrs);
        let old = std::mem::replace(&mut m.track.attr_hash, prints);
        let keep = |i: usize| !changed_only || old[i] != prints[i];
        let Some(reg) = self.data.registry("minecraft:attribute") else { return };
        let index = |n: &str| reg.entries.iter().position(|e| e == n).map(|i| i as i32);
        let a = &m.attrs;
        let mut out = Vec::new();
        for (i, name) in super::super::mob::SYNCABLE_MODELED.into_iter().enumerate() {
            if !keep(i) {
                continue;
            }
            let (Some(id), Some(attr)) = (index(name), a.by_name(name)) else { continue };
            let modifiers = attr
                .mods
                .iter()
                .map(|(n, amount, op)| Modifier { id: (*n).into(), amount: *amount, operation: *op })
                .collect();
            out.push(Attribute { id, base: attr.base, modifiers });
        }
        // G5-F04: attributes that exist once used: at pairing only when out of their default state.
        let first_lazy = super::super::mob::SYNCABLE_MODELED.len();
        for (k, (name, (attr, default))) in
            super::super::mob::SYNCABLE_LAZY.into_iter().zip(a.lazy_fields()).enumerate()
        {
            let used = attr.saved || !attr.mods.is_empty() || attr.base != default;
            if if changed_only { !keep(first_lazy + k) } else { !used } {
                continue;
            }
            let Some(id) = index(name) else { continue };
            let modifiers = attr
                .mods
                .iter()
                .map(|(n, amount, op)| Modifier { id: (*n).into(), amount: *amount, operation: *op })
                .collect();
            out.push(Attribute { id, base: attr.base, modifiers });
        }
        let extra = if keep(super::super::mob::EXTRA_PRINT) { &a.extra[..] } else { &[] };
        for e in extra {
            let name = e.get("id").and_then(rc_proto::nbt::Nbt::as_str).unwrap_or("");
            let name = if name.contains(':') { name.to_owned() } else { format!("minecraft:{name}") };
            if !super::super::mob::SYNCABLE_EXTRA.contains(&name.as_str()) {
                continue;
            }
            let Some(id) = index(&name) else { continue };
            let Some((base, mods)) = crate::attrs::kept_entry(m, &name) else { continue };
            let modifiers = mods.into_iter().map(|(id, amount, operation)| Modifier { id, amount, operation }).collect();
            out.push(Attribute { id, base, modifiers });
        }
        if !out.is_empty() {
            let _ = self.send(Event::Attributes { entity: m.id, attributes: out });
        }
    }

    /// Packets of the mounted player, read before the general decoding; true if handled here.
    pub(crate) fn mount_packet(&mut self, p: &[u8]) -> bool {
        let ids = self.peer.ids();
        let mut r = Reader::new(p);
        let Ok(id) = read_varint(&mut r) else { return false };
        let r = &mut r;
        if id == ids.move_vehicle_out {
            use rc_proto::Decode;
            let (Ok(x), Ok(y), Ok(z)) = (f64::decode(r), f64::decode(r), f64::decode(r)) else { return true };
            let (Ok(yaw), Ok(pitch)) = (f32::decode(r), f32::decode(r)) else { return true };
            let on_ground = bool::decode(r).unwrap_or(false);
            self.move_vehicle([x, y, z], yaw, pitch, on_ground);
            true
        } else if id == ids.paddle_boat {
            use rc_proto::Decode;
            let (Ok(left), Ok(right)) = (bool::decode(r), bool::decode(r)) else { return true };
            self.boat_paddles_from_pilot(left, right);
            true
        } else if id == ids.player_input {
            // Keys remembered; the packet then follows the general handling (sneaking).
            self.mobs.mounts.riding.keys = r.u8().unwrap_or(0);
            false
        } else if (self.mobs.mounts.riding.vehicle.is_some() || self.deco.seat.is_some())
            && (id == ids.move_pos || id == ids.move_pos_rot)
        {
            // Passenger: only the rotation counts (in place).
            use rc_proto::Decode;
            let (Ok(x), Ok(y), Ok(z)) = (f64::decode(r), f64::decode(r), f64::decode(r)) else { return true };
            let rot = if id == ids.move_pos_rot { f32::decode(r).ok().zip(f32::decode(r).ok()) } else { None };
            if self.kicked_for_movement(Some([x, y, z]), rot) {
                return true;
            }
            if let Some((yaw, pitch)) = rot {
                self.yaw = super::super::mth::wrap(yaw);
                self.pitch = pitch.clamp(-90.0, 90.0);
            }
            true
        } else {
            false
        }
    }

    /// Player command (`player_command`): 3 jump start, 4 end, 5 inventory.
    pub(crate) fn mount_command(&mut self, action: i32, data: i32) {
        let Some(vid) = self.mobs.mounts.riding.vehicle else { return };
        let Some(i) = self.mob_index(vid) else { return };
        let Some(mut v) = self.mobs.list.take(i) else { return };
        match action {
            3 if self.installed_player_controls(&v) && data > 0 && self.mount_can_jump(&v) => {
                self.handle_start_jump(&mut v)
            }
            5 => self.open_mount_menu(&mut v),
            _ => {}
        }
        self.mobs.list.put(i, v);
    }

    /// Mount with a commanded jump (equines, camels, nautiluses; neither strider nor pig),
    /// saddled (camel: and not sitting).
    fn mount_can_jump(&self, v: &Mob) -> bool {
        (handles(v.kind) || super::super::sealife::is_nautilus(v.kind))
            && saddled(v)
            && (!is_camel(v.kind) || !super::camel::refuse_to_move(self, v))
    }

    /// Equine → rears and jump sound; camel → dash.
    fn handle_start_jump(&mut self, v: &mut Mob) {
        // F09: nautilus dash (sound, "dash" state that arms the cooldown of 40).
        if super::super::sealife::is_nautilus(v.kind) {
            let s = super::super::sealife::nautilus::dash_sound(v);
            self.make_sound(v, s);
            super::super::sealife::nautilus::set_dash(v, true);
            return;
        }
        if is_camel(v.kind) {
            let s =
                if v.kind == Kind::Camel { "minecraft:entity.camel.dash" } else { "minecraft:entity.camel_husk.dash" };
            self.make_sound(v, s);
            // The change to true arms the cooldown (55) if it is empty.
            super::camel::set_dash(v, true);
            return;
        }
        v.mount.allow_stand_sliding = true;
        super::stand_if_possible(v);
        let s = match v.kind {
            Kind::Donkey => "minecraft:entity.donkey.jump",
            Kind::Mule => "minecraft:entity.mule.jump",
            Kind::SkeletonHorse if v.in_water => "minecraft:entity.skeleton_horse.jump_water",
            _ => "minecraft:entity.horse.jump",
        };
        self.mount_sound(v, s, 0.4, 1.0);
    }

    /// Movement with collisions, vertical difference ignored (the game always resets
    /// the vertical difference to 0), refused if the difference stays too large in free space.
    pub(crate) fn move_vehicle(&mut self, to: [f64; 3], yaw: f32, pitch: f32, on_ground: bool) {
        if to.iter().any(|v| v.is_nan()) || !yaw.is_finite() || !pitch.is_finite() {
            self.kick_current("multiplayer.disconnect.invalid_vehicle_movement");
            return;
        }
        if self.teleport.is_some() || !self.player_ready() {
            return;
        }
        let Some(vid) = self.mobs.mounts.riding.vehicle else {
            // Not on a mob: the boat the player pilots, if any.
            self.boat_moved_by_pilot(to, yaw, pitch, on_ground);
            return;
        };
        let Some(i) = self.mob_index(vid) else { return };
        let Some(mut v) = self.mobs.list.take(i) else { return };
        // Only its pilot moves a vehicle (a second player on the mount does not).
        if !self.installed_player_controls(&v) {
            self.answer_false_pilot(to, v.pos(), [v.yaw, v.pitch]);
            self.mobs.list.put(i, v);
            return;
        }
        let to = [to[0].clamp(-3.0e7, 3.0e7), to[1].clamp(-2.0e7, 2.0e7), to[2].clamp(-3.0e7, 3.0e7)];
        if self.piloted_vehicle_too_fast(to, v.vel) {
            self.send_vehicle_back(&v);
            self.mobs.list.put(i, v);
            return;
        }
        let old = v.pos();
        let old_box = v.bbox();
        let good = self.mobs.mounts.riding.last_good;
        let d = [to[0] - good[0], to[1] - good[1], to[2] - good[2]];
        if self.on_climbable(&v) {
            v.fall_distance = 0.0;
        }
        self.mob_move(&mut v, d);
        let ex = to[0] - v.pos()[0];
        let ez = to[2] - v.pos()[2];
        // The game tests "> −0.5 or < 0.5": always true, the vertical difference is ignored.
        let moved = ex * ex + ez * ez;
        let fail = moved > 0.0625;
        // Both tests are made for the vehicle where the replay left it (its solid entities, the
        // border near it): sent back when it failed in free space, or when the box at the target
        // meets a block shape or a solid entity the old box did not.
        let room = self.world_for_room(self.room_for_mob(&v));
        let at_target = v.bbox().offset(to[0] - v.pos()[0], to[1] - v.pos()[1], to[2] - v.pos()[2]);
        let refused = (fail && rc_physics::is_free(&room, &old_box))
            || crate::play::move_meets_new_obstacle(&room, &old_box, &at_target, &mut Vec::new());
        if refused {
            v.set_pos(old);
            v.yaw = super::super::mth::wrap(yaw);
            v.pitch = super::super::mth::wrap(pitch);
            self.send_vehicle_back(&v);
            self.mobs.list.put(i, v);
            return;
        }
        v.set_pos(to);
        v.yaw = super::super::mth::wrap(yaw);
        v.pitch = super::super::mth::wrap(pitch);
        v.on_ground = on_ground;
        v.support = if on_ground { v.support.or_else(|| rc_physics::support_of(&room, &v.bbox(), to)) } else { None };
        self.mobs.mounts.riding.last_good = v.pos();
        let moved = [to[0] - old[0], to[1] - old[1], to[2] - old[2]];
        self.note_known_movement(moved);
        // Its fall and its landing are those its client tells, like the player's own.
        let effect_pos = self.mob_below(&v, 0.2);
        self.land_and_fall(&mut v, moved, effect_pos);
        self.mobs.list.put(i, v);
    }

    /// A guest's vehicle sent more than 10 blocks (its own speed aside) from where it started the
    /// tick, however many packets it took: refused before the move is replayed. The host's is not
    /// checked.
    pub(crate) fn piloted_vehicle_too_fast(&self, to: [f64; 3], vel: [f64; 3]) -> bool {
        let start = self.mobs.mounts.riding.first_good;
        let squared = |v: [f64; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        let moved = squared([to[0] - start[0], to[1] - start[1], to[2] - start[2]]);
        self.installed_seat().is_some() && moved - squared(vel) > 100.0
    }

    /// The player's client moved to `to` a vehicle it rides without piloting it: told where that
    /// vehicle is, once every 20 ticks, or at once when it is more than a block away.
    pub(crate) fn answer_false_pilot(&mut self, to: [f64; 3], pos: [f64; 3], [yaw, pitch]: [f32; 2]) {
        let away: f64 = (0..3).map(|k| (to[k] - pos[k]) * (to[k] - pos[k])).sum();
        if self.tick > self.mobs.mounts.riding.sent_back_at + 20 || away > 1.0 {
            self.mobs.mounts.riding.sent_back_at = self.tick;
            let _ = self.send(Event::MoveVehicle { pos, yaw, pitch });
        }
    }

    /// `move_vehicle` packet (to the client): position and rotation imposed on the client.
    fn send_vehicle_back(&self, v: &Mob) {
        let _ = self.send(Event::MoveVehicle { pos: v.pos(), yaw: v.yaw, pitch: v.pitch });
    }

    /// Same root vehicle (no push between rider and mount).
    pub(crate) fn same_root(&self, a: &Mob, b: &Mob) -> bool {
        let ra = self.root_of(a.id, a.mount.vehicle);
        let rb = self.root_of(b.id, b.mount.vehicle);
        ra == rb
    }

    /// Do the player and the mob share a root vehicle, whatever it is?
    pub(crate) fn player_same_root(&self, m: &Mob) -> bool {
        let Some(pv) = self.player_seat_or_vehicle() else { return false };
        self.root_of(-1, Some(pv)) == self.root_of(m.id, m.mount.vehicle)
    }

    /// Speed of mob `m` known to the server, per tick, as a spear reads it: a passenger moves at
    /// the speed of its root vehicle, and what a player steers at the speed its client sent.
    pub(crate) fn mob_known_speed(&self, m: &Mob) -> [f64; 3] {
        let (mut root, mut vehicle) = (m, m.mount.vehicle);
        for _ in 0..16 {
            let Some(id) = vehicle else { break };
            let Some(v) = self.mob_ref(id) else {
                let Some(c) = self.cart_ref(id) else { break };
                return self.pilot_of_cart(c).unwrap_or(c.known_speed);
            };
            (root, vehicle) = (v, v.mount.vehicle);
        }
        let pilot = match root.mount.passengers.first() {
            Some(&Passenger::Player(id)) if root.alive() && Self::player_controls(root) => self.received_movement(id),
            _ => None,
        };
        pilot.unwrap_or(root.pig.known_speed)
    }

    /// Root vehicle of the entity `id` riding `vehicle` (itself if it rides nothing).
    pub(crate) fn root_of(&self, id: i32, mut vehicle: Option<i32>) -> i32 {
        let mut root = id;
        let mut guard = 0;
        while let Some(v) = vehicle {
            root = v;
            vehicle = self.mob_ref(v).and_then(|m| m.mount.vehicle).or_else(|| self.rides.vehicle_of(v));
            guard += 1;
            if guard > 16 {
                break;
            }
        }
        root
    }

    /// Root vehicle of entity `id`, not a player, in its list (itself if it rides nothing).
    pub(crate) fn root_of_entity(&self, id: i32) -> i32 {
        self.root_of(id, self.mob_ref(id).and_then(|m| m.mount.vehicle).or_else(|| self.rides.vehicle_of(id)))
    }
}

impl Server {
    /// The entity at the bottom of what the current player rides.
    pub(crate) fn player_root_vehicle(&self) -> Option<i32> {
        self.player_seat_or_vehicle().map(|v| self.root_of(-1, Some(v)))
    }

    /// Does another player (host included, LAN) ride the same root vehicle as the current player?
    pub(crate) fn vehicle_shared(&self) -> bool {
        let Some(root) = self.player_root_vehicle() else { return false };
        self.lan.as_ref().is_some_and(|l| {
            let states = l.guests.iter().filter_map(|g| g.ctx.as_ref());
            states.filter_map(|c| c.vehicle_id()).any(|v| self.root_of(-1, Some(v)) == root)
        })
    }

    /// Player file: mounted root vehicle (`RootVehicle`: UUID of the direct vehicle,
    /// root and its passengers), removed if it carries nothing or if the root also carries another
    /// player (the vehicle then stays in the world, never duplicated in the file).
    pub(crate) fn mount_player_nbt(&self, root: &mut rc_proto::nbt::Nbt) {
        use rc_proto::nbt::Nbt;
        if self.vehicle_shared() {
            crate::nbtio::remove(root, "RootVehicle");
            return;
        }
        // Directly on any entity, itself possibly on others.
        let ridden = self.player_seat_or_vehicle().and_then(|direct| {
            let attach = match self.mob_ref(direct) {
                Some(m) => m.uuid,
                None => self.other_uuid(direct)?,
            };
            let bottom = self.root_of(-1, Some(direct));
            let entity = match self.mob_ref(bottom) {
                Some(m) => self.save_with_passengers(m),
                None => self.other_nbt(bottom)?,
            };
            Some((attach, entity))
        });
        match ridden {
            Some((attach, e)) => {
                let rv = Nbt::Compound(vec![("Attach".into(), crate::nbtio::uuid_nbt(attach)), ("Entity".into(), e)]);
                crate::nbtio::set(root, "RootVehicle", rv);
            }
            None => crate::nbtio::remove(root, "RootVehicle"),
        }
    }

    /// Arrival: root vehicle from the player's file recreated, the player remounts (mounting an entity
    /// forced) on the one whose UUID is attached.
    pub(crate) fn load_root_vehicle(&mut self) {
        let Some(rv) = self.pdata.root.get("RootVehicle").cloned() else { return };
        let (Some(attach), Some(e)) = (crate::nbtio::uuid(rv.get("Attach")), rv.get("Entity")) else { return };
        let Some(u) = crate::nbtio::uuid(e.get("UUID")) else { return };
        // G5-F06: minecart recreated, the player remounts it.
        if e.get("id").and_then(rc_proto::nbt::Nbt::as_str).and_then(crate::minecart::CKind::from_name).is_some() {
            if self.carts.list.iter().flatten().any(|c| c.uuid == u) {
                return;
            }
            let Some(c) = self.cart_from_nbt(e) else { return };
            let id = c.id;
            self.cart_add(c);
            if u == attach {
                self.cart_ride_forced(id, crate::commands::ents::E::Player);
                return;
            }
        } else if e.get("id").and_then(rc_proto::nbt::Nbt::as_str).and_then(Kind::from_name).is_none() {
            if !self.read_root_vehicle(e) {
                return;
            }
        } else {
            if self.mobs.index_of_uuid(u).is_some() {
                return;
            }
            self.next_entity += 1;
            let id = self.next_entity;
            if self.adopt_with_passengers(id, e, None).is_none() {
                return;
            }
        }
        // Whatever they carry, minecarts and kept entities included, before the player takes its seat.
        self.rides_settle(None);
        self.player_boards_again(attach);
    }

    /// The installed player back on the entity of UUID `attach`, which it was riding when it left the
    /// world with it.
    pub(crate) fn player_boards_again(&mut self, attach: u128) {
        let Some(i) = self.mobs.index_of_uuid(attach) else {
            self.player_boards_other_again(attach);
            return;
        };
        let Some(mut v) = self.mobs.list.take(i) else { return };
        self.mobs.mounts.riding.boarding_cooldown = 0;
        let was = self.sneaking;
        self.sneaking = false;
        if !v.mount.passengers.contains(&self.player_passenger()) {
            self.player_start_riding(&mut v);
        }
        self.sneaking = was;
        self.mobs.list.put(i, v);
    }

    /// Departure of a LAN player (current player, already written to their file): like
    /// the removal of a player from the game, their root vehicle and all their passengers are removed
    /// without dropping anything if they are its only player, and their flying ender pearls (all
    /// dimensions) too; tracking erases them for the others.
    pub(crate) fn unload_with_leaving_player(&mut self) {
        // Shared, the vehicle stays with the other player: only the departing one's entry goes.
        let mut leaving = if self.vehicle_shared() { Vec::new() } else { Vec::from_iter(self.player_root_vehicle()) };
        let me = self.player_passenger();
        if let Some(v) = self.mobs.mounts.riding.vehicle.take()
            && let Some(m) = self.mobs.get_mut(v)
        {
            m.mount.passengers.retain(|p| *p != me);
        }
        if let Some(c) = self.pcart.vehicle.take().and_then(|id| self.cart_mut(id)) {
            c.passengers.retain(|p| *p != me);
        }
        if self.deco.seat.take().is_some() {
            self.player_leaves_other();
        }
        let mut gone = vec![self.uuid];
        while let Some(id) = leaving.pop() {
            let carried = if let Some(m) = self.mobs.get_mut(id) {
                m.removed = true;
                gone.push(m.uuid);
                &m.mount.passengers
            } else if let Some(c) = self.cart_mut(id) {
                c.removed = true;
                &c.passengers
            } else {
                self.take_away(id);
                continue;
            };
            leaving.extend(carried.iter().filter_map(|p| match p {
                Passenger::Mob(i) | Passenger::Other(i) => Some(*i),
                Passenger::Player(_) => None,
            }));
        }
        for uuid in gone {
            self.wardens_remember(uuid);
        }
        let me = Some(self.uuid);
        let mine = |p: &crate::projectiles::Proj| p.kind == crate::projectiles::PKind::EnderPearl && p.owner == me;
        for p in self.proj.list.iter_mut().filter(|p| mine(p)) {
            p.removed = true;
        }
        for w in &mut self.dims.parked {
            for p in w.proj.list.iter_mut().filter(|p| mine(p)) {
                p.removed = true;
            }
        }
    }

    /// World closing: the player's vehicle leaves with them (absent from the chunks).
    pub(crate) fn mount_unload_with_player(&mut self) {
        self.mobs.mounts.riding.unloading = self.player_seat_or_vehicle().is_some();
    }

    /// Mob excluded from the chunks: the player's vehicle (or passenger) at closing.
    pub(crate) fn leaves_with_player(&self, m: &Mob) -> bool {
        self.leaves_under_player(self.root_of(m.id, m.mount.vehicle))
    }

    /// The world is closing and `id` is at the bottom of what the player rides.
    pub(crate) fn leaves_under_player(&self, id: i32) -> bool {
        self.mobs.mounts.riding.unloading && self.player_root_vehicle() == Some(id)
    }
}

/// Registered passengers removed from the compound (`Passengers`).
pub fn take_passengers(e: &mut rc_proto::nbt::Nbt) -> Vec<rc_proto::nbt::Nbt> {
    let list = crate::nbtio::list(e.get("Passengers")).to_vec();
    crate::nbtio::remove(e, "Passengers");
    list
}

/// The horizontal escape vector.
pub(crate) fn escape_vector(collider: f64, colliding: f64, deg: f32) -> [f64; 3] {
    let dist = (collider + colliding + f64::from(1.0e-5f32)) / 2.0;
    let x = -sin(deg * DEG);
    let z = cos(deg * DEG);
    let s = x.abs().max(z.abs());
    [f64::from(x) * dist / f64::from(s), 0.0, f64::from(z) * dist / f64::from(s)]
}
