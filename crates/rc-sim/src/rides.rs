//! Riders and vehicles of every kind of entity.
//!
//! Mobs, minecarts and boats keep their own list of passengers (`mobs::mounts`, `minecart`). The
//! game lets any entity ride any other, except the few it never saves and the two that carry
//! nobody: an armor stand on a pig, a text display on a zombie, a zombie on an armor stand, a
//! stack of minecarts, displays on a display. What those pairs need lives here: which vehicle a
//! rider that is neither a mob nor a player sits on, what a vehicle that is neither a mob nor a
//! minecart carries, and the passengers read from a compound, made real once their vehicle is in
//! its list.
//!
//! A rider is never ticked at its own rank: its vehicle ticks, then each passenger in the list's
//! order (motion zeroed, full tick, put back on its seat), then its own passengers.

use std::cell::RefCell;
use std::collections::BTreeMap;

use rc_client::{EntityEvent, Event};
use rc_proto::nbt::Nbt;

use crate::commands::ents::E;
use crate::commands::loose_ents::Loose;
use crate::decoration::DKind;
use crate::lan::Audience;
use crate::minecart::{Cart, KeptPassenger};
use crate::mobs::mob::{Ent, Mob, Passenger, add_player_passenger};
use crate::mobs::mth::block_of;
use crate::mobs::recent::happy_ghast;
use crate::mobs::recent::vibration::Src;
use crate::mobs::species::Kind;
use crate::mobs::track::ShownFrom;
use crate::nbtio;
use crate::projectiles::Proj;
use crate::server::Server;
use crate::tag_bits::TagId;
use crate::walk::Fam;

/// What a vehicle that is neither a mob, a minecart nor a boat carries.
#[derive(Debug, Default)]
struct Carried {
    riders: Vec<Passenger>,
    /// Passengers read with it and not made real yet, or of a type nobody knows: saved as read.
    kept: Vec<KeptPassenger>,
    /// The list last sent to the clients.
    sent: Vec<i32>,
    /// Where the vehicle stood when its riders, all of them still, were last seated.
    still_at: Option<[f64; 3]>,
}

/// Rides of the open world (exchanged with the dimension, like the entities).
#[derive(Debug, Default)]
pub(crate) struct Rides {
    /// Vehicle of each rider of a pair kept here: a rider that is neither a mob nor a player, or
    /// any rider of a vehicle that is neither a mob, a minecart nor a boat.
    on: BTreeMap<i32, i32>,
    under: BTreeMap<i32, Carried>,
    /// Vehicles whose passengers were read and are to be made real, in the order read.
    arriving: Vec<i32>,
    /// Entities just given to clients (`None`: to every player), who are to be told the passenger
    /// lists they are in.
    announced: RefCell<Vec<(i32, Option<Audience>)>>,
}

impl Rides {
    pub(crate) fn is_empty(&self) -> bool {
        self.on.is_empty() && self.under.is_empty()
    }

    /// Entity `id` rides something, in a pair kept here.
    pub(crate) fn carried(&self, id: i32) -> bool {
        !self.on.is_empty() && self.on.contains_key(&id)
    }

    /// Vehicle of `id`, in a pair kept here.
    pub(crate) fn vehicle_of(&self, id: i32) -> Option<i32> {
        self.on.get(&id).copied()
    }

    /// Riders of `id`, a vehicle that is neither a mob, a minecart nor a boat.
    pub(crate) fn riders(&self, id: i32) -> &[Passenger] {
        self.under.get(&id).map_or(&[], |c| &c.riders)
    }

    /// Vehicle `id` was read with passengers: made real by the next [`Server::rides_settle`].
    pub(crate) fn arrives(&mut self, id: i32) {
        self.arriving.push(id);
    }

    /// Entity `id` was changed or moved from outside, or something got on it or off it: what rides
    /// it, and what each vehicle under it carries, down to the lowest, is ticked and seated anew at the
    /// next tick.
    pub(crate) fn disturbed(&mut self, id: i32) {
        let mut next = Some(id);
        while let Some(vid) = next {
            if let Some(c) = self.under.get_mut(&vid) {
                c.still_at = None;
            }
            next = self.vehicle_of(vid);
        }
    }

    /// Something other than a player rides: the walk has riders to skip and to tick.
    pub(crate) fn walked(&self) -> bool {
        let players = self.under.values().flat_map(|c| &c.riders).filter(|p| p.is_player()).count();
        self.on.len() > players
    }
}

/// Where an entity that is neither a mob nor a player lies.
#[derive(Debug, Clone, Copy)]
enum Place {
    /// In a family's list, at this slot.
    Slot(Fam, usize),
    /// Kept as a compound that never ticks (display, interaction, marker): chunk and slot.
    Still((i32, i32), usize),
    /// Kept as a compound, with a tick of its own (armor stand, painting…).
    Deco((i32, i32), usize),
}

/// A type that never carries anybody, even by force: the marker and the ominous item spawner; and
/// those the game does not register for saving.
pub(crate) fn carries_nobody(ty: &str) -> bool {
    matches!(
        ty,
        "minecraft:marker"
            | "minecraft:ominous_item_spawner"
            | "minecraft:lightning_bolt"
            | "minecraft:fishing_bobber"
            | "minecraft:leash_knot"
            | "minecraft:player"
    )
}

/// The passengers of a vehicle as saved: its riders (`None`: not saved, a player), those kept as
/// they were read at their place among them.
fn merged(riders: impl Iterator<Item = (i32, Option<Nbt>)>, kept: &[KeptPassenger]) -> Vec<Nbt> {
    let mut out = Vec::new();
    let mut kept = kept.iter().peekable();
    for (id, compound) in riders {
        while let Some(k) = kept.next_if(|k| !k.after.contains(&id)) {
            out.push(k.nbt.clone());
        }
        out.extend(compound);
    }
    out.extend(kept.map(|k| k.nbt.clone()));
    out
}

fn doubles(v: [f64; 3]) -> Nbt {
    Nbt::List(v.iter().map(|&x| Nbt::Double(x)).collect())
}

impl Server {
    // ---------- The entities, whatever their family ----------

    fn place_of(&self, id: i32) -> Option<Place> {
        if let Some((c, k)) = self.kept_entity_slot(id) {
            let still = crate::decoration::kind_of(&self.entities[&c][k].1).is_none();
            return Some(if still { Place::Still(c, k) } else { Place::Deco(c, k) });
        }
        let slot = |f: Fam, i: Option<usize>| i.map(|i| Place::Slot(f, i));
        slot(Fam::Cart, self.cart_index(id))
            .or_else(|| slot(Fam::Sim, self.bs.entities.list.iter().position(|e| e.id == id && !e.removed)))
            .or_else(|| slot(Fam::Item, self.life.drops.iter().position(|d| d.id == id && !d.is_removed())))
            .or_else(|| slot(Fam::Orb, self.life.orbs.iter().position(|o| o.id == id && !o.is_removed())))
            .or_else(|| slot(Fam::Proj, self.proj.list.iter().position(|p| p.id == id && !p.removed)))
            .or_else(|| slot(Fam::Crystal, self.mobs.end.crystals.iter().position(|c| c.id == id && !c.removed)))
            .or_else(|| slot(Fam::Cloud, self.proj.clouds.iter().position(|c| c.id == id && !c.removed)))
            .or_else(|| slot(Fam::Fang, self.mobs.ill.fangs.iter().position(|f| f.id == id && !f.removed)))
            .or_else(|| {
                let ominous = &self.mobs.spawners.blocks.items;
                slot(Fam::Ominous, ominous.iter().position(|o| o.id == id && !o.removed))
            })
    }

    /// Entity `id` (a player apart) is in this world.
    fn in_this_world(&self, id: i32) -> bool {
        self.mob_ref(id).is_some_and(|m| !m.removed) || self.place_of(id).is_some()
    }

    /// Entity `id` as a command names it.
    pub(crate) fn command_entity(&self, id: i32) -> E {
        if self.mobs.mob_ref_any(id).is_some() {
            return E::Mob(id);
        }
        match self.place_of(id) {
            Some(Place::Slot(Fam::Item, _)) => E::Item(id),
            Some(Place::Slot(Fam::Orb, _)) => E::Orb(id),
            _ => E::Other(id),
        }
    }

    pub(crate) fn other_pos(&self, id: i32) -> Option<[f64; 3]> {
        Some(match self.place_of(id)? {
            Place::Still(c, k) | Place::Deco(c, k) => {
                nbtio::f64s::<3>(self.entities[&c][k].1.get("Pos")).unwrap_or_default()
            }
            Place::Slot(Fam::Cart, i) => self.carts.list[i].as_ref()?.pos,
            Place::Slot(Fam::Sim, i) => self.bs.entities.list[i].pos,
            Place::Slot(Fam::Item, i) => self.life.drops[i].pos,
            Place::Slot(Fam::Orb, i) => self.life.orbs[i].pos,
            Place::Slot(Fam::Proj, i) => self.proj.list[i].pos,
            Place::Slot(Fam::Crystal, i) => self.mobs.end.crystals[i].pos,
            Place::Slot(Fam::Cloud, i) => self.proj.clouds[i].pos,
            Place::Slot(Fam::Fang, i) => self.mobs.ill.fangs[i].pos,
            Place::Slot(Fam::Ominous, i) => self.mobs.spawners.blocks.items[i].pos,
            Place::Slot(..) => return None,
        })
    }

