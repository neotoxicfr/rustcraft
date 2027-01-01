//! Network tracking of a minecart (interval 3, range 8 chunks, 10 for a boat, tracked
//! velocity): pairing, passengers, then relative or full position, rotation, velocity
//! (before the movement packet, the game's order) and data.

use rc_client::{EntityEvent, Event};
use rc_packets::entity::{AddEntity, Delta, Meta, Move, PositionPath, PositionSync};

use super::Cart;
use crate::lan::Audience;
use crate::mobs::mth::pack_degrees;
use crate::mobs::track::{Observers, ShownFrom, lp_quantize};
use crate::server::Server;

/// Tracking interval of minecarts (default).
const INTERVAL: i32 = 3;
/// Tracking range, in chunks.
const RANGE: i32 = 8;

#[derive(Debug, Clone, Default)]
pub struct CTrack {
    /// Clients holding it.
    pub(crate) observers: Observers,
    pub(super) base: [f64; 3],
    pub(super) last_yaw: i8,
    pub(super) last_pitch: i8,
    pub(super) last_vel: [f64; 3],
    pub(super) tick: i32,
    teleport_delay: i32,
    was_on_ground: bool,
    /// Passengers at the last send (network identifiers).
    pub sent_passengers: Vec<i32>,
    /// Hit received (the "hurt" marking requests sending the velocity): velocity sent again after the tracking.
    pub sync_velocity: bool,
}

impl CTrack {
    /// It bounced: the next tick of the tracker looks at it.
    pub(super) fn look_next(&mut self) {
        self.tick = crate::mobs::track::tick_of_next_look(self.tick, INTERVAL);
    }
}

pub(super) fn unpack(b: i8) -> f32 {
    f32::from(b) * 360.0 / 256.0
}

fn enc(v: f64) -> i64 {
    rc_packets::entity::delta_unit(v)
}

impl CTrack {
    /// It has just got off its vehicle: its next send is a full one.
    pub(crate) fn got_off(&mut self) {
        self.teleport_delay = 400;
    }
}

impl Server {
    /// Where it is shown from (`None`: removed).
    pub(crate) fn cart_shown_from(&self, c: &Cart) -> Option<ShownFrom> {
        let own = if c.kind.is_boat() { crate::boat::TRACKING_RANGE } else { RANGE };
        // Range raised by the passengers (a seated player: 32 chunks).
        (!c.removed).then(|| self.shown_from(c.pos, self.tracking_with_passengers(own, &c.passengers)))
    }

    /// Pairs or unpairs it with each player by that player's own range and chunks.
    pub(crate) fn cart_update_observers(&self, c: &mut Cart) {
        let at = self.cart_shown_from(c);
        c.track.observers = self
            .update_observers(c.track.observers, at, |to, pair, shared| self.cart_pair_or_unpair(c, to, pair, shared));
    }

    /// Pairs it with the installed player if they now see it, ahead of the end-of-tick pass.
    pub(crate) fn pair_cart_with_installed_player(&self, c: &mut Cart) {
        let Some(at) = self.cart_shown_from(c) else { return };
        c.track.observers = self.pair_installed_player(c.track.observers, at, |to, pair, shared| {
            self.cart_pair_or_unpair(c, to, pair, shared);
        });
    }

    fn cart_pair_or_unpair(&self, c: &mut Cart, to: Audience, pair: bool, shared: bool) {
        self.to_audience(to, || {
            if pair {
                self.cart_pair(c, shared);
            } else {
                let _ = self.send(Event::Entity(EntityEvent::Remove(vec![c.id])));
            }
        });
    }

    /// Network identifiers of the passengers (each player by its own id).
    pub(crate) fn cart_passenger_ids(&self, c: &Cart) -> Vec<i32> {
        c.passengers.iter().map(|p| p.id()).collect()
    }

    /// Non-default base entity data read from the kept fields (name, silence, no
    /// gravity, glow) and the shared flags, then the minecart's.
    pub(crate) fn cart_non_default(&self, c: &Cart) -> Vec<(u8, Meta)> {
        let n = &c.nbt;
        let flag = |k: &str| crate::nbtio::int(n, k).is_some_and(|v| v != 0);
        let mut out = Vec::new();
        // The shared flags kept up to date by the vehicle's tick (a boat's fire), if any.
        let mut shared = match c.meta(0) {
            Some(Meta::Byte(b)) => *b,
            _ => 0,
        };
        if flag("Glowing") {
            shared |= 0x40;
        }
        if shared != 0 {
            out.push((0, Meta::Byte(shared)));
        }
        if let Some(a) = crate::nbtio::int(n, "Air").filter(|&a| a != 300) {
            out.push((1, Meta::Int(a as i32)));
        }
        if let Some(name) = n.get("CustomName") {
            out.push((2, Meta::Text(Some(name.clone()))));
        }
        if flag("CustomNameVisible") {
            out.push((3, Meta::Bool(true)));
        }
        if c.silent {
            out.push((4, Meta::Bool(true)));
        }
        if c.no_gravity {
            out.push((5, Meta::Bool(true)));
        }
        if let Some(t) = crate::nbtio::int(n, "TicksFrozen").filter(|&t| t > 0) {
            out.push((7, Meta::Int(t as i32)));
        }
        for (i, v, _) in &c.meta {
            // 7 (freezing) already read from the kept fields.
            if *i != 0 && *i != 7 && *v != c.default_meta(*i) {
                out.push((*i, v.clone()));
            }
        }
        out
    }

