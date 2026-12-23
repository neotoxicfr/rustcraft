//! Boats and minecarts against the others: the players that touch or push a vehicle (every one of
//! its world, guests of a local network included), and what a moving vehicle bumps into. A vehicle
//! collides, besides the solid entities, with whatever one can push: mobs, players,
//! mannequins (never armor stands), vehicles.

use rc_physics::Aabb;

use crate::minecart::Cart;
use crate::mobs::mob::Mob;
use crate::server::Server;
use crate::solid_entities::{RoomFor, blocks_other_entities, box_may_touch};

/// A player of the current world that can be pushed: alive, no spectator, on no ladder.
pub(crate) struct PushablePlayer<'a> {
    pub name: &'a str,
    pub pos: [f64; 3],
    pub bbox: Aabb,
    /// Its root vehicle (its own id on foot).
    pub root: i32,
    pub asleep: bool,
}

impl Server {
    /// The players of the world the server works in that can be pushed: the installed one first,
    /// then the others in player-list order.
    pub(crate) fn pushable_players(&self) -> impl Iterator<Item = PushablePlayer<'_>> {
        let here = self.game_mode != 3 && !self.life.vit.dead && self.player_stands_here() && !self.player_on_climbable();
        let installed = here.then(|| PushablePlayer {
            name: &self.name,
            pos: self.pos,
            bbox: self.player_aabb(),
            root: self.root_of(self.player_id, self.player_seat_or_vehicle()),
            asleep: self.life.vit.sleeping.is_some(),
        });
        let others = self.kept_players().map(|(_, c)| c).filter(|c| {
            let climbs = !c.flying && self.climbs_at(crate::mobs::mth::block_of(c.pos));
            c.game_mode != 3 && !c.vit.dead && self.stands_here(&c.client_world) && !climbs
        });
        installed.into_iter().chain(others.map(|c| PushablePlayer {
            name: &c.name,
            pos: c.pos,
            bbox: crate::mobs::guest_box(c),
            root: self.root_of(c.player_id, c.vehicle_id()),
            asleep: c.vit.sleeping.is_some(),
        }))
    }

    /// The box of what vehicle `id` would bump into in `zone` (every entity one can push, and the
    /// solid ones, all that rides the same root vehicle left out) into `out`. The vehicle is out of its
    /// list.
    pub(crate) fn vehicle_obstacles(&self, id: i32, zone: &Aabb, out: &mut Vec<Aabb>) {
        let root = self.root_of_entity(id);
        let blocks = |m: &Mob| {
            (blocks_other_entities(m) || self.mob_pushable(m)) && self.root_of(m.id, m.mount.vehicle) != root
        };
        for m in self.mobs.list.iter().filter(|m| box_may_touch(m, zone)) {
            let b = m.bbox();
            if b.intersects(zone) && blocks(m) {
                out.push(b);
            }
        }
        out.extend(self.pushable_players().filter(|p| p.root != root).map(|p| p.bbox).filter(|b| b.intersects(zone)));
        out.extend(self.pushable_mannequins(*zone).filter(|m| self.root_of_entity(m.id) != root).map(|m| m.bbox));
        let vehicles = self.carts.list.iter().flatten().filter(|c| !c.removed && c.id != id);
        let near = vehicles.map(|c| (c.id, c.bbox())).filter(|(_, b)| b.intersects(zone));
        out.extend(near.filter(|&(o, _)| self.root_of_entity(o) != root).map(|(_, b)| b));
    }

    /// The free-room tests and the movements of vehicle `c`, where it stands.
    pub(crate) fn room_for_vehicle(c: &Cart) -> RoomFor {
        Self::room_for_object(c.id, c.pos).of_a_vehicle()
    }
}