    /// Entity `id` put at `pos`, without a word to the clients (a rider's place is the vehicle's).
    pub(crate) fn put_other_at(&mut self, id: i32, pos: [f64; 3]) {
        match self.place_of(id) {
            Some(Place::Still(c, k) | Place::Deco(c, k)) => {
                if nbtio::f64s::<3>(self.entities[&c][k].1.get("Pos")) != Some(pos) {
                    self.edit_kept_at(id, c, k, |n| nbtio::set(n, "Pos", doubles(pos)));
                }
            }
            Some(Place::Slot(f, i)) => match f {
                Fam::Cart => {
                    if let Some(c) = self.carts.list[i].as_mut() {
                        c.pos = pos;
                    }
                }
                Fam::Sim => self.bs.entities.list[i].pos = pos,
                Fam::Item => self.life.drops[i].pos = pos,
                Fam::Orb => self.life.orbs[i].pos = pos,
                Fam::Proj => self.proj.list[i].pos = pos,
                Fam::Crystal => self.mobs.end.crystals[i].pos = pos,
                Fam::Cloud => self.proj.clouds[i].pos = pos,
                Fam::Fang => self.mobs.ill.fangs[i].pos = pos,
                Fam::Ominous => self.mobs.spawners.blocks.items[i].pos = pos,
                _ => {}
            },
            None => {}
        }
    }

    /// Entity `id` turned to `rot` (yaw, pitch), without a word to the clients; a family without a
    /// pitch keeps none.
    pub(crate) fn turn_other(&mut self, id: i32, rot: [f32; 2]) {
        let [yaw, pitch] = rot;
        match self.place_of(id) {
            Some(Place::Still(c, k) | Place::Deco(c, k)) => {
                let list = Nbt::List(vec![Nbt::Float(yaw), Nbt::Float(pitch)]);
                self.edit_kept_at(id, c, k, |n| nbtio::set(n, "Rotation", list));
            }
            Some(Place::Slot(f, i)) => match f {
                Fam::Cart => {
                    if let Some(c) = self.carts.list[i].as_mut() {
                        (c.yaw, c.pitch) = (yaw, pitch);
                    }
                }
                Fam::Sim => self.bs.entities.list[i].rot = rot,
                Fam::Item => self.life.drops[i].yaw = yaw,
                Fam::Proj => (self.proj.list[i].yaw, self.proj.list[i].pitch) = (yaw, pitch),
                Fam::Crystal => self.mobs.end.crystals[i].yaw = yaw,
                Fam::Cloud => self.proj.clouds[i].rot = rot,
                Fam::Fang => self.mobs.ill.fangs[i].yaw = yaw,
                Fam::Ominous => self.mobs.spawners.blocks.items[i].rot = rot,
                _ => {}
            },
            None => {}
        }
    }

    /// Rider `id` turned to `rot` and shown so at once: its tracking starts from what it finds. That
    /// of a minecart or a boat tells its turns itself.
    fn turn_rider(&mut self, id: i32, rot: [f32; 2]) {
        if self.ent_rot(self.command_entity(id)) == rot {
            return;
        }
        self.turn_other(id, rot);
        let shown = match self.place_of(id) {
            Some(Place::Slot(Fam::Cart | Fam::Orb, _)) | None => false,
            Some(Place::Still(c, k) | Place::Deco(c, k)) => crate::decoration::client_visible(&self.entities[&c][k].1),
            Some(Place::Slot(..)) => true,
        };
        if shown {
            let rot = rot.map(|a| crate::mobs::track::unpack(crate::mobs::mth::pack_degrees(a)));
            let turn = rc_proto_v777::entity::Move { id, on_ground: false, delta: None, rot: Some((rot[0], rot[1])) };
            self.send_to_holders(id, Event::Entity(EntityEvent::Move(turn)));
        }
    }

    /// Boat `vid`, each time it seats `id`, neither a mob nor a player, keeps its yaw within 105
    /// degrees of its own, unless its type turns freely in boats.
    pub(crate) fn boat_holds_rider(&mut self, vid: i32, id: i32) {
        let Some(boat) = self.cart_ref(vid).filter(|c| c.kind.is_boat()) else { return };
        let [yaw, pitch] = self.ent_rot(self.command_entity(id));
        let delta = crate::mobs::mth::wrap(yaw - boat.yaw);
        let kept = delta.clamp(-105.0, 105.0);
        let free = |ty: String| self.entity_tags_named(&ty).iter().any(|t| t == "minecraft:can_turn_in_boats");
        if kept == delta || self.other_type(id).is_none_or(free) {
            return;
        }
        let rot = [yaw + kept - delta, pitch];
        if self.kept_entity_slot(id).is_some() && self.standing_size(id).is_none() {
            self.turn_rider(id, rot); // no tracking of its own
        } else {
            self.turn_other(id, rot);
        }
    }

    /// Motion of rider `id` zeroed before its tick.
    fn stop_other(&mut self, id: i32) {
        match self.place_of(id) {
            Some(Place::Deco(c, k)) => {
                if nbtio::motion(self.entities[&c][k].1.get("Motion")).is_some_and(|v| v != [0.0; 3]) {
                    self.edit_kept_at(id, c, k, |n| nbtio::set(n, "Motion", doubles([0.0; 3])));
                }
            }
            Some(Place::Slot(f, i)) => match f {
                Fam::Cart => {
                    if let Some(c) = self.carts.list[i].as_mut() {
                        c.vel = [0.0; 3];
                    }
                }
                Fam::Sim => self.bs.entities.list[i].vel = [0.0; 3],
                Fam::Item => self.life.drops[i].vel = [0.0; 3],
                Fam::Orb => self.life.orbs[i].vel = [0.0; 3],
                Fam::Proj => self.proj.list[i].vel = [0.0; 3],
                Fam::Cloud => self.proj.clouds[i].vel = [0.0; 3],
                Fam::Ominous => self.mobs.spawners.blocks.items[i].vel = [0.0; 3],
                _ => {}
            },
            _ => {}
        }
    }

    fn other_type(&self, id: i32) -> Option<String> {
        Some(match self.place_of(id)? {
            Place::Still(c, k) | Place::Deco(c, k) => self.entities[&c][k].1.get("id")?.as_str()?.to_owned(),
            Place::Slot(Fam::Cart, i) => self.carts.list[i].as_ref()?.kind.name().to_owned(),
            Place::Slot(Fam::Sim, i) => match self.bs.entities.list[i].kind {
                crate::blocks::entities::EntKind::Tnt(_) => "minecraft:tnt".to_owned(),
                crate::blocks::entities::EntKind::Falling(_) => "minecraft:falling_block".to_owned(),
            },
            Place::Slot(Fam::Item, _) => "minecraft:item".to_owned(),
            Place::Slot(Fam::Orb, _) => "minecraft:experience_orb".to_owned(),
            Place::Slot(Fam::Proj, i) => self.proj.list[i].kind.name().to_owned(),
            Place::Slot(Fam::Crystal, _) => "minecraft:end_crystal".to_owned(),
            Place::Slot(Fam::Cloud, _) => "minecraft:area_effect_cloud".to_owned(),
            Place::Slot(Fam::Fang, _) => "minecraft:evoker_fangs".to_owned(),
            Place::Slot(Fam::Ominous, _) => "minecraft:ominous_item_spawner".to_owned(),
            Place::Slot(..) => return None,
        })
    }

    /// Width and height of `id` when it is a living entity kept as a compound (armor stand,
    /// mannequin): the only ones here that look for a place to stand when they get off.
    fn standing_size(&self, id: i32) -> Option<(f32, f32)> {
        let Some(Place::Deco(c, k)) = self.place_of(id) else { return None };
        let n = &self.entities[&c][k].1;
        let kind = crate::decoration::kind_of(n).filter(|k| matches!(k, DKind::Stand | DKind::Mannequin))?;
        let (w, h, _) = self.living_size(n, kind == DKind::Stand);
        Some((w as f32, h as f32))
    }

    /// Width of vehicle `id` (a spider sits lower on a narrow one).
    fn width_of_vehicle(&self, id: i32) -> f32 {
        match (self.mob_ref(id), self.standing_size(id)) {
            (Some(v), _) => v.width(),
            (None, Some((w, _))) => w,
            _ => self.other_type(id).and_then(|t| self.type_dims(&t)).map_or(0.0, |d| d[0]),
        }
    }

    /// Height at which `id` carries its riders: the top of its box, that of its type for what hangs.
    fn seat_height(&self, id: i32) -> f64 {
        if let Some((_, h)) = self.standing_size(id) {
            return f64::from(h);
        }
        if let Some(Place::Still(c, k)) = self.place_of(id)
            && let Some(height) = Server::interaction_height(&self.entities[&c][k].1)
        {
            return f64::from(height);
        }
        self.other_type(id).and_then(|t| self.type_dims(&t)).map_or(0.0, |d| f64::from(d[1]))
    }