    /// The data every entity has (0 to 5, 7) that `/data` changed on `c`, sent to the clients that
    /// see it: a value back to its default included. `before`: [`Server::cart_non_default`] before
    /// the change. The values the vehicle's own tick keeps up to date (a boat's shared flags, the
    /// freezing) go out with its tracking.
    pub(crate) fn cart_common_data_changed(&self, c: &mut Cart, before: &[(u8, Meta)]) {
        if c.kind.is_boat() {
            Server::boat_sync_fire_flag(c);
        } else {
            // A minecart never shows itself burning: glowing is its only shared flag.
            let glowing = crate::nbtio::int(&c.nbt, "Glowing").is_some_and(|v| v != 0);
            c.set_meta(0, Meta::Byte(if glowing { 0x40 } else { 0 }));
        }
        let now = self.cart_non_default(c);
        let defaults = [
            (0, Meta::Byte(0)),
            (1, Meta::Int(300)),
            (2, Meta::Text(None)),
            (3, Meta::Bool(false)),
            (4, Meta::Bool(false)),
            (5, Meta::Bool(false)),
            (7, Meta::Int(0)),
        ];
        let mut values = Vec::new();
        for (i, default) in defaults {
            let of = |list: &[(u8, Meta)]| {
                list.iter().find(|(k, _)| *k == i).map_or_else(|| default.clone(), |(_, v)| v.clone())
            };
            let value = of(&now);
            if c.meta(i).is_some() {
                c.set_meta(i, value);
            } else if value != of(before) {
                values.push((i, value));
            }
        }
        if c.track.observers.any() && !values.is_empty() {
            self.to_audience(Audience::of(c.track.observers), || {
                let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
            });
        }
    }