    /// How far below its seat rider `id` stands: at its feet, except a mannequin, seated like a
    /// player.
    fn rider_attach(&self, id: i32) -> f64 {
        let Some(Place::Deco(c, k)) = self.place_of(id) else { return 0.0 };
        if crate::decoration::kind_of(&self.entities[&c][k].1) != Some(DKind::Mannequin) {
            return 0.0;
        }
        let scale = self.deco_attribute(id, "minecraft:scale").unwrap_or(1.0);
        crate::mobs::mounts::riding::vehicle_attach(None, 0.0) * scale
    }

    /// Tracking range (chunks) of `id`, neither a mob nor a player, on its own, and its riders.
    pub(crate) fn other_rider_range(&self, id: i32) -> (i32, &[Passenger]) {
        let range = match self.place_of(id) {
            Some(Place::Slot(Fam::Item | Fam::Orb | Fam::Fang, _)) => 6,
            Some(Place::Slot(Fam::Ominous, _)) => 8,
            Some(Place::Slot(Fam::Crystal, _)) => 16,
            Some(Place::Slot(Fam::Cart, i)) if !self.carts.list[i].as_ref().is_some_and(|c| c.kind.is_boat()) => 8,
            Some(Place::Slot(Fam::Proj, i)) => self.proj.list[i].kind.range(),
            Some(Place::Still(c, k) | Place::Deco(c, k)) => {
                match self.entities[&c][k].1.get("id").and_then(Nbt::as_str) {
                    Some("minecraft:marker") => 0,
                    Some("minecraft:mannequin") => 32,
                    _ => 10,
                }
            }
            Some(_) => 10,
            None => 0,
        };
        (range, self.riders_of(id))
    }

    /// What the tracking reads of `id`, neither a mob nor a player, standing at `pos` with a range of
    /// `chunks` of its own: the largest one among it and all it carries.
    pub(crate) fn shown_with_riders(&self, id: i32, pos: [f64; 3], chunks: i32) -> ShownFrom {
        self.shown_from(pos, self.tracking_with_passengers(chunks, self.rides.riders(id)))
    }

    /// Players holding `id`; `None` when its kind is announced to every player.
    fn holders_of(&self, id: i32) -> Option<Audience> {
        match self.place_of(id)? {
            Place::Still(c, _) | Place::Deco(c, _) => Some(self.holders_of_chunk(c)),
            Place::Slot(Fam::Proj, i) => Some(Audience::of(self.proj.list[i].track.observers)),
            Place::Slot(Fam::Crystal, i) => Some(Audience::of(self.mobs.end.crystals[i].observers)),
            Place::Slot(Fam::Cloud, i) => Some(Audience::of(self.proj.clouds[i].observers)),
            Place::Slot(Fam::Fang, i) => Some(Audience::of(self.mobs.ill.fangs[i].observers)),
            Place::Slot(Fam::Ominous, i) => Some(Audience::of(self.mobs.spawners.blocks.items[i].observers)),
            Place::Slot(Fam::Sim, i) => Some(Audience::of(self.bs.entities.list[i].observers)),
            _ => None,
        }
    }

    fn send_to_holders(&self, id: i32, e: Event) {
        match self.holders_of(id) {
            Some(to) if to.is_empty() => {}
            Some(to) => {
                self.to_audience(to, || {
                    let _ = self.send(e);
                });
            }
            None => {
                let _ = self.send(e);
            }
        }
    }

    /// The chunk that holds the kept compound `id` is written again at the next save: what rides is
    /// saved in its vehicle.
    fn rewrite_chunk_of(&mut self, id: i32) {
        if let Some((c, _)) = self.kept_entity_slot(id) {
            self.life.drop_chunks.insert(c);
        }
    }

    // ---------- Seats ----------

    /// Place of rider `p` (feet) on vehicle `vid`; `rider`: the mob `p` names.
    fn seat_point(&self, vid: i32, p: Passenger, rider: Option<&Mob>) -> Option<[f64; 3]> {
        let attach = match p {
            Passenger::Other(id) => self.rider_attach(id),
            _ => crate::mobs::mounts::riding::vehicle_attach(rider, self.width_of_vehicle(vid)),
        };
        if let Some(v) = self.mob_ref(vid) {
            let rank = v.mount.passengers.iter().position(|q| *q == p).unwrap_or(0);
            let point = self.passenger_point(v, rank, rider.is_some_and(|r| r.kind.is_animal()));
            let at = v.pos();
            return Some([at[0] + point[0], at[1] + point[1] - attach, at[2] + point[2]]);
        }
        if let Some(c) = self.cart_ref(vid) {
            let mut seat = Self::cart_seat(c, p, rider);
            if matches!(p, Passenger::Other(_)) {
                seat[1] -= attach;
            }
            return Some(seat);
        }
        let at = self.other_pos(vid)?;
        Some([at[0], at[1] + self.seat_height(vid) - attach, at[2]])
    }

    /// Place where the installed player sits on `vid`, neither a mob, a minecart nor a boat, and the
    /// top of that vehicle.
    pub(crate) fn player_seat_on(&self, vid: i32) -> Option<([f64; 3], [f64; 3])> {
        let at = self.other_pos(vid)?;
        let top = [at[0], at[1] + self.seat_height(vid), at[2]];
        Some((self.seat_point(vid, self.player_passenger(), None)?, top))
    }

    fn seat_rider(&mut self, vid: i32, p: Passenger) {
        match p {
            Passenger::Player(_) => {}
            Passenger::Mob(id) => {
                let Some(i) = self.mob_index(id) else { return };
                let Some(mut m) = self.mobs.list.take(i) else { return };
                if let Some(seat) = self.seat_point(vid, p, Some(&m)) {
                    m.set_pos(seat);
                    m.old = seat;
                }
                self.mobs.list.put(i, m);
            }
            Passenger::Other(id) => self.back_on_seat(vid, id),
        }
    }

    /// Rider `id`, neither a mob nor a player, put on its seat on `vid`.
    pub(crate) fn back_on_seat(&mut self, vid: i32, id: i32) {
        if let Some(seat) = self.seat_point(vid, Passenger::Other(id), None) {
            self.put_other_at(id, seat);
        }
    }

    /// Box of entity `id`, neither a mob nor a player.
    pub(crate) fn other_box(&self, id: i32) -> Option<rc_physics::Aabb> {
        if let Some(c) = self.cart_ref(id) {
            return Some(c.bbox());
        }
        if let Some((c, k)) = self.kept_entity_slot(id) {
            let n = &self.entities[&c][k].1;
            if let Some(b) = self.deco_box(n).or_else(|| Server::interaction_box(n)) {
                return Some(b);
            }
        }
        let p = self.other_pos(id)?;
        let [w, h, _] = self.type_dims(&self.other_type(id)?)?.map(f64::from);
        let half = w / 2.0;
        let (min, max) = ([p[0] - half, p[1], p[2] - half], [p[0] + half, p[1] + h, p[2] + half]);
        Some(rc_physics::Aabb { min, max })
    }

    /// The riders of `vid` follow it at once (it was teleported).
    pub(crate) fn seat_riders_of(&mut self, vid: i32) {
        if self.rides.is_empty() {
            return;
        }
        for p in self.riders_of(vid).to_vec() {
            if self.rides.carried(p.id()) {
                self.seat_rider(vid, p);
                self.seat_riders_of(p.id());
            }
        }
    }

    // ---------- Getting on ----------

    /// `p` enters the passenger list of `vid`, at rank `at` (`None`: where the game adds it, a
    /// player in front of a rider that is not one).
    fn link(&mut self, vid: i32, p: Passenger, at: Option<usize>) {
        let insert = |list: &mut Vec<Passenger>| match at {
            Some(i) => list.insert(i.min(list.len()), p),
            None if p.is_player() => add_player_passenger(list, p),
            None => list.push(p),
        };
        let mut first = false;
        let own_list = if let Some(m) = self.mobs.get_mut(vid) {
            first = m.mount.passengers.is_empty();
            insert(&mut m.mount.passengers);
            true
        } else if let Some(c) = self.cart_mut(vid) {
            insert(&mut c.passengers);
            true
        } else {
            insert(&mut self.rides.under.entry(vid).or_default().riders);
            false
        };
        self.rides.disturbed(vid);
        let facing = self.mob_ref(vid).and_then(crate::mobs::mounts::riding::rider_facing);
        if let Passenger::Mob(id) = p
            && let Some(i) = self.mob_index(id)
            && let Some(mut m) = self.mobs.list.take(i)
        {
            m.mount.vehicle = Some(vid);
            if let Some([yaw, pitch]) = facing {
                (m.yaw, m.pitch) = (yaw, pitch);
            }
            crate::mobs::end::shulker::asked_to_ride(&mut m);
            if crate::mobs::leash::is_leashed(&m) {
                self.leash_drop(&mut m, true, true);
            }
            if m.kind.non_controlling_rider()
                && let Some(v) = self.mobs.get_mut(vid)
            {
                v.mount.passive_riders.push(id);
            }
            self.mobs.list.put(i, m);
        }
        if let Passenger::Other(id) = p {
            self.stands_to_ride(id);
            if let Some(rot) = facing {
                self.turn_rider(id, rot);
            }
        }
        // The two systems that keep their own lists know the players and the mobs.
        if !own_list || matches!(p, Passenger::Other(_)) {
            self.rides.on.insert(p.id(), vid);
        }
        self.rewrite_chunk_of(p.id());
        self.rewrite_chunk_of(vid);
        self.ghast_feels(vid, |s, m| happy_ghast::on_passenger_added(s, m, first));
    }

    /// Vehicle `vid`, if it is a happy ghast, feels a rider that has just got on or off.
    pub(crate) fn ghast_feels(&mut self, vid: i32, felt: impl FnOnce(&mut Server, &mut Mob)) {
        if self.mobs.get(vid).is_some_and(|m| m.kind == Kind::HappyGhast)
            && let Some(i) = self.mob_index(vid)
            && let Some(mut m) = self.mobs.list.take(i)
        {
            felt(self, &mut m);
            self.mobs.list.put(i, m);
        }
    }

    /// Forced mount by a command of a pair the mob and minecart systems do not know: `rider` gets
    /// on `vehicle`, with its game event. False when that vehicle carries nobody.
    pub(crate) fn mount_any(&mut self, rider: E, vehicle: E) -> bool {
        let vid = self.ent_id(vehicle);
        if carries_nobody(&self.ent_type(vehicle)) || !self.in_this_world(vid) {
            return false;
        }
        let p = match rider {
            E::Player | E::OtherPlayer(_) => {
                return self.on_player(rider, |sv| sv.player_boards_other(vid, true)) == Some(true);
            }
            E::Mob(id) => Passenger::Mob(id),
            E::Item(id) | E::Orb(id) | E::Other(id) => Passenger::Other(id),
        };
        if !self.in_this_world(p.id()) {
            return false;
        }
        self.link(vid, p, None);
        self.seat_rider(vid, p);
        self.seat_riders_of(p.id());
        let src = match rider {
            E::Mob(id) => Src::Living(Ent::Mob(id)),
            _ => Src::Other,
        };
        let at = self.mob_ref(vid).map(|m| m.pos()).or_else(|| self.other_pos(vid)).unwrap_or_default();
        self.game_event_src("minecraft:entity_mount", at, Some(src), None);
        self.players_start_riding(vid);
        true
    }

    /// Rider `id` takes its standing pose to get on (only a mannequin has another one).
    fn stands_to_ride(&mut self, id: i32) {
        let bent = |n: &Nbt| n.get("pose").and_then(Nbt::as_str).is_some_and(|p| p != "standing");
        if self.deco_nbt(id).is_some_and(bent) {
            self.deco_edit(id, |n| nbtio::set(n, "pose", Nbt::String("standing".into())));
            let values = vec![(6, rc_proto_v777::entity::Meta::Pose(0))];
            self.send_to_holders(id, Event::Entity(EntityEvent::Data { id, values }));
        }
    }

    /// Entity `id`, neither a mob nor a player, riding nothing and touched by `c` (a minecart or a
    /// boat, out of its list), gets on it of its own accord, with the game event. It sits down when
    /// `c` ticks its passengers. False if there is no seat, if it has just got off a vehicle, or if it
    /// is what carries `c`.
    pub(crate) fn other_boards_cart(&mut self, c: &mut Cart, id: i32) -> bool {
        let waits = self.cart_ref(id).map_or_else(|| self.deco_boarding_cooldown(id), |o| o.boarding_cooldown);
        let carries_it = self.root_of_entity(c.id) == id;
        if waits > 0 || carries_it || !self.vehicle_can_add_passenger(c) {
            return false;
        }
        self.stands_to_ride(id);
        c.passengers.push(Passenger::Other(id));
        self.rides.on.insert(id, c.id);
        self.rides.disturbed(c.id);
        self.rewrite_chunk_of(id);
        self.game_event_src("minecraft:entity_mount", c.pos, Some(Src::Other), None);
        self.tell_players_aboard(c.id, None);
        true
    }

    /// The players `vid` carries, directly or not, started riding (criterion).
    fn players_start_riding(&mut self, vid: i32) {
        for p in self.riders_of(vid).to_vec() {
            match p {
                Passenger::Player(id) => {
                    let _ = self.on_player_by_id(id, |sv| sv.prog.ride_started = true);
                }
                _ => self.players_start_riding(p.id()),
            }
        }
    }

    /// The installed player sits on `vid`, neither a mob, a minecart nor a boat (`event`: with its
    /// game event and its criterion); false when it is not here.
    pub(crate) fn player_boards_other(&mut self, vid: i32, event: bool) -> bool {
        let Some(at) = self.other_pos(vid) else { return false };
        // The previous vehicle is left first.
        self.player_gets_off_first();
        let me = self.player_passenger();
        self.deco.seat = Some(vid);
        self.player_stands_up_to_ride();
        if event {
            self.prog.ride_started = true;
            self.game_event_at("minecraft:entity_mount", at, Some(Ent::Player));
        }
        self.link(vid, me, None);
        if let Some((seat, _)) = self.player_seat_on(vid) {
            self.teleport_to(seat);
            self.last_good = seat;
        }
        self.tell_rider_itself(vid);
        self.rides_tell();
        true
    }

    // ---------- Getting off ----------

    /// Entity `id` leaves the passenger list it is in, in a pair kept here; its former vehicle.
    fn unlink(&mut self, id: i32) -> Option<i32> {
        let vid = self.rides.on.remove(&id)?;
        if let Some(m) = self.mobs.get_mut(vid) {
            m.mount.passengers.retain(|p| p.id() != id);
        } else if let Some(c) = self.cart_mut(vid) {
            c.passengers.retain(|p| p.id() != id);
        } else if let Some(c) = self.rides.under.get_mut(&vid) {
            c.riders.retain(|p| p.id() != id);
        }
        self.rides.disturbed(vid);
        self.rewrite_chunk_of(id);
        self.rewrite_chunk_of(vid);
        self.ghast_feels(vid, happy_ghast::on_passenger_removed);
        self.cushion_left(vid);
        Some(vid)
    }

    /// The installed player leaves the list of its vehicle, neither a mob, a minecart nor a boat;
    /// the clients are told at once who is left on it.
    pub(crate) fn player_leaves_other(&mut self) {
        if let Some(vid) = self.unlink(self.player_id) {
            self.tell_rider_itself(vid);
            self.rides_tell();
        }
    }

    /// The installed player, just seated on `vid` or off it, is told who rides it before anything
    /// else, whether or not it holds that vehicle; so are those who hold it.
    fn tell_rider_itself(&mut self, vid: i32) {
        let list = self.passengers_event(vid);
        let me = self.installed_seat().map_or(Audience::HOST, Audience::guest);
        match self.holders_of(vid) {
            Some(to) => {
                let to = Audience { host: to.host || me.host, guests: to.guests | me.guests };
                self.to_audience(to, || {
                    let _ = self.send(list);
                });
            }
            None => {
                let _ = self.send(list);
            }
        }
        if let Some(c) = self.rides.under.get_mut(&vid) {
            c.sent = c.riders.iter().map(|p| p.id()).collect();
        }
    }

    /// Where a living entity of `size` standing at `from` gets off `vid`, neither a mob, a minecart nor
    /// a boat: on top of it, or in the free room nearest to `from`, no lower than the vehicle, once
    /// that vehicle is gone or if it stands in a portal block.
    pub(crate) fn off_other_vehicle(&self, vid: i32, from: [f64; 3], (w, h): (f32, f32)) -> [f64; 3] {
        match self.other_pos(vid) {
            Some(at) if !self.btag_id(block_of(at), TagId::Portals) => [at[0], at[1] + self.seat_height(vid), at[2]],
            gone => self.dismount_free(gone.map_or(from[1], |at| at[1]), from, f64::from(w), f64::from(h)),
        }
    }

    /// Mob `m` (out of the list) gets off a vehicle that is neither a mob, a minecart nor a boat
    /// ([`Server::off_other_vehicle`]). False if it rides none.
    pub(crate) fn mob_leaves_other(&mut self, m: &mut Mob) -> bool {
        let Some(vid) = self.unlink(m.id) else { return false };
        m.mount.vehicle = None;
        m.mount.boarding_cooldown = 60;
        crate::mobs::end::shulker::got_off(m);
        let at = self.other_pos(vid);
        let src = Src::Living(Ent::Mob(m.id));
        self.game_event_src("minecraft:entity_dismount", at.unwrap_or_else(|| m.pos()), Some(src), None);
        if !m.removed {
            m.place(self.off_other_vehicle(vid, m.pos(), (m.width(), m.height())));
        }
        m.old = m.pos();
        m.needs_sync = true;
        true
    }