    /// Pairing: add, non-default data, passengers. The first player given it starts its shared
    /// tracking state; a later one (`shared`) is given that state as it stands (the position the
    /// next moves are coded from), and what the others are still to be sent stays to be sent.
    fn cart_pair(&self, c: &mut Cart, shared: bool) {
        if !shared {
            let t = &mut c.track;
            t.base = c.pos;
            t.last_yaw = pack_degrees(c.yaw);
            t.last_pitch = pack_degrees(c.pitch);
            t.last_vel = c.vel;
            t.was_on_ground = c.on_ground;
        }
        let t = &c.track;
        let add = AddEntity {
            id: c.id,
            uuid: c.uuid,
            kind: self.entity_kind_id(c.kind.name()),
            pos: t.base,
            velocity: lp_quantize(t.last_vel),
            pitch: unpack(t.last_pitch),
            yaw: unpack(t.last_yaw),
            head_yaw: 0.0,
            data: 0,
        };
        let _ = self.send(Event::Entity(EntityEvent::Add(Box::new(add))));
        let values = self.cart_non_default(c);
        if !shared {
            for s in &mut c.meta {
                s.2 = false;
            }
        }
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
        }
        let ids = self.cart_passenger_ids(c);
        if !ids.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Passengers { vehicle: c.id, passengers: ids.clone() }));
        }
        self.pair_leash(c.id, c.leash.as_deref());
        if !shared {
            c.track.sent_passengers = ids;
        }
    }

    /// End of tick; one born during it is shown first.
    pub(crate) fn cart_send_changes(&self, c: &mut Cart) {
        if c.track.tick == 0 {
            self.cart_update_observers(c);
        }
        if !c.track.observers.any() {
            c.discard_changes();
            if c.track.tick % INTERVAL == 0 {
                c.improved.steps.clear();
            }
            c.track.tick += 1;
            c.track.sync_velocity = false;
            return;
        }
        self.to_audience(Audience::of(c.track.observers), || self.cart_send_to_observers(c));
    }

    /// What changed since the last send, to the players being sent to (those holding it).
    fn cart_send_to_observers(&self, c: &mut Cart) {
        // Compared in place: a vehicle whose riders stay builds no list.
        if !c.passengers.iter().map(|p| p.id()).eq(c.track.sent_passengers.iter().copied()) {
            let ids = self.cart_passenger_ids(c);
            let _ = self.send(Event::Entity(EntityEvent::Passengers { vehicle: c.id, passengers: ids.clone() }));
            c.track.sent_passengers = ids;
        }
        let dirty = c.meta.iter().any(|s| s.2);
        if c.needs_sync || c.track.tick % INTERVAL == 0 || dirty {
            let yaw = pack_degrees(c.yaw);
            let pitch = pack_degrees(c.pitch);
            let rot = (i32::from(yaw) - i32::from(c.track.last_yaw)).abs() >= 1
                || (i32::from(pitch) - i32::from(c.track.last_pitch)).abs() >= 1;
            // Seated on something itself: its clients place it, only its rotation is sent, and the
            // first send after it gets off is a full one.
            let riding = self.rides.carried(c.id);
            if riding {
                (c.track.base, c.track.last_vel, c.track.teleport_delay) = (c.pos, c.vel, 400);
            } else if self.cart_improved(c) {
                self.improved_send_steps(c, yaw, pitch, rot);
                c.needs_sync = false;
                self.cart_end_sends(c);
                return;
            }
            c.track.teleport_delay += 1;
            let d = [c.pos[0] - c.track.base[0], c.pos[1] - c.track.base[1], c.pos[2] - c.track.base[2]];
            let changed = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= f64::from(7.629_394_5e-6f32);
            let send_pos = !riding && (changed || c.track.tick % 60 == 0);
            let full = !riding && (c.track.teleport_delay > 400 || c.track.was_on_ground != c.on_ground);
            // Movement packet chosen first (without sending it), velocity sent before it.
            enum Pk {
                Sync,
                Move(Move),
                None,
            }
            let (pk, sent_pos, sent_rot) = if full {
                c.track.was_on_ground = c.on_ground;
                c.track.teleport_delay = 0;
                (Pk::Sync, true, true)
            } else if send_pos {
                let e = [
                    enc(c.pos[0]) - enc(c.track.base[0]),
                    enc(c.pos[1]) - enc(c.track.base[1]),
                    enc(c.pos[2]) - enc(c.track.base[2]),
                ];
                if e.iter().any(|v| !(-32768..=32767).contains(v)) {
                    (Pk::Sync, true, true)
                } else {
                    let mv = Move {
                        id: c.id,
                        on_ground: c.on_ground,
                        delta: Some(Delta::Linear([e[0] as i16, e[1] as i16, e[2] as i16])),
                        rot: rot.then(|| (unpack(yaw), unpack(pitch))),
                    };
                    (Pk::Move(mv), true, rot)
                }
            } else if rot {
                let mv = Move { id: c.id, on_ground: c.on_ground, delta: None, rot: Some((unpack(yaw), unpack(pitch))) };
                (Pk::Move(mv), false, true)
            } else {
                (Pk::None, false, false)
            };
            let v = c.vel;
            let dv = [v[0] - c.track.last_vel[0], v[1] - c.track.last_vel[1], v[2] - c.track.last_vel[2]];
            let diff = dv[0] * dv[0] + dv[1] * dv[1] + dv[2] * dv[2];
            if diff > 1.0e-7 || (diff > 0.0 && v == [0.0; 3]) {
                c.track.last_vel = v;
                let _ = self.send(Event::Entity(EntityEvent::Motion { id: c.id, velocity: lp_quantize(v) }));
            }
            match pk {
                Pk::Sync => {
                    let s = PositionSync {
                        id: c.id,
                        path: PositionPath::straight(c.pos),
                        yaw: c.yaw,
                        pitch: c.pitch,
                        head_yaw: 0.0,
                        on_ground: c.on_ground,
                    };
                    let _ = self.send(Event::Entity(EntityEvent::Sync(s)));
                }
                Pk::Move(mv) => {
                    let _ = self.send(Event::Entity(EntityEvent::Move(mv)));
                }
                Pk::None => {}
            }
            let values = c.take_dirty();
            if !values.is_empty() {
                let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
            }
            if sent_pos {
                c.track.base = c.pos;
            }
            if sent_rot {
                c.track.last_yaw = yaw;
                c.track.last_pitch = pitch;
            }
            c.needs_sync = false;
        }
        self.cart_end_sends(c);
    }

    /// End of a tick of sends: the velocity asked for apart.
    fn cart_end_sends(&self, c: &mut Cart) {
        c.track.tick += 1;
        if c.track.sync_velocity {
            c.track.sync_velocity = false;
            // Like the game, a velocity sent this way is not remembered as the last one sent.
            let _ = self.send(Event::Entity(EntityEvent::Motion { id: c.id, velocity: lp_quantize(c.vel) }));
        }
    }

    /// Entity event (70: TNT fuse).
    pub(crate) fn cart_event(&self, c: &Cart, ev: i8) {
        if c.track.observers.any() {
            self.to_audience(Audience::of(c.track.observers), || {
                let _ = self.send(Event::Entity(EntityEvent::Event { id: c.id, event: ev }));
            });
        }
    }
}