    /// Rider `id`, neither a mob nor a player, gets off whatever carries it; false if it rides
    /// nothing.
    pub(crate) fn other_leaves_vehicle(&mut self, id: i32) -> bool {
        let Some(vid) = self.unlink(id) else { return false };
        let size = self.standing_size(id);
        let (at, to) = if let Some(v) = self.mob_ref(vid) {
            (Some(v.pos()), size.map(|s| self.stand_off_mob(id, v, s)))
        } else if let Some(c) = self.cart_ref(vid) {
            (Some(c.pos), size.map(|s| self.stand_off_cart(id, c, s)))
        } else {
            let from = self.other_pos(id);
            (self.other_pos(vid), from.zip(size).map(|(from, size)| self.off_other_vehicle(vid, from, size)))
        };
        self.set_down(id, at, to);
        true
    }

    /// The same, from a mob taken out of its list (removed, or throwing its riders off).
    pub(crate) fn other_leaves_mob(&mut self, id: i32, v: &mut Mob) {
        v.mount.passengers.retain(|p| *p != Passenger::Other(id));
        self.rides.on.remove(&id);
        happy_ghast::on_passenger_removed(self, v);
        let to = self.standing_size(id).map(|s| self.stand_off_mob(id, v, s));
        self.set_down(id, Some(v.pos()), to);
    }

    /// The same, for projectile `p` during its own tick.
    pub(crate) fn projectile_leaves_vehicle(&mut self, p: &mut Proj) {
        let Some(vid) = self.unlink(p.id) else { return };
        let at = self.mob_ref(vid).map(|m| m.pos()).or_else(|| self.other_pos(vid)).unwrap_or(p.pos);
        self.game_event_src("minecraft:entity_dismount", at, Some(Src::Other), None);
        p.needs_sync = true;
        p.track.got_off();
    }

    /// The same, from a minecart or a boat taken out of its list.
    pub(crate) fn other_leaves_cart(&mut self, id: i32, c: &mut Cart) {
        c.passengers.retain(|p| *p != Passenger::Other(id));
        self.rides.on.remove(&id);
        let to = self.standing_size(id).map(|s| self.stand_off_cart(id, c, s));
        self.set_down(id, Some(c.pos), to);
    }

    fn stand_off_mob(&self, id: i32, v: &Mob, (w, h): (f32, f32)) -> [f64; 3] {
        if v.removed || self.btag_id(block_of(v.pos()), TagId::Portals) {
            let p = self.other_pos(id).unwrap_or_else(|| v.pos());
            return self.dismount_free(v.pos()[1], p, f64::from(w), f64::from(h));
        }
        self.dismount_location(v, w, &[(w, h)])
    }

    fn stand_off_cart(&self, id: i32, c: &Cart, (w, h): (f32, f32)) -> [f64; 3] {
        if self.cart_gone_or_portal(c) {
            let p = self.other_pos(id).unwrap_or(c.pos);
            return self.cart_dismount_free(c, p, f64::from(w), f64::from(h));
        }
        if c.kind.is_boat() {
            return self.boat_dismount_location(c, w, self.ent_rot(E::Other(id))[0], &[(w, h)]);
        }
        self.cart_dismount_location(c, &[(w, h, &[0, 1, -1])])
    }

    /// Rider `id`, just off the old form of a mob that changes, gets on the new one `n` (out of the
    /// list) if there is room.
    pub(crate) fn rides_new_form(&mut self, id: i32, n: &mut Mob) {
        if self.other_pos(id).is_none() || !crate::mobs::mounts::riding::mount_has_room(n) {
            return;
        }
        n.mount.passengers.push(Passenger::Other(id));
        self.rides.on.insert(id, n.id);
        self.game_event_src("minecraft:entity_mount", n.pos(), Some(Src::Other), None);
    }

    /// The new form `n` (out of the list) of a mob that has just left vehicle `vid`, neither a mob nor
    /// a minecart, sits on it if nobody else does, without a game event.
    pub(crate) fn new_form_sits(&mut self, n: &mut Mob, vid: i32) {
        if self.other_pos(vid).is_none() || !self.rides.riders(vid).is_empty() {
            return;
        }
        self.rides.under.entry(vid).or_default().riders.push(Passenger::Mob(n.id));
        self.rides.on.insert(n.id, vid);
        self.rides.disturbed(vid);
        n.mount.vehicle = Some(vid);
    }

    /// Rider `id`, out of its vehicle's list: event at the vehicle, put `to` (a living one alone:
    /// the others stay where they sat), then its place sent in full.
    fn set_down(&mut self, id: i32, vehicle: Option<[f64; 3]>, to: Option<[f64; 3]>) {
        let Some(now) = self.other_pos(id) else { return };
        self.game_event_src("minecraft:entity_dismount", vehicle.unwrap_or(now), Some(Src::Other), None);
        if let Some(to) = to {
            self.put_other_at(id, to);
        }
        self.rewrite_chunk_of(id);
        let living = self.standing_size(id).is_some();
        match self.place_of(id) {
            Some(Place::Slot(Fam::Cart, i)) => {
                if let Some(c) = self.carts.list[i].as_mut() {
                    c.needs_sync = true;
                    c.boarding_cooldown = 60;
                    c.track.got_off();
                }
            }
            Some(Place::Slot(Fam::Sim, i)) => self.bs.entities.list[i].track.got_off(),
            Some(Place::Slot(Fam::Item, i)) => self.life.drops[i].track.got_off(),
            Some(Place::Slot(Fam::Orb, i)) => self.life.orbs[i].track.got_off(),
            Some(Place::Slot(Fam::Crystal, i)) => self.mobs.end.crystals[i].track.got_off(),
            Some(Place::Slot(Fam::Proj, i)) => {
                let p = &mut self.proj.list[i];
                p.needs_sync = true;
                p.track.got_off();
            }
            Some(Place::Deco(..)) if living => self.deco_got_off(id),
            // No tracking of its own: told where it is at once.
            Some(_) => {
                let [yaw, pitch] = self.ent_rot(E::Other(id));
                let there = Event::Entity(EntityEvent::Teleport(rc_proto_v777::entity::TeleportEntity {
                    id,
                    pos: to.unwrap_or(now),
                    velocity: [0.0; 3],
                    yaw,
                    pitch,
                    relative: 0,
                    on_ground: false,
                }));
                self.send_to_holders(id, there);
            }
            None => {}
        }
    }

    /// Entity `e`, not a player, gets off whatever carries it.
    pub(crate) fn ent_dismounts(&mut self, e: E) {
        match e {
            E::Mob(id) => {
                if let Some(i) = self.mob_index(id)
                    && let Some(mut m) = self.mobs.list.take(i)
                {
                    self.mob_leave_vehicle(&mut m);
                    self.mobs.list.put(i, m);
                }
            }
            E::Item(id) | E::Orb(id) | E::Other(id) => {
                self.other_leaves_vehicle(id);
            }
            E::Player | E::OtherPlayer(_) => {}
        }
    }

    /// Pairs broken since the last walk (vehicle killed or gone, rider picked up, exploded or
    /// killed): the rider of a missing vehicle gets off, a missing rider leaves the list. A player
    /// is looked after by its own seat (`cushion_seat_tick`).
    pub(crate) fn rides_tidy(&mut self) {
        if self.rides.on.is_empty() {
            return;
        }
        let pairs: Vec<(i32, i32)> = self.rides.on.iter().map(|(&r, &v)| (r, v)).collect();
        for (id, vid) in pairs {
            if self.rides.riders(vid).contains(&Passenger::Player(id)) {
                continue;
            }
            if !self.in_this_world(id) {
                self.rider_gone(id);
            } else if !self.in_this_world(vid) {
                self.gets_off(id);
            }
        }
    }

    /// Rider `id`, killed, picked up or otherwise destroyed on its vehicle, leaves it.
    fn rider_gone(&mut self, id: i32) {
        let Some(vid) = self.unlink(id) else { return };
        if let Some(at) = self.mob_ref(vid).map(|m| m.pos()).or_else(|| self.other_pos(vid)) {
            self.game_event_src("minecraft:entity_dismount", at, Some(Src::Other), None);
        }
    }

    /// Rider `id` of a pair kept here (a mob or an entity that is not a player) gets off.
    fn gets_off(&mut self, id: i32) {
        if let Some(i) = self.mob_index(id)
            && let Some(mut m) = self.mobs.list.take(i)
        {
            self.mob_leaves_other(&mut m);
            self.mobs.list.put(i, m);
        } else {
            self.other_leaves_vehicle(id);
        }
    }

    // ---------- Tick ----------

    /// The entity of slot `i` of family `f`, at `pos`, lives when the walk meets it now: its chunk ticks
    /// entities, and it did not come back to such a chunk during this walk.
    fn meets_to_tick(&self, f: Fam, i: usize, pos: [f64; 3]) -> bool {
        let ticks = if f == Fam::Deco { self.deco_ticks_at(pos) } else { self.entity_ticks_at(pos) };
        ticks && self.fam_rank(f, i).is_some_and(|rank| rank & 1 == 0)
    }

    /// Tick of slot `i` of family `f` when something rides ([`Rides::walked`]) or when the game is
    /// frozen under a player seated on such an entity: a rider waits for its vehicle, a vehicle's
    /// riders tick after it if it ticked itself. Mobs, minecarts and boats look after their own.
    pub(crate) fn visit_with_riders(&mut self, f: Fam, i: usize) {
        let id = match f {
            Fam::Cart => self.carts.list.get(i).and_then(|c| c.as_ref()).map(|c| c.id),
            Fam::Sim => self.bs.entities.list.get(i).map(|e| e.id),
            Fam::Item => self.life.drops.get(i).map(|d| d.id),
            Fam::Orb => self.life.orbs.get(i).map(|o| o.id),
            Fam::Proj => self.proj.list.get(i).map(|p| p.id),
            Fam::Crystal => self.mobs.end.crystals.get(i).map(|c| c.id),
            Fam::Cloud => self.proj.clouds.get(i).map(|c| c.id),
            Fam::Fang => self.mobs.ill.fangs.get(i).map(|f| f.id),
            Fam::Ominous => self.mobs.spawners.blocks.items.get(i).map(|o| o.id),
            Fam::Deco => self.deco_live_id(i),
            _ => None,
        };
        // Frozen: what is in no pair waits, except the families that sort out their own.
        let frozen = !self.cmd.ticking.runs();
        let Some(id) = id else {
            if !frozen || crate::walk::FROZEN & crate::walk::bit(f) != 0 {
                self.fam_visit(f, i);
            }
            return;
        };
        if self.rides.carried(id) {
            return;
        }
        if f == Fam::Cart {
            return self.fam_visit(f, i);
        }
        if frozen && !self.passengers_carry_player(self.rides.riders(id), id) {
            return;
        }
        let lives = self.other_pos(id).is_some_and(|pos| self.meets_to_tick(f, i, pos));
        self.fam_visit(f, i);
        if lives {
            self.tick_carried(id);
        }
    }

    /// A player sits on an entity that is neither a mob, a minecart nor a boat: that entity is never
    /// frozen.
    pub(crate) fn others_carry_player(&self) -> bool {
        self.rides.under.iter().any(|(&vid, c)| self.passengers_carry_player(&c.riders, vid))
    }

    /// Vehicles that never tick themselves (displays, interactions): their riders, after the walk.
    pub(crate) fn tick_riders_of_still_vehicles(&mut self) {
        if self.rides.under.is_empty() {
            return;
        }
        let runs = self.cmd.ticking.runs();
        let vehicles: Vec<i32> = self.rides.under.keys().copied().collect();
        for vid in vehicles {
            if !self.rides.carried(vid)
                && (runs || self.passengers_carry_player(self.rides.riders(vid), vid))
                && matches!(self.place_of(vid), Some(Place::Still(..)))
                && self.other_pos(vid).is_some_and(|p| self.entity_ticks_at(p))
            {
                self.tick_carried(vid);
            }
        }
    }

    /// Riders of `vid`, neither a mob, a minecart nor a boat, ticked after it.
    fn tick_carried(&mut self, vid: i32) {
        let Some(carried) = self.rides.under.get(&vid) else { return };
        let still_at = carried.still_at;
        let list = carried.riders.clone();
        let Some(at) = self.other_pos(vid) else {
            // Gone during its own tick: they get off where they are.
            for p in list.into_iter().filter(|p| !p.is_player()) {
                self.gets_off(p.id());
            }
            return;
        };
        // A model made of displays: nothing to do until its vehicle moves.
        if still_at == Some(at) {
            return;
        }
        let mut all_still = true;
        for p in list {
            match p {
                // Each player is seated in its own state; an entry whose player is gone or sits
                // elsewhere leaves the list.
                Passenger::Player(id) => {
                    all_still = false;
                    let seated = |sv: &mut Server| {
                        let here = sv.deco.seat == Some(vid) && sv.player_stands_here();
                        if here {
                            sv.cushion_seat_tick();
                        }
                        here
                    };
                    if self.on_player_by_id(id, seated) != Some(true) {
                        self.unlink(id);
                    }
                }
                Passenger::Mob(id) => {
                    all_still = false;
                    self.tick_mob_rider(vid, id);
                }
                Passenger::Other(id) => {
                    let still = matches!(self.place_of(id), Some(Place::Still(..)));
                    all_still &= still && self.rides.riders(id).is_empty();
                    self.tick_other_rider(vid, id);
                }
            }
        }
        if all_still && let Some(c) = self.rides.under.get_mut(&vid) {
            c.still_at = Some(at);
        }
    }

    /// Fall of its vehicle taken by rider `id`, neither a mob nor a player, and by what it carries.
    pub(crate) fn other_takes_fall(&mut self, id: i32, dist: f64, mult: f64, ty: &str) {
        if let Some((i, mut c)) = self.cart_take(id) {
            self.cart_takes_fall(&mut c, dist, mult, ty);
            self.cart_put(i, c);
        } else if self.standing_size(id).is_some()
            && let Some(n) = self.deco_nbt(id).cloned()
        {
            self.living_takes_fall(&n, id, dist, mult, ty);
        } else {
            let riders = self.riders_of(id).to_vec();
            self.propagate_fall_to(&riders, dist, mult, ty);
        }
    }

    fn tick_mob_rider(&mut self, vid: i32, id: i32) {
        let Some(i) = self.mob_index(id) else { return };
        let Some(mut m) = self.mobs.list.take(i) else { return };
        if m.removed || m.mount.vehicle != Some(vid) {
            self.mob_leaves_other(&mut m);
            self.mobs.list.put(i, m);
            return;
        }
        // Its own chunk must tick too: it may hang over the next one.
        if !self.entity_ticks_at(m.pos()) {
            self.mobs.list.put(i, m);
            return;
        }
        m.vel = [0.0; 3];
        self.tick_mob(&mut m);
        if m.mount.vehicle == Some(vid)
            && let Some(seat) = self.seat_point(vid, Passenger::Mob(id), Some(&m))
        {
            m.set_pos(seat);
        }
        m.fall_distance = 0.0;
        self.mobs.list.put(i, m);
        self.tick_passengers(id);
    }

    /// Rider `id`, neither a mob nor a player, ticked by its vehicle: motion zeroed, its own tick,
    /// back on its seat, then its own riders if it ticked.
    pub(crate) fn tick_other_rider(&mut self, vid: i32, id: i32) {
        let pos = self.other_pos(id).unwrap_or_default();
        let slot = match self.place_of(id) {
            Some(Place::Slot(f, i)) => Some((f, i)),
            Some(Place::Deco(..)) => self.deco_live_slot(id).map(|i| (Fam::Deco, i)),
            _ => None,
        };
        let lives = match slot {
            Some((f, i)) => self.meets_to_tick(f, i, pos),
            None => self.entity_ticks_at(pos),
        };
        if lives {
            self.stop_other(id);
        }
        if let Some((f, i)) = slot {
            self.fam_visit(f, i);
        }
        // Gone, before or during its tick.
        let Some(place) = self.place_of(id) else {
            self.rider_gone(id);
            return;
        };
        // Hanging over a chunk that does not tick, it stays as it is, wherever its vehicle goes.
        if !lives || self.rides.vehicle_of(id) != Some(vid) {
            return;
        }
        self.back_on_seat(vid, id);
        self.boat_holds_rider(vid, id);
        if self.standing_size(id).is_some()
            && let Some((c, k)) = self.kept_entity_slot(id)
            && matches!(self.entities[&c][k].1.get("fall_distance"), Some(Nbt::Double(d)) if *d != 0.0)
        {
            self.edit_kept_at(id, c, k, |n| nbtio::set(n, "fall_distance", Nbt::Double(0.0)));
        }
        if !matches!(place, Place::Slot(Fam::Cart, _)) {
            self.tick_carried(id);
        }
    }

    // ---------- Clients ----------

    /// Entity `id` is announced to the players being sent to: they are told the passenger lists it
    /// is in once everything of this step was announced.
    pub(crate) fn ride_member_announced(&self, id: i32) {
        if !self.rides.is_empty() && (self.rides.carried(id) || self.rides.under.contains_key(&id)) {
            self.rides.announced.borrow_mut().push((id, self.chosen_audience()));
        }
    }

    /// Passenger lists of the vehicles kept here sent when they changed, and those of the entities
    /// just announced to the players given them.
    pub(crate) fn rides_tell(&mut self) {
        let announced = std::mem::take(self.rides.announced.get_mut());
        if announced.is_empty() && self.rides.under.is_empty() {
            return;
        }
        let mut changed: Vec<i32> = Vec::new();
        for (&vid, c) in &mut self.rides.under {
            if !c.riders.iter().map(|p| p.id()).eq(c.sent.iter().copied()) {
                c.sent = c.riders.iter().map(|p| p.id()).collect();
                changed.push(vid);
            }
        }
        for &vid in &changed {
            self.send_to_holders(vid, self.passengers_event(vid));
        }
        self.rides.under.retain(|_, c| !c.riders.is_empty() || !c.kept.is_empty());
        let mut told: Vec<(i32, Option<Audience>)> = Vec::new();
        for (id, to) in announced {
            for vid in [Some(id), self.rides.vehicle_of(id)].into_iter().flatten() {
                if changed.contains(&vid) || told.contains(&(vid, to)) || self.riders_of(vid).is_empty() {
                    continue;
                }
                told.push((vid, to));
                let list = self.passengers_event(vid);
                match to {
                    Some(to) => {
                        self.to_audience(to, || {
                            let _ = self.send(list);
                        });
                    }
                    None => {
                        let _ = self.send(list);
                    }
                }
            }
        }
    }

    fn passengers_event(&self, vid: i32) -> Event {
        let passengers = self.riders_of(vid).iter().map(|p| p.id()).collect();
        Event::Entity(EntityEvent::Passengers { vehicle: vid, passengers })
    }

    /// Direct riders of `vid`, whatever it is.
    pub(crate) fn riders_of(&self, vid: i32) -> &[Passenger] {
        if let Some(m) = self.mobs.mob_ref_any(vid) {
            return &m.mount.passengers;
        }
        self.cart_ref(vid).map_or_else(|| self.rides.riders(vid), |c| &c.passengers)
    }

    // ---------- Reading ----------

    /// The passengers written in the compound of vehicle `id`, just created and neither a mob, a
    /// minecart nor a boat: made real by the next [`Server::rides_settle`].
    pub(crate) fn passengers_to_read(&mut self, id: i32, passengers: &[Nbt]) {
        if passengers.is_empty() {
            return;
        }
        let kept = passengers.iter().map(|p| KeptPassenger { nbt: p.clone(), after: Vec::new() });
        self.rides.under.entry(id).or_default().kept.extend(kept);
        self.rides.arrives(id);
    }

    /// Passenger `p` of mob `m` (out of the list), not a mob: kept at its place among the others until
    /// the next [`Server::rides_settle`] makes it real.
    pub(crate) fn keep_passenger(&mut self, m: &mut Mob, p: Nbt) {
        let after = m.mount.passengers.iter().map(|q| q.id()).collect();
        m.mount.foreign_passengers.push(KeptPassenger { nbt: p, after });
        if m.mount.foreign_passengers.len() == 1 {
            self.rides.arrives(m.id);
        }
    }

    /// The entities just read with chunk `c`: the passengers of those kept as compounds leave their
    /// vehicle's, then every passenger read is made real.
    pub(crate) fn rides_adopt(&mut self, c: (i32, i32)) {
        let Some(list) = self.entities.get_mut(&c) else { return };
        let mut read = Vec::new();
        for (id, n) in list.iter_mut() {
            let passengers = crate::mobs::mounts::riding::take_passengers(n);
            if !passengers.is_empty() {
                read.push((*id, passengers));
            }
        }
        for (id, passengers) in read {
            self.passengers_to_read(id, &passengers);
        }
        self.rides_settle(None);
    }

    /// The passengers of the vehicles read since the last call made real: each is read like any
    /// entity (with its own, at any depth) and rides by force, without event nor criterion. `at`:
    /// where a summon puts them all; without it they stay where they were saved until the first
    /// tick. One the game would not create (its species absent in peaceful, a UUID already there) is
    /// left out; one of a type nobody knows stays as read. On a vehicle that carries nobody, a summon
    /// leaves them all out, with their own; a chunk puts each in the world by itself.
    pub(crate) fn rides_settle(&mut self, at: Option<[f64; 3]>) {
        let mut next = 0;
        while let Some(&vid) = self.rides.arriving.get(next) {
            next += 1;
            let kept = if let Some(m) = self.mobs.get_mut(vid) {
                std::mem::take(&mut m.mount.foreign_passengers)
            } else if let Some(c) = self.cart_mut(vid) {
                std::mem::take(&mut c.foreign)
            } else if let Some(c) = self.rides.under.get_mut(&vid) {
                std::mem::take(&mut c.kept)
            } else {
                continue;
            };
            let alone = !kept.is_empty() && self.other_type(vid).is_some_and(|t| carries_nobody(&t));
            if alone {
                self.rides.under.remove(&vid);
                self.rewrite_chunk_of(vid);
                if at.is_some() {
                    continue;
                }
            }
            let mut unknown = Vec::new();
            let mut after_last = 0;
            for k in kept {
                let Some(ty) = k.nbt.get("id").and_then(Nbt::as_str).map(str::to_owned) else { continue };
                if !self.data.entity_types().is_some_and(|t| t.id(&ty).is_some()) {
                    unknown.push(k);
                    continue;
                }
                let riders = self.riders_of(vid);
                let rank = riders.iter().rposition(|p| k.after.contains(&p.id())).map_or(0, |i| i + 1).max(after_last);
                let vehicle = self.mob_ref(vid).map(|m| m.pos()).or_else(|| self.other_pos(vid)).unwrap_or_default();
                let Some(p) = self.read_rider(vehicle, &ty, k.nbt, at) else { continue };
                if alone {
                    continue;
                }
                self.link(vid, p, Some(rank));
                after_last = rank + 1;
                if at.is_some() {
                    self.seat_rider(vid, p);
                }
            }
            if unknown.is_empty() {
                continue;
            }
            if let Some(m) = self.mobs.get_mut(vid) {
                m.mount.foreign_passengers = unknown;
            } else if let Some(c) = self.cart_mut(vid) {
                c.foreign = unknown;
            } else {
                self.rides.under.entry(vid).or_default().kept = unknown;
            }
        }
        self.rides.arriving.clear();
    }

    /// A passenger of an entity at `vehicle` created from its compound; `None` when the game leaves
    /// it out.
    fn read_rider(
        &mut self,
        vehicle: [f64; 3],
        ty: &str,
        mut n: Nbt,
        at: Option<[f64; 3]>,
    ) -> Option<Passenger> {
        if let Some(at) = at {
            nbtio::set(&mut n, "Pos", doubles(at));
            crate::minecart::save::place_passengers_at(&mut n, at);
        }
        if let Some(u) = nbtio::uuid(n.get("UUID"))
            && self.ent_by_uuid(u).is_some()
        {
            return None;
        }
        if let Some(kind) = Kind::from_name(ty) {
            if kind.info().not_in_peaceful && self.level.difficulty_id() == 0 {
                return None;
            }
            self.next_entity += 1;
            return self.adopt_with_passengers(self.next_entity, &n, None).map(Passenger::Mob);
        }
        if crate::minecart::CKind::from_name(ty).is_some() {
            let c = self.cart_from_nbt(&n)?;
            let id = c.id;
            self.cart_add(c);
            return Some(Passenger::Other(id));
        }
        let pos = nbtio::f64s::<3>(n.get("Pos")).unwrap_or_default();
        if let Some(placed) = self.place_simulated(ty, pos, Some(&n)) {
            return placed.ok().map(|e| Passenger::Other(self.ent_id(e)));
        }
        Some(Passenger::Other(self.place_kept(ty, pos, n, Some(crate::decoration::chunk_of(vehicle)))))
    }

    /// The vehicle written in the player's file, neither a mob nor a minecart, back in the world with
    /// what it carries; false when it is not created.
    pub(crate) fn read_root_vehicle(&mut self, n: &Nbt) -> bool {
        let Some(ty) = n.get("id").and_then(Nbt::as_str).map(str::to_owned) else { return false };
        self.read_rider(self.pos, &ty, n.clone(), None).is_some()
    }

    /// The installed player put back on the entity of UUID `u`, not a mob, it left the world on:
    /// without game event nor criterion.
    pub(crate) fn player_boards_other_again(&mut self, u: u128) {
        // The views the commands read are drawn once per tick: what has just arrived is in the lists.
        let crystals = self.mobs.end.crystals.iter().map(|c| (c.uuid, c.id));
        let projectiles = self.proj.list.iter().map(|p| (p.uuid, p.id));
        let arrived = crystals.chain(projectiles).find(|(uuid, _)| *uuid == u).map(|(_, id)| id);
        let id = match (arrived, self.ent_by_uuid(u)) {
            (Some(id), _) | (None, Some(E::Other(id) | E::Item(id) | E::Orb(id))) => id,
            _ => return,
        };
        if self.cart_ref(id).is_some() {
            self.cart_ride_forced(id, E::Player);
        } else {
            self.player_boards_other(id, false);
        }
    }

    // ---------- Saving ----------

    /// UUID entity `id`, neither a mob nor a player, is saved with.
    pub(crate) fn other_uuid(&self, id: i32) -> Option<u128> {
        nbtio::uuid(self.other_nbt(id)?.get("UUID"))
    }

    /// `riders` and the passengers `kept` as read, as their vehicle's compound lists them.
    pub(crate) fn passengers_nbt(&self, riders: &[Passenger], kept: &[KeptPassenger]) -> Vec<Nbt> {
        let saved = riders.iter().map(|p| {
            let compound = match *p {
                Passenger::Player(_) => None,
                Passenger::Mob(id) => {
                    self.mob_ref(id).filter(|m| !m.removed && !m.dead).map(|m| self.save_with_passengers(m))
                }
                Passenger::Other(id) => self.other_nbt(id),
            };
            (p.id(), compound)
        });
        merged(saved, kept)
    }

    /// Mob `m` as `/data` and the predicates read it, its passengers included.
    pub(crate) fn mob_nbt_and_riders(&self, m: &Mob) -> Nbt {
        let mut n = self.mob_nbt(m);
        let list = self.passengers_nbt(&m.mount.passengers, &m.mount.foreign_passengers);
        if !list.is_empty() {
            nbtio::set(&mut n, "Passengers", Nbt::List(list));
        }
        n
    }

    /// Compound `n` of vehicle `id`, neither a mob, a minecart nor a boat, with its passengers.
    pub(crate) fn with_passengers(&self, id: i32, mut n: Nbt) -> Nbt {
        if let Some(c) = self.rides.under.get(&id) {
            let list = self.passengers_nbt(&c.riders, &c.kept);
            if !list.is_empty() {
                nbtio::set(&mut n, "Passengers", Nbt::List(list));
            }
        }
        n
    }

    /// Entity `id`, neither a mob nor a player, as the save writes it, passengers included.
    pub(crate) fn other_nbt(&self, id: i32) -> Option<Nbt> {
        let n = match self.place_of(id)? {
            Place::Slot(Fam::Cart, i) => return Some(self.cart_to_nbt(self.carts.list[i].as_ref()?)),
            Place::Still(c, k) | Place::Deco(c, k) => self.entities[&c][k].1.clone(),
            Place::Slot(Fam::Sim, i) => self.sim_entity_nbt(&self.bs.entities.list[i]),
            Place::Slot(Fam::Item, i) => self.item_ent_nbt(&self.life.drops[i]),
            Place::Slot(Fam::Orb, i) => self.orb_ent_nbt(&self.life.orbs[i]),
            Place::Slot(Fam::Proj, i) => self.proj_to_nbt(&self.proj.list[i]),
            Place::Slot(Fam::Crystal, i) => self.mobs.end.crystals[i].save(),
            Place::Slot(Fam::Cloud, i) => self.proj.clouds[i].to_nbt(self.portal_cooldown(id)),
            Place::Slot(Fam::Fang, i) => self.loose_nbt(Loose::Fang(&self.mobs.ill.fangs[i])),
            Place::Slot(Fam::Ominous, i) => self.loose_nbt(Loose::Ominous(&self.mobs.spawners.blocks.items[i])),
            Place::Slot(..) => return None,
        };
        Some(self.with_passengers(id, n))
    }

    /// The passengers of the vehicles kept as compounds written in them for the time of a save
    /// (`write`), then taken out again.
    pub(crate) fn passengers_in_kept_compounds(&mut self, write: bool) {
        let vehicles: Vec<i32> = self.rides.under.keys().copied().collect();
        for id in vehicles {
            let Some((c, k)) = self.kept_entity_slot(id) else { continue };
            let list = match self.rides.under.get(&id) {
                Some(carried) if write => self.passengers_nbt(&carried.riders, &carried.kept),
                _ => Vec::new(),
            };
            let Some((_, n)) = self.entities.get_mut(&c).and_then(|l| l.get_mut(k)) else { continue };
            if list.is_empty() {
                nbtio::remove(n, "Passengers");
            } else {
                nbtio::set(n, "Passengers", Nbt::List(list));
                self.life.drop_chunks.insert(c);
            }
        }
    }

    // ---------- Leaving the world with a vehicle ----------

    /// The riders of a vehicle about to go through a portal that are neither mobs nor players go
    /// back to compounds, at their rank in `riders`: made real again where it arrives.
    pub(crate) fn pack_riders(&mut self, riders: &mut Vec<Passenger>, kept: &mut Vec<KeptPassenger>) {
        let mut after = Vec::new();
        for p in std::mem::take(riders) {
            let Passenger::Other(id) = p else {
                after.push(p.id());
                riders.push(p);
                continue;
            };
            if let Some(nbt) = self.other_nbt(id) {
                kept.push(KeptPassenger { nbt, after: after.clone() });
            }
            self.rides.on.remove(&id);
            self.take_away(id);
        }
    }

    /// What `id`, neither a mob, a minecart nor a boat and just arrived from another world at `at`,
    /// carried there as compounds, made real again on it.
    pub(crate) fn riders_arrive(&mut self, id: i32, riders: &[Nbt], at: [f64; 3]) {
        self.passengers_to_read(id, riders);
        self.rides_settle(Some(at));
        self.tnt_aboard_went_through(id);
    }

    /// Entity `id` went through a portal on its vehicle: primed TNT will spare the portal blocks. Never
    /// saved, as in the game.
    pub(crate) fn tnt_went_through(&mut self, id: i32) {
        if let Some(Place::Slot(Fam::Sim, i)) = self.place_of(id) {
            let e = &mut self.bs.entities.list[i];
            e.used_portal |= matches!(e.kind, crate::blocks::entities::EntKind::Tnt(_));
        }
    }

    /// The same for all that `id` carries, whatever it is on.
    fn tnt_aboard_went_through(&mut self, id: i32) {
        for p in self.riders_of(id).to_vec() {
            self.tnt_went_through(p.id());
            self.tnt_aboard_went_through(p.id());
        }
    }

    /// The riders packed with vehicle `id` (a mob, a minecart or a boat), just arrived, and with the
    /// mobs it carries, made real again on them.
    pub(crate) fn riders_unpacked(&mut self, id: i32) {
        let vehicle = self.mob_ref(id).map(|m| (m.pos(), m.mount.foreign_passengers.is_empty()));
        let vehicle = vehicle.or_else(|| self.cart_ref(id).map(|c| (c.pos, c.foreign.is_empty())));
        if let Some((at, false)) = vehicle {
            self.rides.arrives(id);
            self.rides_settle(Some(at));
            self.tnt_aboard_went_through(id);
        }
        for p in self.riders_of(id).to_vec() {
            if let Passenger::Mob(rider) = p {
                self.riders_unpacked(rider);
            }
        }
    }

    /// Entity `id`, neither a mob, a minecart nor a boat, rides: it goes through a portal with its
    /// vehicle alone. Asked once per tick: its return delay runs out all the same.
    pub(crate) fn no_portal_for(&mut self, id: i32) -> bool {
        let rides = self.rides.carried(id);
        if rides {
            self.portal_delay_runs_out(id);
        }
        rides
    }

    /// What `id`, neither a mob, a minecart nor a boat and about to go to another world, carries: out
    /// of this one, as compounds `Server::passengers_to_read` makes real again on it over there.
    pub(crate) fn riders_packed(&mut self, id: i32) -> Vec<Nbt> {
        let Some(c) = self.rides.under.get(&id) else { return Vec::new() };
        let list = self.passengers_nbt(&c.riders, &c.kept);
        self.take_riders_away(id);
        self.rides.under.remove(&id);
        list
    }

    /// The riders of `id` leave the world without a trace, with all they carry.
    fn take_riders_away(&mut self, id: i32) {
        for p in self.riders_of(id).to_vec() {
            self.unlink(p.id());
            match p {
                Passenger::Player(_) => {}
                Passenger::Mob(id) => {
                    self.take_riders_away(id);
                    if let Some(m) = self.mobs.get_mut(id) {
                        m.removed = true;
                    }
                }
                Passenger::Other(o) => self.take_away(o),
            }
        }
    }

    /// Entity `id`, neither a mob nor a player, leaves the world without a trace, with all it
    /// carries.
    pub(crate) fn take_away(&mut self, id: i32) {
        self.take_riders_away(id);
        match self.place_of(id) {
            Some(Place::Still(c, k) | Place::Deco(c, k)) => {
                let held_by = self.holders_of_chunk(c);
                let Some(list) = self.entities.get_mut(&c) else { return };
                let (_, n) = list.remove(k);
                self.life.drop_chunks.insert(c);
                self.kept_index.forget(id, nbtio::uuid(n.get("UUID")).unwrap_or(0));
                self.deco_forget(id);
                if crate::decoration::client_visible(&n) && !held_by.is_empty() {
                    self.to_audience(held_by, || {
                        let _ = self.send(Event::Entity(EntityEvent::Remove(vec![id])));
                    });
                }
            }
            Some(Place::Slot(f, i)) => match f {
                Fam::Cart => {
                    if let Some(c) = self.carts.list[i].as_mut() {
                        c.removed = true;
                    }
                }
                Fam::Sim => self.bs.entities.list[i].removed = true,
                Fam::Item => self.life.drops[i].mark_removed(),
                Fam::Orb => self.life.orbs[i].mark_removed(),
                Fam::Proj => self.proj.list[i].removed = true,
                Fam::Crystal => self.mobs.end.crystals[i].removed = true,
                Fam::Cloud => self.proj.clouds[i].removed = true,
                Fam::Fang => self.mobs.ill.fangs[i].removed = true,
                Fam::Ominous => self.mobs.spawners.blocks.items[i].removed = true,
                _ => {}
            },
            None => {}
        }
    }
}
