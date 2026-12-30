//! Portals (S6) like the official 26.3 server: lighting the Nether portal (flint and steel, fire
//! charge, placed fire), frame breaking, search and creation of the exit portal (radius 16
//! towards the Nether, 128 towards the surface, coordinate scale, obsidian platform),
//! passage of the player (delay, return), of items, falling blocks, mobs and vehicles with what
//! they carry;
//! End portal frame (eyes), arrival platform, exit portal and credits,
//! End gateways. The dragon fight lives in `mobs/`; it creates the exit portal and
//! the gateways with the game's blocks, which this module knows how to cross.

use rc_client::{EntityEvent, Event};
use rc_data::PropKey;
use rc_physics::{Aabb, collide};
use rc_proto::nbt::Nbt;
use rc_packets::entity::TeleportEntity;

use crate::blocks::entities::FALLING_SIZE;
use crate::blocks::rules::*;
use crate::blocks::{Dir, Kind, P, flag};
use crate::dims::{END, EntPortal, NETHER, OVERWORLD, PortalKind, Proc, TicketSpot, Transition, rel};
use crate::mobs::brains::InteractSwing;
use crate::mobs::mob::{Ent, Mob, Passenger};
use crate::mobs::recent::happy_ghast;
use crate::mobs::recent::vibration::Src;
use crate::portal_shape::{self as ps, Axis, Cell, Rect, Shape};
use crate::portal_site::{SitePaths, dist_sqr};
use crate::server::Server;

/// Arrival point in the End.
pub(crate) const END_SPAWN: P = [100, 50, 0];
/// Return delay of entities other than the player.
pub(crate) const ENTITY_COOLDOWN: i32 = 300;
pub(crate) const PLAYER_COOLDOWN: i32 = 10;
/// Return delay of a projectile.
pub(crate) const PROJECTILE_COOLDOWN: i32 = 2;
/// Return delay of a vehicle (minecart, boat).
const CART_COOLDOWN: i32 = 10;

/// Where an entity stands and looks.
#[derive(Clone, Copy)]
pub(crate) struct Stance {
    pub(crate) pos: [f64; 3],
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
}

impl Stance {
    fn of(m: &Mob) -> Stance {
        Stance { pos: m.pos(), yaw: m.yaw, pitch: m.pitch }
    }
}

/// What a vehicle going through a portal takes along.
#[derive(Default)]
struct Aboard {
    /// Its riders and theirs, each after those it carries, out of the world they leave.
    mobs: Vec<Box<Mob>>,
    players: Vec<PlayerAboard>,
    /// Happy ghasts that carry someone to another world.
    ghasts: Vec<i32>,
    /// The riders being listed leave for another world as compounds with what they ride: UUID of that
    /// vehicle.
    packed: Option<u128>,
}

/// A player aboard a vehicle that passed, to follow it.
pub(crate) struct PlayerAboard {
    id: i32,
    /// What it rides, and where that arrives.
    vehicle: i32,
    vehicle_at: [f64; 3],
    to: Transition,
    /// UUID of what it rides when that was made again over there: it gets on it anew.
    again: Option<u128>,
}

/// Passage of a rider standing at `rider`, whose vehicle stands at `vehicle` and passes by `t`: its
/// offset to it is kept, and so is the difference of their rotations when the passage sets one.
fn rider_passage(t: &Transition, vehicle: Stance, rider: Stance) -> Transition {
    let difference = |flag: i32, d: f32| if t.relative & flag != 0 { 0.0 } else { d };
    Transition {
        pos: std::array::from_fn(|k| t.pos[k] + (rider.pos[k] - vehicle.pos[k])),
        yaw: t.yaw + difference(rel::Y_ROT, rider.yaw - vehicle.yaw),
        pitch: t.pitch + difference(rel::X_ROT, rider.pitch - vehicle.pitch),
        ..t.clone()
    }
}

/// State of entity `id` as its teleport tells it.
pub(crate) fn told_at(
    id: i32,
    pos: [f64; 3],
    velocity: [f64; 3],
    [yaw, pitch]: [f32; 2],
    on_ground: bool,
) -> TeleportEntity {
    TeleportEntity { id, pos, velocity, yaw, pitch, relative: 0, on_ground }
}

fn floor3(p: [f64; 3]) -> P {
    [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]
}

/// Bounds of a world border (x min, x max, z min, z max), capped at the absolute size
/// ±29,999,984 (the west bound of the border…).
pub(crate) fn bounds_of_border(b: &crate::commands::Border) -> [f64; 4] {
    let lim = 29_999_984.0;
    let half = b.size / 2.0;
    [
        (b.center[0] - half).clamp(-lim, lim),
        (b.center[0] + half).clamp(-lim, lim),
        (b.center[1] - half).clamp(-lim, lim),
        (b.center[1] + half).clamp(-lim, lim),
    ]
}

/// Box of an entity of width `w` and height `h` placed at `p`.
fn ent_box(p: [f64; 3], w: f64, h: f64) -> Aabb {
    Aabb { min: [p[0] - w / 2.0, p[1], p[2] - w / 2.0], max: [p[0] + w / 2.0, p[1] + h, p[2] + w / 2.0] }
}

fn hits(a: &Aabb, b: &Aabb) -> bool {
    (0..3).all(|i| a.max[i] > b.min[i] && a.min[i] < b.max[i])
}

/// Portal touched by a box: (kind, position), in x, y, z order.
pub(crate) struct Touch {
    pub kind: PortalKind,
    pub pos: P,
}

/// Ids of the three portal blocks.
#[derive(Clone, Copy)]
struct PortalBlocks {
    nether: u16,
    end: u16,
    gateway: u16,
}

impl PortalBlocks {
    fn kind_of(&self, block: u16) -> Option<PortalKind> {
        if block == self.nether {
            Some(PortalKind::Nether)
        } else if block == self.end {
            Some(PortalKind::End)
        } else if block == self.gateway {
            Some(PortalKind::Gateway)
        } else {
            None
        }
    }

    fn all(&self) -> [u16; 3] {
        [self.nether, self.end, self.gateway]
    }
}

/// The slab of the End portal block at `p`, which a box must touch to enter it.
fn end_portal_shape(p: P) -> Aabb {
    Aabb {
        min: [f64::from(p[0]), f64::from(p[1]) + 0.375, f64::from(p[2])],
        max: [f64::from(p[0]) + 1.0, f64::from(p[1]) + 0.75, f64::from(p[2]) + 1.0],
    }
}

/// `RUSTCRAFT_OPT_PORTAL_TOUCH_PREFILTER=0`: the portal check of every entity reads each cell of
/// its box, even when the palettes of the sections under the box hold no portal block.
fn touch_prefilter_enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_PORTAL_TOUCH_PREFILTER")
}

/// `RUSTCRAFT_OPT_BLOCKIDS=0`: the portal blocks of the per-cell checks looked up by name on every
/// call (hashed string lookups) instead of the ids kept by the block table.
fn block_ids_enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_BLOCKIDS")
}

/// `RUSTCRAFT_OPT_GATEWAY_LOOKUP_WITHOUT_COPY=0`: every cooldown lookup of an End gateway copies
/// the dimension name into its key.
fn gateway_lookup_without_copy_enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_GATEWAY_LOOKUP_WITHOUT_COPY")
}

/// `RUSTCRAFT_OPT_PORTAL_SEARCH_MEMORY=0`: every entity that crosses a portal reads again from disk
/// the chunks of the search that are not in memory.
fn portal_search_memory_enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_OPT_PORTAL_SEARCH_MEMORY")
}

/// Chunks asked for together along the line of a gateway's exit search: made at once by the
/// generation's threads, where one by one each chunk waited for the previous one. Up to three of
/// them (per direction) lie past the one the search stops at.
const GATEWAY_CHUNKS_TOGETHER: usize = 4;

/// `RUSTCRAFT_OPT_GATEWAY_CHUNKS_TOGETHER=0`: that line one chunk at a time.
fn gateway_chunks_together() -> usize {
    if rc_data::opt_switch!("RUSTCRAFT_OPT_GATEWAY_CHUNKS_TOGETHER") { GATEWAY_CHUNKS_TOGETHER } else { 1 }
}

/// Borrowed form of a gateway cooldown key (dimension, position): hashes and compares like the
/// owned `(String, P)`, so a lookup needs no copy of the name.
#[derive(Hash)]
pub(crate) struct GatewayKeyRef<'a>(pub(crate) &'a str, pub(crate) P);

impl hashbrown::Equivalent<(String, P)> for GatewayKeyRef<'_> {
    fn equivalent(&self, key: &(String, P)) -> bool {
        self.0 == key.0 && self.1 == key.1
    }
}

impl Server {
    /// Id of the Nether portal block, from the block table (or by name, `RUSTCRAFT_OPT_BLOCKIDS=0`).
    fn nether_portal_block(&self) -> u16 {
        if block_ids_enabled() { self.bs.t.id.nether_portal } else { self.block_id_of("nether_portal") }
    }

    /// Ids of the three portal blocks, from the block table or looked up by name.
    fn portal_blocks_by(&self, table_ids: bool) -> PortalBlocks {
        if table_ids {
            self.portal_blocks_from_table()
        } else {
            PortalBlocks {
                nether: self.block_id_of("nether_portal"),
                end: self.block_id_of("end_portal"),
                gateway: self.block_id_of("end_gateway"),
            }
        }
    }

    fn portal_blocks_from_table(&self) -> PortalBlocks {
        let id = &self.bs.t.id;
        PortalBlocks { nether: id.nether_portal, end: id.end_portal, gateway: id.end_gateway }
    }

    fn block_id_of(&self, name: &str) -> u16 {
        self.table().block_id(name)
    }

    fn is_block(&self, s: u32, name: &str) -> bool {
        self.view().block(s) == self.block_id_of(name)
    }

    /// Cell seen by the search for the Nether portal frame.
    pub(crate) fn portal_cell(&self, p: P) -> Cell {
        let s = self.get(p);
        let v = self.view();
        let b = v.block(s);
        if b == self.nether_portal_block() {
            Cell::Portal
        } else if v.is_air(s) || self.tag_id(crate::tag_bits::TagId::Fire, b) {
            Cell::Empty
        } else if self.tag_id(crate::tag_bits::TagId::NetherPortalFrame, b) {
            Cell::Frame
        } else {
            Cell::Other
        }
    }

    fn portal_shape_at(&self, p: P, axis: Axis) -> Shape {
        ps::find_any_shape(&|q| self.portal_cell(q), self.dim.height.min_y, p, axis)
    }

    fn empty_portal_shape(&self, p: P, preferred: Axis) -> Option<Shape> {
        ps::find_empty_shape(&|q| self.portal_cell(q), self.dim.height.min_y, p, preferred)
    }

    fn in_portal_dimension(&self) -> bool {
        self.dim.name == OVERWORLD || self.dim.name == NETHER
    }

    fn nether_portal_state(&self, axis: Axis) -> u32 {
        let v = self.view();
        v.set(v.default_state(self.block_id_of("nether_portal")), PropKey::Axis, axis.name())
    }

    fn create_portal_blocks(&mut self, s: &Shape) {
        let st = self.nether_portal_state(s.axis);
        for p in s.interior() {
            self.set_block(p, st, flag::CLIENTS | flag::KNOWN_SHAPE);
        }
    }

    /// Placed fire: an empty frame around it lights up; true if so.
    pub(crate) fn fire_lights_portal(&mut self, p: P) -> bool {
        if !self.in_portal_dimension() {
            return false;
        }
        let Some(shape) = self.empty_portal_shape(p, Axis::X) else { return false };
        self.create_portal_blocks(&shape);
        true
    }

    /// Shape update of a Nether portal block: air if the frame is no longer complete.
    pub(crate) fn portal_update_shape(&self, state: u32, p: P, dir: Dir, ns: u32) -> Option<u32> {
        let v = self.view();
        let pb = self.nether_portal_block();
        if v.block(state) != pb {
            return None;
        }
        let axis = v.get(state, PropKey::Axis).and_then(Axis::parse).unwrap_or(Axis::X);
        let update_axis = match dir {
            Dir::West | Dir::East => Some(Axis::X),
            Dir::North | Dir::South => Some(Axis::Z),
            _ => None,
        };
        let wrong = update_axis.is_some_and(|a| a != axis);
        if !wrong && v.block(ns) != pb && !self.portal_shape_at(p, axis).is_complete() {
            Some(self.air())
        } else {
            Some(state)
        }
    }

    // --- Lighting by the player. ---

    /// Fire possible at `p`; `facing`: horizontal direction
    /// of the player.
    pub(crate) fn fire_can_be_placed(&self, p: P, facing: Dir) -> bool {
        let s = self.get(p);
        if !self.view().is_air(s) {
            return false;
        }
        let fire = self.fire_state_for(p);
        let (bottom, blocks) = self.dim.height.bottom_and_blocks();
        let survives = (bottom..bottom + blocks).contains(&p[1])
            && (self.view().kind(fire) == Kind::SoulFire || self.can_survive(fire, p));
        survives || self.is_portal_spot(p, facing)
    }

    fn is_portal_spot(&self, p: P, facing: Dir) -> bool {
        if !self.in_portal_dimension() {
            return false;
        }
        let preferred = match facing.counter_clockwise() {
            Dir::West | Dir::East => Axis::X,
            _ => Axis::Z,
        };
        ps::frame_allows_fire(&|q| self.portal_cell(q), self.dim.height.min_y, p, preferred)
    }

    /// Horizontal direction of the player.
    pub(crate) fn player_facing(&self) -> Dir {
        match ((f64::from(self.yaw) / 90.0 + 0.5).floor() as i32) & 3 {
            0 => Dir::South,
            1 => Dir::West,
            2 => Dir::North,
            _ => Dir::East,
        }
    }

    /// Flint and steel or fire charge, held in hand slot `slot`, on a block (/ use of a fire
    /// charge on a block): whether it lit something; `None` for any other item.
    pub(crate) fn use_igniter(&mut self, slot: usize, item: &str, clicked: P, face: Dir) -> Option<bool> {
        let flint = item == "minecraft:flint_and_steel";
        if !flint && item != "minecraft:fire_charge" {
            return None;
        }
        let s = self.get(clicked);
        let v = self.view();
        let name = self.data.block_of(s).map(|b| b.name.clone()).unwrap_or_default();
        let lightable = v.has(s, PropKey::Lit)
            && !v.get_bool(s, PropKey::Lit)
            && !v.get_bool(s, PropKey::Waterlogged)
            && (name.ends_with("campfire") || name.ends_with("candle") || name.ends_with("candle_cake"));
        let mut used = false;
        // The flint and steel sets its blocks with the immediate-render flag, the fire charge not.
        let flags = if flint { flag::ALL | 8 } else { flag::ALL };
        let player = Some(crate::mobs::mob::Ent::Player);
        if lightable {
            let lit = v.set_bool(s, PropKey::Lit, true);
            self.igniter_sound(flint, clicked);
            self.set_block(clicked, lit, flags);
            self.game_event_block("minecraft:block_change", clicked, player, None);
            used = true;
        } else {
            let p = ps::add(clicked, face.step(), 1);
            if self.fire_can_be_placed(p, self.player_facing()) {
                if !flint {
                    self.igniter_sound(false, p);
                }
                let fire = self.fire_state_for(p);
                self.set_block(p, fire, flags);
                // Quirk kept: the flint and steel's "block placed" event is at the clicked block,
                // the fire charge's at the fire.
                self.game_event_block("minecraft:block_place", if flint { clicked } else { p }, player, None);
                if flint {
                    self.igniter_sound(true, p);
                }
                if flint
                    && self.trig_active("minecraft:placed_block")
                    && let Some(held) = self.slots[slot].clone()
                {
                    self.trig_location("minecraft:placed_block", p, Some(&held));
                }
                used = true;
            }
        }
        if used {
            self.award_stat("minecraft:used", item, 1);
            if flint {
                self.hurt_item(slot, 1);
            } else if self.game_mode != 1
                && let Some(st) = &mut self.slots[slot]
            {
                st.count -= 1;
                if st.count <= 0 {
                    self.slots[slot] = None;
                }
            }
            self.broadcast_menus();
        } else {
            self.mobs.interaction_swing = InteractSwing::None;
        }
        Some(used)
    }

    /// Sound of a flint and steel (category of the players) or of a fire charge (blocks) used at `p`:
    /// the acting player hears it from here too, their client plays neither.
    pub(crate) fn igniter_sound(&mut self, flint: bool, p: P) {
        let at = [f64::from(p[0]) + 0.5, f64::from(p[1]) + 0.5, f64::from(p[2]) + 0.5];
        if flint {
            let pitch = self.bs.rng.next_float() * 0.4 + 0.8;
            self.play_sound("minecraft:item.flintandsteel.use", 7, at, 1.0, pitch);
        } else {
            let a = self.bs.rng.next_float();
            let b = self.bs.rng.next_float();
            self.play_sound("minecraft:item.firecharge.use", 4, at, 1.0, (a - b) * 0.2 + 1.0);
        }
    }

    // --- Search and creation of the exit portal. ---

    /// `MOTION_BLOCKING` height of a column: first Y above the last blocking block.
    fn portal_surface_height(&self, x: i32, z: i32) -> i32 {
        let min = self.dim.height.min_y;
        let v = self.view();
        let cobweb = self.block_id_of("cobweb");
        let sapling = self.block_id_of("bamboo_sapling");
        for y in (min..self.top_y()).rev() {
            let s = self.get([x, y, z]);
            let b = v.block(s);
            let blocks = v.legacy_solid(s) && b != cobweb && b != sapling;
            if blocks || !self.fluid_of(s).is_empty() {
                return y + 1;
            }
        }
        min
    }

    /// Present chunks made complete at once (generation awaited): the game's direct access to a
    /// chunk from the server thread (portal search, structure pieces written into the live
    /// world). The wait wakes on each output of the generation thread, at most 60 s in all; a
    /// chunk that can be neither read nor generated stays missing. Tests: 300 s, an anti-hang
    /// guard only (a loaded machine, 2 cores for 32 test threads, generates far slower).
    pub(crate) fn load_now(&mut self, list: &[(i32, i32)]) {
        // Ahead of the view's requests: the whole server waits for these.
        self.request_ahead(list);
        let t = std::time::Instant::now();
        let budget = std::time::Duration::from_secs(if cfg!(test) { 300 } else { 60 });
        loop {
            let g = self.generator.as_ref().filter(|g| list.iter().any(|p| g.pending.contains(p)));
            let (Some(g), Some(left)) = (g, budget.checked_sub(t.elapsed())) else { break };
            // Output awaited without taking it (`poll_gen` reads it); ready with nothing to read:
            // the thread is gone.
            let ready = {
                let mut sel = crossbeam_channel::Select::new();
                sel.recv(&g.rx);
                sel.ready_timeout(left).is_ok() && !g.rx.is_empty()
            };
            if !ready {
                break;
            }
            self.poll_gen();
        }
    }

    fn chunks_around(p: P, r: i32) -> Vec<(i32, i32)> {
        let (x0, x1, z0, z1) = ((p[0] - r) >> 4, (p[0] + r) >> 4, (p[2] - r) >> 4, (p[2] + r) >> 4);
        (x0..=x1).flat_map(|x| (z0..=z1).map(move |z| (x, z))).collect()
    }

    /// Nether portal blocks of a chunk (sections whose palette contains some).
    fn portal_blocks_in(&self, c: &crate::chunk::Chunk, out: &mut Vec<P>) {
        let pb = self.nether_portal_block();
        let v = self.view();
        let min_y = self.dim.height.min_y;
        for (si, sec) in c.sections.iter().enumerate() {
            let maybe = match &sec.blocks {
                rc_world::Container::Single(s) => v.block(*s) == pb,
                rc_world::Container::Packed { palette: Some(p), .. } => p.iter().any(|&s| v.block(s) == pb),
                rc_world::Container::Packed { palette: None, .. } => true,
            };
            if !maybe {
                continue;
            }
            for i in 0..4096usize {
                if v.block(sec.blocks.get(i)) == pb {
                    let (x, y, z) = (i & 15, i >> 8, (i >> 4) & 15);
                    out.push([c.x * 16 + x as i32, min_y + si as i32 * 16 + y as i32, c.z * 16 + z as i32]);
                }
            }
        }
    }

    /// Nearest existing portal: square of radius 16 (towards the Nether) or 128, present chunks
    /// (finished or not) read without generation; the nearest then the lowest, then the first in the
    /// game's walk of the chunks (row by row along z, each row along x).
    pub(crate) fn find_closest_portal(&mut self, approx: P, to_nether: bool) -> Option<P> {
        self.find_closest_portal_with(approx, to_nether, portal_search_memory_enabled())
    }

    /// `find_closest_portal`; `remember`: the portal blocks of a chunk read from disk are kept for
    /// the next searches (the game too checks a chunk once per session). A portal block only appears
    /// or goes in a chunk of the table, which a chunk never leaves and where it is read live: what is
    /// remembered of a chunk still out of it stays true.
    pub(crate) fn find_closest_portal_with(&mut self, approx: P, to_nether: bool, remember: bool) -> Option<P> {
        let radius: i32 = if to_nether { 16 } else { 128 };
        let (cx, cz) = (approx[0] >> 4, approx[2] >> 4);
        let load_r = radius.div_euclid(16);
        let scan_r = load_r + 1;
        let mut found = Vec::new();
        let mut from_disk = Vec::new();
        // Out of the server for the time of the reads below.
        let mut known = self.dims.saved_portals.remove(&self.dim.name).unwrap_or_default();
        for x in cx - scan_r..=cx + scan_r {
            for z in cz - scan_r..=cz + scan_r {
                match self.chunks.get(&(x, z)) {
                    Some(Some(c)) => self.portal_blocks_in(c, &mut found),
                    // Asked for and not there: the disk may hold it unfinished.
                    _ if (x - cx).abs() <= load_r && (z - cz).abs() <= load_r => match known.get(&(x, z)) {
                        Some(blocks) if remember => found.extend_from_slice(blocks),
                        _ => from_disk.push((x, z)),
                    },
                    _ => {}
                }
            }
        }
        if !from_disk.is_empty() {
            let mut read = self.dim.load(&from_disk, &self.data, &self.states);
            // An unfinished chunk counts too: the whole surface of a world from before 1.18 is, once
            // converted, until a player comes near.
            let not_full = |l: &crate::world::Load| {
                matches!(l, crate::world::Load::Skipped(crate::chunk::Skip::NotFull(_)))
            };
            let unfinished: Vec<_> = read.extract_if(.., |(_, l)| not_full(l)).map(|(p, _)| p).collect();
            read.extend(self.dim.load_as_finished(&unfinished, &self.data, &self.states));
            for (p, l) in read {
                let mut blocks = Vec::new();
                match l {
                    crate::world::Load::Loaded(c) => self.portal_blocks_in(&c, &mut blocks),
                    // Read again next time: the error may pass.
                    crate::world::Load::Unreadable(_) => continue,
                    crate::world::Load::Absent | crate::world::Load::Skipped(_) => {}
                }
                found.extend_from_slice(&blocks);
                known.insert(p, blocks.into_boxed_slice());
            }
        }
        self.dims.saved_portals.insert(self.dim.name.clone(), known);
        let bounds = self.border_bounds();
        let best = found
            .into_iter()
            .filter(|p| (p[0] - approx[0]).abs() <= radius && (p[2] - approx[2]).abs() <= radius)
            .filter(|p| Self::block_in_border(bounds, *p))
            .min_by_key(|p| (dist_sqr(*p, approx), p[1], p[2] >> 4, p[0] >> 4))?;
        // Block re-read in the world (loaded chunk): it must still have an axis.
        self.load_now(&Self::chunks_around(best, 21));
        let s = self.get(best);
        self.view().has(s, PropKey::Axis).then_some(best)
    }

    fn can_portal_replace(&self, p: P) -> bool {
        let s = self.get(p);
        (self.view().replaceable(s) || self.view().is_air(s)) && self.fluid_of(s).is_empty()
    }

    fn can_host_frame(&self, origin: P, dir: Dir, offset: i32) -> bool {
        let cw = dir.clockwise().step();
        let d = dir.step();
        for width in -1..3 {
            for height in -1..4 {
                let p = [
                    origin[0] + d[0] * width + cw[0] * offset,
                    origin[1] + height,
                    origin[2] + d[2] * width + cw[2] * offset,
                ];
                if height < 0 && !self.view().legacy_solid(self.get(p)) {
                    return false;
                }
                if height >= 0 && !self.can_portal_replace(p) {
                    return false;
                }
            }
        }
        true
    }

    /// Creation of the exit portal.
    pub(crate) fn create_portal(&mut self, origin: P, axis: Axis) -> Option<Rect> {
        let dir = match axis {
            Axis::X => Dir::East,
            Axis::Z => Dir::South,
        };
        let d = dir.step();
        let min_y = self.dim.height.min_y;
        let max_placeable = self.max_placeable_y();
        self.load_now(&Self::chunks_around(origin, 16 + 4));
        let bounds = self.border_bounds();
        let site = self.portal_site(origin, dir, SitePaths::from_switches());
        let obsidian = self.view().default_state(self.block_id_of("obsidian"));
        let air = self.air();
        let base = match site {
            Some(site) => site,
            None => {
                let min_start = (min_y + 1).max(70);
                let max_start = max_placeable - 9;
                if max_start < min_start {
                    return None;
                }
                let b = [origin[0] - d[0], origin[1].clamp(min_start, max_start), origin[2] - d[2]];
                let b = Self::clamp_to_border(bounds, f64::from(b[0]), f64::from(b[1]), f64::from(b[2]));
                // Brought back inside the border, the fallback can land far from the loaded chunks.
                self.load_now(&Self::chunks_around(b, 3));
                let cw = dir.clockwise().step();
                for bx in -1..2 {
                    for w in 0..2 {
                        for h in -1..3 {
                            let p = [b[0] + w * d[0] + bx * cw[0], b[1] + h, b[2] + w * d[2] + bx * cw[2]];
                            self.set_block(p, if h < 0 { obsidian } else { air }, flag::ALL);
                        }
                    }
                }
                b
            }
        };
        for w in -1..3 {
            for h in -1..4 {
                if w == -1 || w == 2 || h == -1 || h == 3 {
                    self.set_block([base[0] + w * d[0], base[1] + h, base[2] + w * d[2]], obsidian, flag::ALL);
                }
            }
        }
        let portal = self.nether_portal_state(axis);
        for w in 0..2 {
            for h in 0..3 {
                self.set_block(
                    [base[0] + w * d[0], base[1] + h, base[2] + w * d[2]],
                    portal,
                    flag::CLIENTS | flag::KNOWN_SHAPE,
                );
            }
        }
        Some(Rect { min: base, size1: 2, size2: 3 })
    }

    /// Site of the exit portal, the former walk kept as the reference (`SitePaths::REFERENCE`):
    /// every cell read through the server's lookup, column height scanned with the former rule.
    pub(crate) fn portal_site_cell_by_cell(&self, origin: P, dir: Dir) -> Option<P> {
        self.portal_site_cell_by_cell_with_height(origin, dir, |x, z| self.portal_surface_height(x, z))
    }

    /// The reference walk with the column height given by `surface_height` (tests compare the
    /// heightmap path with this walk fed by the game's height rule).
    pub(crate) fn portal_site_cell_by_cell_with_height(
        &self,
        origin: P,
        dir: Dir,
        surface_height: impl Fn(i32, i32) -> i32,
    ) -> Option<P> {
        let d = dir.step();
        let min_y = self.dim.height.min_y;
        let max_placeable = self.max_placeable_y();
        let (mut full_d, mut full_p): (f64, Option<P>) = (-1.0, None);
        let (mut part_d, mut part_p): (f64, Option<P>) = (-1.0, None);
        let bounds = self.border_bounds();
        let in_border = |p: P| Self::block_in_border(bounds, p);
        for col in ps::spiral(origin, 16, Dir::East, Dir::South) {
            let height = max_placeable.min(surface_height(col[0], col[2]));
            if !(in_border(col) && in_border(ps::add(col, d, 1))) {
                continue;
            }
            let mut y = height;
            while y >= min_y {
                let mut p = [col[0], y, col[2]];
                if self.can_portal_replace(p) {
                    let first_empty = y;
                    while y > min_y {
                        p[1] -= 1;
                        if !self.can_portal_replace(p) {
                            break;
                        }
                        y -= 1;
                    }
                    if y + 4 <= max_placeable {
                        let dy = first_empty - y;
                        if dy <= 0 || dy >= 3 {
                            let at = [col[0], y, col[2]];
                            if self.can_host_frame(at, dir, 0) {
                                let dist = dist_sqr(origin, at) as f64;
                                if self.can_host_frame(at, dir, -1)
                                    && self.can_host_frame(at, dir, 1)
                                    && (full_d == -1.0 || full_d > dist)
                                {
                                    full_d = dist;
                                    full_p = Some(at);
                                }
                                if full_d == -1.0 && (part_d == -1.0 || part_d > dist) {
                                    part_d = dist;
                                    part_p = Some(at);
                                }
                            }
                        }
                    }
                }
                y -= 1;
            }
        }
        if full_d == -1.0 && part_d != -1.0 {
            full_p = part_p;
        }
        full_p
    }

    /// Rectangle of blocks identical to that of `p` (portal), axis of the state.
    fn portal_rect(&self, p: P) -> (Rect, Axis) {
        let s = self.get(p);
        let axis = self.view().get(s, PropKey::Axis).and_then(Axis::parse).unwrap_or(Axis::X);
        let a1 = match axis {
            Axis::X => 0,
            Axis::Z => 2,
        };
        (ps::largest_rectangle(p, a1, 21, 1, 21, &|q| self.get(q) == s), axis)
    }

    /// Bounds of the world border (x min, x max, z min, z max), capped at the absolute size
    /// ±29,999,984 (the west bound of the border…).
    pub(crate) fn border_bounds(&self) -> [f64; 4] {
        bounds_of_border(&self.cmd.border)
    }

    /// Block inside the border (low corner of the block).
    pub(crate) fn block_in_border(bounds: [f64; 4], p: P) -> bool {
        let (x, z) = (f64::from(p[0]), f64::from(p[2]));
        x >= bounds[0] && x < bounds[1] && z >= bounds[2] && z < bounds[3]
    }

    /// Low corner and high corner (minus 1e-5) inside the border.
    pub(crate) fn box_in_border(&self, b: &Aabb) -> bool {
        let w = self.border_bounds();
        let e = f64::from(1.0e-5f32);
        let ok = |x: f64, z: f64| x >= w[0] && x < w[1] && z >= w[2] && z < w[3];
        ok(b.min[0], b.min[2]) && ok(b.max[0] - e, b.max[2] - e)
    }

    /// The permitted-interaction test in the world for a player: the block must be inside the border (the
    /// spawn protection does not exist in singleplayer).
    pub(crate) fn may_interact(&self, p: P) -> bool {
        Self::block_in_border(self.border_bounds(), p)
    }

    /// Position brought back inside the border, block that contains it.
    fn clamp_to_border(bounds: [f64; 4], x: f64, y: f64, z: f64) -> P {
        let e = f64::from(1.0e-5f32);
        [
            x.clamp(bounds[0], bounds[1] - e).floor() as i32,
            y.floor() as i32,
            z.clamp(bounds[2], bounds[3] - e).floor() as i32,
        ]
    }

    /// Nearest free position for an entity:
    /// allowed centers = square of the width, 1 block high, grown by 1e-6; boxes of the neighbouring
    /// blocks inside the border, grown by half the size; free point nearest to the center.
    fn collision_free(&self, bottom: [f64; 3], w: f64, h: f64) -> [f64; 3] {
        if w > 4.0 || h > 4.0 {
            return bottom;
        }
        let center = [bottom[0], bottom[1] + h / 2.0, bottom[2]];
        let e = 1.0e-6;
        let allowed = (
            [center[0] - w / 2.0 - e, center[1] - e, center[2] - w / 2.0 - e],
            [center[0] + w / 2.0 + e, center[1] + 1.0 + e, center[2] + w / 2.0 + e],
        );
        self.free_position(allowed, center, w, h).map_or(bottom, |c| [c[0], c[1] - h / 2.0, c[2]])
    }

    /// Nearest free center to `center` among the allowed centers `allowed`, for a
    /// box w × h × w: collisions of the blocks around, inside the border,
    /// grown by half the size.
    pub(crate) fn free_position(&self, allowed: ps::Bounds, center: [f64; 3], w: f64, h: f64) -> Option<[f64; 3]> {
        let search = Aabb {
            min: [allowed.0[0] - w, allowed.0[1] - h, allowed.0[2] - w],
            max: [allowed.1[0] + w, allowed.1[1] + h, allowed.1[2] + w],
        };
        let mut boxes = Vec::new();
        collide::collect(&self.world(), &search, &mut boxes);
        let bounds = self.border_bounds();
        let eps = f64::from(1.0e-5f32);
        let inside = |x: f64, z: f64| x >= bounds[0] && x < bounds[1] && z >= bounds[2] && z < bounds[3];
        let grown: Vec<ps::Bounds> = boxes
            .iter()
            .filter(|b| inside(b.min[0], b.min[2]) && inside(b.max[0] - eps, b.max[2] - eps))
            .map(|b| {
                (
                    [b.min[0] - w / 2.0, b.min[1] - h / 2.0, b.min[2] - w / 2.0],
                    [b.max[0] + w / 2.0, b.max[1] + h / 2.0, b.max[2] + w / 2.0],
                )
            })
            .collect();
        ps::closest_free_point(allowed, &grown, center)
    }

    /// Destination through a Nether portal for an
    /// entity of size `w`×`h` at `pos`, entered at `entry`. `centered` (player, mob, minecart,
    /// boat): it arrives in the middle of the portal's thickness; anything else keeps its distance
    /// to the portal's plane.
    pub(crate) fn nether_destination(
        &mut self,
        entry: P,
        pos: [f64; 3],
        w: f64,
        h: f64,
        spectator: bool,
        centered: bool,
    ) -> Option<Transition> {
        let from = self.dim.name.clone();
        let to = if from == NETHER { OVERWORLD } else { NETHER };
        if !self.world_dimensions().iter().any(|d| d == to) {
            return None;
        }
        let to_nether = to == NETHER;
        let scale = ps::teleport_scale(self.coordinate_scale(&from), self.coordinate_scale(to));
        // Entry portal: axis, rectangle and relative position (departure world).
        let entry_state = self.get(entry);
        let (entry_axis, offset) = match self.view().get(entry_state, PropKey::Axis).and_then(Axis::parse) {
            Some(axis) => {
                let (rect, _) = self.portal_rect(entry);
                let [right, up, forward] = ps::relative_position(rect, axis, pos, w, h);
                (axis, [right, up, if centered { 0.0 } else { forward }])
            }
            None => (Axis::X, [0.5, 0.0, 0.0]),
        };
        let source_axis = entry_axis;
        self.in_world(to, |s| {
            // Clamped by the arrival dimension's border, the active one inside this visit.
            let approx = Self::clamp_to_border(s.border_bounds(), pos[0] * scale, pos[1], pos[2] * scale);
            let (rect, ticket_at) = match s.find_closest_portal(approx, to_nether) {
                Some(p) => (s.portal_rect(p).0, Some(p)),
                None => {
                    if spectator {
                        return None;
                    }
                    let r = s.create_portal(approx, source_axis);
                    if r.is_none() {
                        eprintln!("singleplayer: portal cannot be created (world border?)");
                    }
                    (r?, None)
                }
            };
            // An existing portal holds the ticket at the block found; a new one at the arrival.
            let ticket = ticket_at.map_or(TicketSpot::AtArrival, TicketSpot::AtPortalBlock);
            let exit_state = s.get(rect.min);
            let exit_axis = s.view().get(exit_state, PropKey::Axis).and_then(Axis::parse).unwrap_or(Axis::X);
            let (target, rotation) = ps::exit_position(rect, exit_axis, entry_axis, offset, w, h);
            let free = s.collision_free(target, w, h);
            Some(Transition {
                dim: to.to_owned(),
                pos: free,
                yaw: rotation,
                pitch: 0.0,
                relative: rel::DELTA | rel::ROTATION,
                sound: true,
                ticket: Some(ticket),
                missing_respawn: false,
            })
        })
    }

    /// Obsidian platform of the End.
    pub(crate) fn create_end_platform(&mut self, origin: P, drop_resources: bool) {
        let obsidian = self.block_id_of("obsidian");
        let air = self.view().default_state(self.table().id.air);
        for dz in -2..=2 {
            for dx in -2..=2 {
                for dy in -1..3 {
                    let p = [origin[0] + dx, origin[1] + dy, origin[2] + dz];
                    let want = if dy == -1 { obsidian } else { self.table().id.air };
                    if self.view().block(self.get(p)) != want {
                        if drop_resources {
                            self.destroy_block(p, true, 512);
                        }
                        let st = if dy == -1 { self.view().default_state(obsidian) } else { air };
                        self.set_block(p, st, flag::ALL);
                    }
                }
            }
        }
    }

    /// Destination through an End portal.
    pub(crate) fn end_destination(&mut self, is_player: bool) -> Option<Transition> {
        let from_end = self.dim.name == END;
        if from_end {
            if is_player {
                return Some(self.respawn_transition(false));
            }
            let spawn_dim = self.level.spawn_dimension.clone();
            let sp = self.level.effective_spawn_pos();
            let (yaw, pitch) = (self.level.spawn_yaw, self.level.spawn_pitch);
            return self.in_world(&spawn_dim, |s| {
                s.load_now(&Self::chunks_around(sp, 0));
                let top = s.heightmap_no_leaves(sp[0], sp[2]);
                Some(Transition {
                    dim: spawn_dim.clone(),
                    pos: [f64::from(sp[0]) + 0.5, f64::from(top), f64::from(sp[2]) + 0.5],
                    yaw,
                    pitch,
                    relative: rel::DELTA | rel::ROTATION,
                    sound: true,
                    ticket: Some(TicketSpot::AtArrival),
                    missing_respawn: false,
                })
            });
        }
        if !self.world_dimensions().iter().any(|d| d == END) {
            return None;
        }
        self.in_world(END, |s| {
            let base = [END_SPAWN[0], END_SPAWN[1] - 1, END_SPAWN[2]];
            s.load_now(&Self::chunks_around(base, 3));
            // A spectator arrives without making it.
            if !(is_player && s.game_mode == 3) {
                s.create_end_platform(base, true);
            }
            let y = if is_player { f64::from(END_SPAWN[1]) - 1.0 } else { f64::from(END_SPAWN[1]) };
            Some(Transition {
                dim: END.to_owned(),
                pos: [f64::from(END_SPAWN[0]) + 0.5, y, f64::from(END_SPAWN[2]) + 0.5],
                yaw: 90.0,
                pitch: 0.0,
                relative: rel::DELTA | rel::X_ROT,
                sound: true,
                ticket: Some(TicketSpot::AtArrival),
                missing_respawn: false,
            })
        })
    }

    /// `MOTION_BLOCKING_NO_LEAVES` height (spawn point of entities).
    fn heightmap_no_leaves(&self, x: i32, z: i32) -> i32 {
        // Same rule as the game's map (tag no leaves or fluid), live map first.
        self.hm_no_leaves(x, z)
    }

    // --- Player. ---

    /// Portals touched by a box (box shrunk by 1e-5, like the check of blocks passed through).
    pub(crate) fn portals_touched(&self, b: &Aabb) -> Vec<Touch> {
        self.portals_touched_with(b, touch_prefilter_enabled(), block_ids_enabled())
    }

    /// `portals_touched` with the palette prefilter on or off, portal ids from the block table or
    /// looked up by name.
    pub(crate) fn portals_touched_with(&self, b: &Aabb, prefilter: bool, table_ids: bool) -> Vec<Touch> {
        let e = 1.0e-5;
        let shrunk =
            Aabb { min: [b.min[0] + e, b.min[1] + e, b.min[2] + e], max: [b.max[0] - e, b.max[1] - e, b.max[2] - e] };
        let lo = floor3(shrunk.min);
        let hi = floor3(shrunk.max);
        let blocks = self.portal_blocks_by(table_ids);
        // Called for every mob, item and entity at every tick, nearly always far from any portal:
        // the palettes of the one to four sections under the box say so without reading a cell.
        if prefilter && !self.portal_in_sections(lo, hi, blocks.all()) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let p = [x, y, z];
                    let Some(kind) = blocks.kind_of(self.state_block(self.get(p))) else { continue };
                    if kind == PortalKind::End && !hits(&shrunk, &end_portal_shape(p)) {
                        continue;
                    }
                    out.push(Touch { kind, pos: p });
                }
            }
        }
        out
    }

    fn player_delay(&self, kind: PortalKind) -> i32 {
        if kind != PortalKind::Nether {
            return 0;
        }
        let rule = if self.abilities().invulnerable {
            "minecraft:players_nether_portal_creative_delay"
        } else {
            "minecraft:players_nether_portal_default_delay"
        };
        let default = if self.abilities().invulnerable { 0 } else { 80 };
        self.rules.get(rule).and_then(Nbt::as_i64).map_or(default, |v| v.max(0) as i32)
    }

    pub(crate) fn player_portal_tick(&mut self) {
        if self.dims.won_game {
            return;
        }
        let alive = !self.life.vit.dead;
        // Spectator: no block effects (no portal). F04: a passenger player is not in a portal, it
        // passes with what it rides (no credits either).
        if alive && self.game_mode != 3 && !self.player_riding_any() {
            let b = self.player_aabb();
            for t in self.portals_touched(&b) {
                match t.kind {
                    PortalKind::End if self.dim.name == END && !self.dims.seen_credits => {
                        self.show_end_credits();
                        return;
                    }
                    PortalKind::Gateway => {
                        if !self.gateway_cooling(t.pos) {
                            self.dims.player.set_inside(t.kind, t.pos, PLAYER_COOLDOWN);
                            self.gateway_trigger(t.pos);
                        }
                    }
                    k => self.dims.player.set_inside(k, t.pos, PLAYER_COOLDOWN),
                }
            }
        }
        // Portal handling.
        let mut ep = self.dims.player;
        if ep.cooldown > 0 {
            ep.cooldown -= 1;
        }
        let mut go = None;
        if let Some(mut pr) = ep.proc {
            let delay = self.player_delay(pr.kind);
            // F04: a passenger player does not change dimension.
            let can_use = alive && !self.player_riding_any();
            if pr.process(can_use, delay) {
                ep.cooldown = PLAYER_COOLDOWN;
                go = Some(pr);
                ep.proc = Some(pr);
            } else {
                ep.proc = if pr.expired() { None } else { Some(pr) };
            }
        }
        self.dims.player = ep;
        let Some(pr) = go else { return };
        let (w, h, _) = self.player_dims();
        let t = match pr.kind {
            PortalKind::Nether => self.nether_destination(pr.entry, self.pos, w, h, self.game_mode == 3, true),
            PortalKind::End => self.end_destination(true),
            PortalKind::Gateway => self.gateway_destination(pr.entry, false),
        };
        let Some(t) = t else { return };
        if t.dim == NETHER
            && self.dim.name != NETHER
            && !self.rule("minecraft:allow_entering_nether_using_portals", true)
        {
            return;
        }
        let ticket = t.ticket_pos().map(|at| (t.dim.clone(), at));
        self.teleport_player(t);
        if let Some((d, at)) = ticket {
            self.place_portal_ticket(&d, at);
        }
    }

    /// Spectator who clicks a portal (Nether, End, gateway): immediate passage to its
    /// destination, otherwise red message "impossible to teleport". True if it was a portal.
    pub(crate) fn spectator_portal(&mut self, p: P) -> bool {
        let s = self.get(p);
        let kind = if self.is_block(s, "minecraft:nether_portal") {
            PortalKind::Nether
        } else if self.is_block(s, "minecraft:end_portal") {
            PortalKind::End
        } else if self.is_block(s, "minecraft:end_gateway") {
            PortalKind::Gateway
        } else {
            return false;
        };
        let (w, h, _) = self.player_dims();
        let t = match kind {
            PortalKind::Nether => self.nether_destination(p, self.pos, w, h, true, true),
            PortalKind::End => self.end_destination(true),
            PortalKind::Gateway => self.gateway_destination(p, false),
        };
        match t {
            Some(t) => {
                let ticket = t.ticket_pos().map(|at| (t.dim.clone(), at));
                // The camera comes back to the player before they pass.
                self.set_camera(None);
                self.teleport_player(t);
                if let Some((d, at)) = ticket {
                    self.place_portal_ticket(&d, at);
                }
            }
            None => {
                let mut msg = rc_text::Component::translate("spectator.cannot_teleport", Vec::new());
                msg.style.color = Some(crate::commands::text::RED);
                let _ = self.send(rc_client::Event::ActionBar(Box::new(msg)));
            }
        }
        true
    }

    /// Entering the End exit portal without having seen the credits.
    fn show_end_credits(&mut self) {
        if !self.dims.won_game {
            self.dims.won_game = true;
            let _ = self.send(Event::GameEvent { kind: 4, param: 0.0 });
            self.dims.seen_credits = true;
        }
    }

    /// End of the credits (`client_command` 0 after the end screen): respawn, data kept. The game
    /// makes a new player entity there, as after a death: the other players drop the old one and
    /// are paired with the new one, and its own client, told to keep only the attribute
    /// modifiers, starts the entity's synced values from the defaults. What the new entity
    /// carries over (skin parts, main arm, score, shoulder parrots, effects, health) is told
    /// again; what it does not (air, freezing, fire, stingers, a fall) starts afresh.
    pub(crate) fn respawn_after_credits(&mut self) {
        self.dims.won_game = false;
        self.pdata.post_effects_dirty = true; // G3-F08: screen effects carried over, sent again
        self.renew_player_entity();
        self.start_new_player_entity();
        self.life.combat = crate::vitals::Combat::default();
        // Health and effects first, the inventory after: the worn equipment counts again from
        // the new entity's first tick.
        self.life.attrs.forget_worn_equipment();
        self.carry_health_and_effects_to_new_entity();
        let t = self.respawn_transition(false);
        // Respawn point in the End: its client keeps the world, it is told what it no longer sees.
        if t.dim == self.dim.name {
            self.player_leaves_the_world();
        }
        self.change_dimension_keeping(t, crate::dims::KEEP_ATTRIBUTE_MODIFIERS);
        // Always from the End to the surface, wherever the player reappears (quirk of the game);
        // its entry point into the Nether is not forgotten.
        self.s9_dimension(END, OVERWORLD);
        self.finish_the_tick_of_the_world_left();
        self.send_model_data();
        if self.mobs.shoulder.iter().any(Option::is_some) {
            crate::mobs::surface::parrot::send_shoulders(self);
        }
    }

    // --- End gateways. ---

    fn gateway_key(&self, p: P) -> (String, P) {
        (self.dim.name.clone(), p)
    }

    fn gateway_cooling(&self, p: P) -> bool {
        self.gateway_cooling_with(p, gateway_lookup_without_copy_enabled())
    }

    pub(crate) fn gateway_cooling_with(&self, p: P, without_copy: bool) -> bool {
        // Looked up twice per gateway and per tick: the borrowed key spares a copy of the name.
        let cooldown = if without_copy {
            self.dims.gateways.get(&GatewayKeyRef(&self.dim.name, p))
        } else {
            self.dims.gateways.get(&self.gateway_key(p))
        };
        cooldown.is_some_and(|&c| c > 0)
    }

    /// 40 ticks, block event 1 (the client's beam).
    fn gateway_trigger(&mut self, p: P) {
        let k = self.gateway_key(p);
        self.dims.gateways.insert(k, 40);
        let b = self.block_id_of("end_gateway");
        self.block_event(p, b, 1, 0);
    }

    /// Ticker of the gateway at `p` (block entity created or re-read, G5-F10).
    pub(crate) fn gateway_ticker_register(&mut self, p: P) {
        if matches!(self.bs.be_ticks.get(&p), Some((_, crate::blocks::level::BeTick::Gateway))) {
            return;
        }
        let id = self.add_ticker(p, crate::blocks::ticks::TickerFamily::Shared);
        self.bs.be_ticks.insert(p, (id, crate::blocks::level::BeTick::Gateway));
    }

    /// Gateway tick: age + 1 (kept in `Age`); out of cooldown, every 2400 ticks
    /// of age, the purple beam (cooldown of 40 ticks, block event 1). The chunk is only
    /// marked to be saved when the gateway finishes appearing (age 200) or changes
    /// cooldown state, as in the game (the current age goes out with any other save); the end
    /// of the cooldown is marked by the cooldown countdown (`gateways_tick`).
    pub(crate) fn gateway_be_tick(&mut self, p: P) {
        let Some(age) = self.be_get(p).map(|b| match b.get("Age") {
            Some(Nbt::Long(a)) => *a,
            Some(n) => n.as_i64().unwrap_or(0),
            None => 0,
        }) else {
            return;
        };
        let (spawning, cooling) = (age < 200, self.gateway_cooling(p));
        let age = age + 1;
        if !cooling && age % 2400 == 0 {
            self.gateway_trigger(p);
        }
        if let Some(be) = self.be_get_mut(p) {
            crate::nbtio::set(be, "Age", Nbt::Long(age));
        }
        if (spawning != (age < 200) || cooling != self.gateway_cooling(p))
            && let Some(Some(c)) = self.chunks.get_mut(&(p[0] >> 4, p[2] >> 4))
        {
            c.dirty = true;
        }
    }

    /// Cooldown countdown; the end of a cooldown marks the gateway's chunk to be
    /// saved (cooldown state change, which the game marks in the gateway's tick).
    pub(crate) fn gateways_tick(&mut self) {
        // G6-F12: the cooldown is counted down by the block entity tick, which does not run outside
        // the border nor outside tick range. The map is taken out for the walk, so that each
        // gateway is tested in place (no list of the frozen ones built every tick).
        let mut gateways = std::mem::take(&mut self.dims.gateways);
        gateways.retain(|(d, p), c| {
            let here = *d == self.dim.name;
            if here && !self.be_ticking(*p) {
                return true;
            }
            *c -= 1;
            if *c > 0 {
                return true;
            }
            if here && let Some(Some(ch)) = self.chunks.get_mut(&(p[0] >> 4, p[2] >> 4)) {
                ch.dirty = true;
            }
            false
        });
        self.dims.gateways = gateways;
    }

    /// Exit recorded in the gateway at `p`, and whether the arrival is exact. An exit outside the
    /// bounds of the world counts as unknown, as in the game.
    fn be_exit(&self, p: P) -> (Option<P>, bool) {
        let Some(be) = self.be_get(p) else { return (None, false) };
        let exit = be
            .get("exit_portal")
            .and_then(|v| crate::commands::cmds_basic::ints_tag(v, 3).ok())
            .map(|a| [a[0], a[1], a[2]])
            .filter(|e| {
                let horizontal = -30_000_000..30_000_000;
                horizontal.contains(&e[0]) && horizontal.contains(&e[2]) && (-20_000_000..20_000_000).contains(&e[1])
            });
        let exact = crate::nbtio::int(be, "ExactTeleport").is_some_and(|v| v != 0);
        (exit, exact)
    }

    fn be_set_exit(&mut self, p: P, exit: P, exact: bool) {
        if let Some(be) = self.be_get_mut(p) {
            crate::nbtio::set(be, "exit_portal", Nbt::IntArray(vec![exit[0], exit[1], exit[2]]));
            if exact {
                crate::nbtio::set(be, "ExactTeleport", Nbt::Byte(1));
            }
        }
        if let Some(Some(c)) = self.chunks.get_mut(&(p[0] >> 4, p[2] >> 4)) {
            c.dirty = true;
        }
    }

    fn full_block(&self, p: P) -> bool {
        self.view().full_collision(self.get(p))
    }

    /// The search for the highest block.
    fn tallest_block(&self, around: P, dist: i32, bedrock: bool) -> P {
        let bed = self.block_id_of("bedrock");
        let max_y = self.top_y() - 1;
        let mut tallest: Option<P> = None;
        for xd in -dist..=dist {
            for zd in -dist..=dist {
                if xd == 0 && zd == 0 && !bedrock {
                    continue;
                }
                let floor = tallest.map_or(self.dim.height.min_y, |t| t[1]);
                let mut y = max_y;
                while y > floor {
                    let p = [around[0] + xd, y, around[2] + zd];
                    let s = self.get(p);
                    if self.view().full_collision(s) && (bedrock || self.view().block(s) != bed) {
                        tallest = Some(p);
                        break;
                    }
                    y -= 1;
                }
            }
        }
        tallest.unwrap_or(around)
    }

    /// The chunk at the point (x, z) `at` of a gateway's exit search holds only air. When it is still
    /// to load, the next ones of the walk by `step` come along, `together` chunks in all.
    fn chunk_empty(&mut self, at: [f64; 2], step: [f64; 2], together: usize) -> bool {
        let chunk_at = |t: [f64; 2]| ((t[0] / 16.0).floor() as i32, (t[1] / 16.0).floor() as i32);
        let c = chunk_at(at);
        let mut list = vec![c];
        if !self.chunks.contains_key(&c) {
            let mut t = at;
            for _ in 1..together {
                t = [t[0] + step[0], t[1] + step[1]];
                // Two steps can fall in the same chunk.
                if !list.contains(&chunk_at(t)) {
                    list.push(chunk_at(t));
                }
            }
        }
        self.load_now(&list);
        match self.chunks.get(&c) {
            Some(Some(ch)) => ch.sections.iter().all(|s| s.is_empty()),
            _ => true,
        }
    }

    /// Walk from `t` by `step`, sixteen steps at most, to the first chunk that is empty
    /// (`until_empty`) or that is not.
    fn gateway_walk(&mut self, mut t: [f64; 2], step: [f64; 2], until_empty: bool, together: usize) -> [f64; 2] {
        for steps_left in (0..=16).rev() {
            if self.chunk_empty(t, step, together.min(steps_left + 1)) == until_empty || steps_left == 0 {
                break;
            }
            t = [t[0] + step[0], t[1] + step[1]];
        }
        t
    }

    /// The search or creation of a valid teleport position (gateway without known exit), the chunks
    /// of its line loaded `together` at a time.
    fn gateway_find_or_create(&mut self, entry: P, together: usize) -> P {
        let n = crate::mobs::mth::normalize([f64::from(entry[0]), 0.0, f64::from(entry[2])]);
        let dir = [n[0], n[2]];
        let t = [dir[0] * 1024.0, dir[1] * 1024.0];
        let t = self.gateway_walk(t, [dir[0] * -16.0, dir[1] * -16.0], true, together);
        let t = self.gateway_walk(t, [dir[0] * 16.0, dir[1] * 16.0], false, together);
        let c = ((t[0] / 16.0).floor() as i32, (t[1] / 16.0).floor() as i32);
        let spot = self.valid_spawn_in_chunk(c);
        let p = spot.unwrap_or_else(|| [(t[0] + 0.5).floor() as i32, 75, (t[1] + 0.5).floor() as i32]);
        // The game loads the chunk of every block it reads or places: the island and the search of
        // the highest block reach the neighbours of `c`.
        self.load_now(&Self::chunks_around(p, 16));
        if spot.is_none() {
            self.place_end_island(p);
        }
        self.tallest_block(p, 16, true)
    }

    /// Free End stone above, nearest to the origin.
    fn valid_spawn_in_chunk(&self, (cx, cz): (i32, i32)) -> Option<P> {
        let Some(Some(c)) = self.chunks.get(&(cx, cz)) else { return None };
        let top_section = c.sections.iter().rposition(|s| !s.is_empty())?;
        let max_y = self.dim.height.min_y + top_section as i32 * 16 + 16 - 1;
        let stone = self.block_id_of("end_stone");
        let mut best: Option<(P, f64)> = None;
        for p in ps::between_closed([cx * 16, 30, cz * 16], [cx * 16 + 15, max_y, cz * 16 + 15]) {
            if self.view().block(self.get(p)) != stone {
                continue;
            }
            if self.full_block([p[0], p[1] + 1, p[2]]) || self.full_block([p[0], p[1] + 2, p[2]]) {
                continue;
            }
            let d = (0..3).map(|i| (f64::from(p[i]) + 0.5).powi(2)).sum::<f64>();
            if best.is_none_or(|b| d < b.1) {
                best = Some((p, d));
            }
        }
        best.map(|b| b.0)
    }

    /// End island, random draw created from the position packed into a 64-bit integer.
    fn place_end_island(&mut self, o: P) {
        let packed =
            ((i64::from(o[0]) & 0x3FF_FFFF) << 38) | ((i64::from(o[2]) & 0x3FF_FFFF) << 12) | (i64::from(o[1]) & 0xFFF);
        let mut rng = crate::mobs::jrand::JRand::new(packed);
        let stone = self.view().default_state(self.block_id_of("end_stone"));
        let mut size = rng.next_int_bound(3) as f32 + 4.0;
        let mut y = 0;
        while size > 0.5 {
            let (lo, hi) = ((-size).floor() as i32, size.ceil() as i32);
            for x in lo..=hi {
                for z in lo..=hi {
                    if ((x * x + z * z) as f32) <= (size + 1.0) * (size + 1.0) {
                        self.set_block([o[0] + x, o[1] + y, o[2] + z], stone, flag::ALL);
                    }
                }
            }
            size -= rng.next_int_bound(2) as f32 + 0.5;
            y -= 1;
        }
    }

    /// Gateway at `o`, known exit `exit` (not exact).
    fn place_gateway(&mut self, o: P, exit: P) {
        let gw = self.view().default_state(self.block_id_of("end_gateway"));
        let bedrock = self.view().default_state(self.block_id_of("bedrock"));
        let air = self.air();
        for p in ps::between_closed([o[0] - 1, o[1] - 2, o[2] - 1], [o[0] + 1, o[1] + 2, o[2] + 1]) {
            let (sx, sy, sz) = (p[0] == o[0], p[1] == o[1], p[2] == o[2]);
            let end = (p[1] - o[1]).abs() == 2;
            let s = if sx && sy && sz {
                gw
            } else if sy {
                air
            } else if (end && sx && sz) || ((sx || sz) && !end) {
                bedrock
            } else {
                air
            };
            self.set_block(p, s, flag::ALL);
            if s == gw {
                self.be_set_exit(p, exit, false);
            }
        }
    }

    /// Destination through a gateway.
    pub(crate) fn gateway_destination(&mut self, entry: P, pearl: bool) -> Option<Transition> {
        self.gateway_destination_with(entry, pearl, gateway_chunks_together())
    }

    /// `gateway_destination`, the chunks of an exit search loaded `together` at a time.
    pub(crate) fn gateway_destination_with(&mut self, entry: P, pearl: bool, together: usize) -> Option<Transition> {
        let (mut exit, exact) = self.be_exit(entry);
        if exit.is_none() && self.dim.name == END {
            let mut p = self.gateway_find_or_create(entry, together);
            p[1] += 10;
            self.load_now(&Self::chunks_around(p, 2));
            self.place_gateway(p, entry);
            self.be_set_exit(entry, p, exact);
            exit = Some(p);
        }
        let exit = exit?;
        let p = if exact {
            exit
        } else {
            // An exit known from another session is not in memory: read as air, it would leave the
            // traveller on the roof of its gateway instead of the ground around.
            self.load_now(&Self::chunks_around(exit, 5));
            let t = self.tallest_block([exit[0], exit[1] + 2, exit[2]], 5, false);
            [t[0], t[1] + 1, t[2]]
        };
        Some(Transition {
            dim: self.dim.name.clone(),
            pos: [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5],
            yaw: 0.0,
            pitch: 0.0,
            relative: if pearl { 0 } else { rel::DELTA | rel::ROTATION },
            sound: false,
            ticket: Some(TicketSpot::AtArrival),
            missing_respawn: false,
        })
    }

    // --- End portal frame. ---

    /// Eye of Ender, held in hand slot `slot`, on a frame; true if the eye is placed.
    pub(crate) fn use_ender_eye(&mut self, slot: usize, clicked: P) -> bool {
        let s = self.get(clicked);
        if !self.is_block(s, "end_portal_frame") || self.view().get_bool(s, PropKey::Eye) {
            return false;
        }
        let ns = self.view().set_bool(s, PropKey::Eye, true);
        // The eye adds a box 8/16 on a side, from 13/16 to 1: entities that touch it are lifted.
        self.push_entities_up_box(clicked, [0.25, 13.0 / 16.0, 0.25], [0.75, 1.0, 0.75]);
        self.set_block(clicked, ns, flag::CLIENTS);
        let frame_block = self.view().block(ns);
        self.update_neighbour_for_output_signal(clicked, frame_block);
        if self.game_mode != 1
            && let Some(st) = &mut self.slots[slot]
        {
            st.count -= 1;
            if st.count <= 0 {
                self.slots[slot] = None;
            }
        }
        self.broadcast_menus();
        self.level_event(1503, clicked, 0);
        let frame = self.block_id_of("end_portal_frame");
        let found = {
            let eye = |p: P| {
                let st = self.get(p);
                (self.view().block(st) == frame && self.view().get_bool(st, PropKey::Eye)).then(|| self.view().facing(st))
            };
            ps::find_end_frame(clicked, &eye)
        };
        if let Some(ftl) = found {
            let base = [ftl[0] - 3, ftl[1], ftl[2] - 3];
            let portal = self.view().default_state(self.block_id_of("end_portal"));
            for x in 0..3 {
                for z in 0..3 {
                    let p = [base[0] + x, base[1], base[2] + z];
                    self.destroy_block(p, true, 512);
                    self.set_block(p, portal, flag::CLIENTS);
                }
            }
            self.global_level_event(1038, [base[0] + 1, base[1], base[2] + 1], 0);
        }
        true
    }

    // --- Entities. ---

    /// Portals touched by an entity `w`×`h` going from `from` to `to` during this tick
    /// (the check of blocks passed through): cells of the crossed-block walk, in a straight line
    /// (`straight`: projectile that takes its position) or axis by axis (movement with collisions);
    /// the shape of the End portal must be touched by the sliding box. Each portal once, in walk
    /// order. With no portal block in the box that encloses the path (common case), nothing is
    /// walked.
    pub(crate) fn portals_touched_swept(
        &self,
        from: [f64; 3],
        to: [f64; 3],
        w: f64,
        h: f64,
        straight: bool,
    ) -> Vec<Touch> {
        // Ids kept by the table (no lookup by name on every call).
        let blocks = self.portal_blocks_from_table();
        let at = ent_box(to, w, h);
        let start = ent_box(from, w, h);
        let lo = floor3(std::array::from_fn(|i| at.min[i].min(start.min[i])));
        let hi = floor3(std::array::from_fn(|i| at.max[i].max(start.max[i])));
        if !self.portal_in_sections(lo, hi, blocks.all()) {
            return Vec::new();
        }
        let mut cells = Vec::new();
        crate::contact::path_cells(from, to, w / 2.0, h, straight, &mut cells);
        let mut out: Vec<Touch> = Vec::new();
        for (p, a, b) in cells {
            let Some(kind) = blocks.kind_of(self.state_block(self.get(p))) else { continue };
            if kind == PortalKind::End && !crate::contact::touches(&end_portal_shape(p), a, b, w / 2.0, h, straight) {
                continue;
            }
            if !out.iter().any(|t| t.pos == p) {
                out.push(Touch { kind, pos: p });
            }
        }
        out
    }

    /// Can one of the sections covering cells `lo..=hi` contain a portal block?
    /// Read from the section's palette (single value or list of states), without reading its blocks;
    /// section without palette (direct identifiers): maybe. Absent chunk or section: no.
    fn portal_in_sections(&self, lo: P, hi: P, blocks: [u16; 3]) -> bool {
        let is_portal = |s: u32| blocks.contains(&self.state_block(s));
        let min_y = self.dim.height.min_y;
        let (sy0, sy1) = ((lo[1] - min_y).max(0) >> 4, (hi[1] - min_y) >> 4);
        for cx in lo[0] >> 4..=hi[0] >> 4 {
            for cz in lo[2] >> 4..=hi[2] >> 4 {
                let Some(Some(c)) = self.chunks.get(&(cx, cz)) else { continue };
                for sy in sy0..=sy1 {
                    let Some(sec) = usize::try_from(sy).ok().and_then(|i| c.sections.get(i)) else { continue };
                    if sec.blocks.may_contain(is_portal) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// The "in a portal" mark for each portal touched (gateway: outside cooldown, which it
    /// triggers).
    pub(crate) fn entity_portal_mark(&mut self, id: i32, touched: &[Touch], cooldown: i32) {
        if touched.is_empty() {
            return;
        }
        let mut ep = self.dims.ents.get(&id).copied().unwrap_or_default();
        for t in touched {
            match t.kind {
                PortalKind::Gateway => {
                    if !self.gateway_cooling(t.pos) {
                        ep.set_inside(t.kind, t.pos, cooldown);
                        self.gateway_trigger(t.pos);
                    }
                }
                k => ep.set_inside(k, t.pos, cooldown),
            }
        }
        self.dims.ents.insert(id, ep);
    }

    /// Vehicle `id`, a box of `size`, crosses cell `p` on the segment from `from` to `to` of its way: a
    /// portal there takes it, however far it ends, unless it rides something.
    pub(crate) fn vehicle_portal_mark(&mut self, id: i32, p: P, from: [f64; 3], to: [f64; 3], size: (f64, f64)) {
        let Some(kind) = self.portal_blocks_from_table().kind_of(self.state_block(self.get(p))) else { return };
        if self.rides.carried(id) {
            return;
        }
        let (start, travel) = (ent_box(from, size.0, size.1), std::array::from_fn(|i| to[i] - from[i]));
        if kind != PortalKind::End || crate::mobs::nether::ghast::collided_along(&start, travel, &[end_portal_shape(p)]) {
            self.entity_portal_mark(id, &[Touch { kind, pos: p }], CART_COOLDOWN);
        }
    }

    /// The portal handling of an entity other than the player (delay 0): return delay counted down,
    /// process advanced; returns the passage due (return delay reset to `cooldown`: 300, vehicle 10).
    pub(crate) fn entity_portal_process(&mut self, id: i32, cooldown: i32) -> Option<Proc> {
        let mut ep = *self.dims.ents.get(&id)?;
        if ep.cooldown > 0 {
            ep.cooldown -= 1;
        }
        let mut go = None;
        if let Some(mut pr) = ep.proc {
            if pr.process(true, 0) {
                ep.cooldown = cooldown;
                go = Some(pr);
                ep.proc = Some(pr);
            } else {
                ep.proc = if pr.expired() { None } else { Some(pr) };
            }
        }
        if ep.cooldown == 0 && ep.proc.is_none() {
            self.dims.ents.remove(&id);
        } else {
            self.dims.ents.insert(id, ep);
        }
        go
    }

    /// Return delay of entity `id`, which rides: counted down, no passage in progress.
    pub(crate) fn portal_delay_runs_out(&mut self, id: i32) {
        if let Some(ep) = self.dims.ents.get_mut(&id) {
            ep.proc = None;
            ep.cooldown -= 1;
            if ep.cooldown <= 0 {
                self.dims.ents.remove(&id);
            }
        }
    }

    /// Return delay of `id`, neither a mob nor a vehicle nor a projectile: a player in front of its
    /// riders gives it its own.
    fn return_delay(&self, id: i32) -> i32 {
        let player_first = self.rides.riders(id).first().is_some_and(|p| p.is_player());
        if player_first { PLAYER_COOLDOWN } else { ENTITY_COOLDOWN }
    }

    /// What rides `id` (UUID `uuid`, standing at `at`), neither a mob, a minecart nor a boat and
    /// leaving for another world by `t`: out of this one as compounds, and the players to take there.
    pub(crate) fn riders_leave(
        &mut self,
        id: i32,
        uuid: u128,
        at: Stance,
        t: &Transition,
    ) -> (Vec<Nbt>, Vec<PlayerAboard>) {
        let mut aboard = Aboard { packed: Some(uuid), ..Default::default() };
        let riders = self.rides.riders(id).to_vec();
        self.riders_pass(id, &riders, at, t, true, &mut aboard);
        (self.riders_packed(id), aboard.players)
    }

    /// What rides `id`, neither a mob, a minecart nor a boat, moved within this world by `t` from
    /// `at`: its riders are, and its players follow, told of its new state `seen`.
    pub(crate) fn riders_pass_here(&mut self, id: i32, at: Stance, t: &Transition, seen: TeleportEntity) {
        let riders = self.rides.riders(id).to_vec();
        if riders.is_empty() {
            return self.place_transition_ticket(t);
        }
        let mut aboard = Aboard::default();
        self.riders_pass(id, &riders, at, t, false, &mut aboard);
        self.vehicle_passed_here(t, aboard.players, seen, None);
    }

    /// The players whose vehicle went to another world during its own tick follow it.
    pub(crate) fn players_follow(&mut self) {
        if !self.dims.following.is_empty() {
            let players = std::mem::take(&mut self.dims.following);
            self.players_pass(players);
        }
    }

    /// Crystals in a portal: they go through at once, like an item, with everything they carry.
    /// Frozen (`tick freeze`), only one that carries a player passes.
    pub(crate) fn crystals_portal_tick(&mut self) {
        let runs = self.cmd.ticking.runs();
        let (w, h) = (2.0, 2.0);
        let mut i = 0;
        while let Some(c) = self.mobs.end.crystals.get(i) {
            let (id, pos) = (c.id, c.pos);
            i += 1;
            let removed = c.removed;
            let frozen = !runs && !self.passengers_carry_player(self.rides.riders(id), id);
            if removed || frozen || !self.entity_ticks_at(pos) || self.no_portal_for(id) {
                continue;
            }
            let touched = self.portals_touched(&ent_box(pos, w, h));
            if touched.is_empty() && !self.dims.ents.contains_key(&id) {
                continue;
            }
            let Some(process) = self.entity_portal_step(id, &touched, self.return_delay(id)) else { continue };
            let Some(t) = self.entity_destination(process, pos, w, h, false, false) else { continue };
            if !self.vehicle_may_pass(self.rides.riders(id), &t.dim) {
                continue;
            }
            i -= 1;
            let mut c = self.mobs.end.crystals.remove(i);
            let at = Stance { pos, yaw: c.yaw, pitch: 0.0 };
            self.tell_gone(&[(id, std::mem::take(&mut c.observers))]);
            c.pos = t.pos;
            (c.vel, c.yaw, _) = transition_motion(&t, c.vel, c.yaw, 0.0);
            c.track = Default::default();
            if t.dim == self.dim.name {
                let seen = told_at(id, c.pos, c.vel, [c.yaw, 0.0], c.on_ground);
                self.mobs.end.crystals.insert(i, c);
                self.riders_pass_here(id, at, &t, seen);
                self.seat_riders_of(id);
                i += 1;
            } else {
                let dim = t.dim.clone();
                c.rank = crate::walk::next_rank();
                let (riders, players) = self.riders_leave(id, c.uuid, at, &t);
                self.in_world(&dim, move |s| {
                    s.mobs.end.crystals.push(c);
                    s.riders_arrive(id, &riders, t.pos);
                });
                self.place_transition_ticket(&t);
                if self.players_pass(players) {
                    return;
                }
            }
        }
    }

    /// Minecarts and boats in a portal (return delay 10 like any vehicle): the vehicle passes with
    /// everything it carries, mobs and players, who stay seated. Frozen (`tick freeze`), only one
    /// that carries a player passes.
    pub(crate) fn carts_portal_tick(&mut self) {
        let runs = self.cmd.ticking.runs();
        let mut i = 0;
        while i < self.carts.list.len() {
            let Some((id, at, (width, height))) = self.carts.list[i]
                .as_ref()
                .filter(|c| !c.removed && (runs || self.passengers_carry_player(&c.passengers, c.id)))
                .map(|c| (c.id, Stance { pos: c.pos, yaw: c.yaw, pitch: c.pitch }, c.kind.size()))
            else {
                i += 1;
                continue;
            };
            // One seated on something passes with it alone; its return delay runs out all the same.
            let carried = self.rides.carried(id);
            // Part of the minecart's tick: frozen outside the "ticking entities" chunks.
            if !self.entity_ticks_at(at.pos) {
                i += 1;
                continue;
            }
            let touched =
                if carried { Vec::new() } else { self.portals_touched(&ent_box(at.pos, width, height)) };
            if touched.is_empty() && !self.dims.ents.contains_key(&id) {
                i += 1;
                continue;
            }
            let Some(pr) = self.entity_portal_step(id, &touched, CART_COOLDOWN).filter(|_| !carried) else {
                i += 1;
                continue;
            };
            let Some(t) = self.entity_destination(pr, at.pos, width, height, false, true) else {
                i += 1;
                continue;
            };
            let may_pass = self.carts.list[i].as_ref().is_some_and(|c| self.vehicle_may_pass(&c.passengers, &t.dim));
            let Some(mut c) = self.carts.list[i].take_if(|_| may_pass) else {
                i += 1;
                continue;
            };
            let leaves = t.dim != self.dim.name;
            let mut aboard = Aboard::default();
            let riders = c.passengers.clone();
            self.riders_pass(id, &riders, at, &t, leaves, &mut aboard);
            if leaves {
                self.pack_riders(&mut c.passengers, &mut c.foreign);
                self.tell_gone(&[(id, std::mem::take(&mut c.track.observers))]);
                self.boat_leash_leave_world(&mut c);
            }
            (c.vel, c.yaw, c.pitch) = transition_motion(&t, c.vel, c.yaw, c.pitch);
            (c.pos, c.old_pos, c.yaw_o) = (t.pos, t.pos, c.yaw);
            c.improved = Default::default();
            for p in aboard.players.iter_mut().filter(|p| p.vehicle == id) {
                p.vehicle_at = t.pos;
                if leaves {
                    p.to.pos = Server::cart_seat(&c, Passenger::Player(p.id), None);
                }
            }
            if leaves {
                self.carts.list.remove(i);
                let Aboard { mobs, players, ghasts, .. } = aboard;
                if !mobs.is_empty() {
                    self.mobs.drop_empty_slots();
                }
                self.in_world(&t.dim, move |s| {
                    mobs.into_iter().for_each(|m| s.mobs.push(m));
                    s.cart_push(c);
                    s.riders_unpacked(id);
                });
                self.place_transition_ticket(&t);
                let followed = self.players_pass(players);
                self.ghasts_boarded_again(&t.dim, ghasts);
                if followed {
                    return;
                }
                continue;
            }
            let seen = TeleportEntity {
                id,
                pos: c.pos,
                velocity: c.vel,
                yaw: c.yaw,
                pitch: c.pitch,
                relative: 0,
                on_ground: c.on_ground,
            };
            let pilot = riders.first().filter(|_| crate::boat::riding::player_pilots(&c)).map(|p| p.id());
            self.carts.list[i] = Some(c);
            self.seat_riders_of(id);
            self.vehicle_passed_here(&t, aboard.players, seen, pilot);
            i += 1;
        }
    }

    /// From the End to the surface, a vehicle does not pass while a player riding it (it, not one
    /// of its riders) has not seen the end credits.
    pub(crate) fn vehicle_may_pass(&self, riders: &[Passenger], to: &str) -> bool {
        let seen_credits = |id: i32| {
            if id == self.player_id {
                self.dims.seen_credits
            } else {
                self.other_player(id).is_none_or(|c| c.seen_credits)
            }
        };
        self.dim.name != END
            || to != OVERWORLD
            || riders.iter().all(|p| !matches!(*p, Passenger::Player(id) if !seen_credits(id)))
    }

    /// The riders of vehicle `vehicle`, which stands at `at` and passes by `t`, pass before it, their
    /// own riders with them: each keeps its offset to it. To another world (`leaves`) they get off it
    /// first, the last one first, telling the world they leave; the mobs are then taken out of that
    /// world (their slots stay empty) into `aboard`, and no event tells that they are seated again.
    /// In the same world they stay seated and the others are moved in place. The players only are
    /// listed in `aboard`: they follow once the vehicle has arrived. So are those on a rider that
    /// leaves as a compound (`Aboard::packed`), which takes everything else it carries.
    fn riders_pass(
        &mut self,
        vehicle: i32,
        riders: &[Passenger],
        at: Stance,
        t: &Transition,
        leaves: bool,
        aboard: &mut Aboard,
    ) {
        const DISMOUNT: &str = "minecraft:entity_dismount";
        for rider in riders.iter().rev().filter(|_| leaves) {
            match *rider {
                Passenger::Mob(id) => self.game_event_at(DISMOUNT, at.pos, Some(Ent::Mob(id))),
                Passenger::Player(id) => {
                    let _ = self.on_player_by_id(id, |s| s.game_event_at(DISMOUNT, at.pos, Some(Ent::Player)));
                }
                Passenger::Other(_) => self.game_event_src(DISMOUNT, at.pos, Some(Src::Other), None),
            }
        }
        for rider in riders {
            match *rider {
                Passenger::Mob(id) if aboard.packed.is_some() => {
                    let Some(m) = self.mob_ref(id) else { continue };
                    let (uuid, from, its_riders) = (m.uuid, Stance::of(m), m.mount.passengers.clone());
                    let to = rider_passage(t, at, from);
                    let above = aboard.packed.replace(uuid);
                    self.riders_pass(id, &its_riders, from, &to, leaves, aboard);
                    aboard.packed = above;
                    // Its compound, written next, holds where it faces over there.
                    if let Some(m) = self.mobs.get_mut(id) {
                        let (_, yaw, pitch) = transition_motion(&to, m.vel, m.yaw, m.pitch);
                        (m.yaw, m.head_yaw, m.pitch) = (yaw, yaw, pitch);
                    }
                }
                Passenger::Mob(id) => {
                    let Some(slot) = self.mob_index(id) else { continue };
                    let Some(m) = self.mobs.list.take(slot) else { continue };
                    let to = rider_passage(t, at, Stance::of(&m));
                    let m = self.mob_passes(m, &to, leaves, aboard);
                    if leaves {
                        aboard.mobs.push(m);
                    } else {
                        self.mobs.list.put(slot, m);
                    }
                }
                Passenger::Player(id) => {
                    let from = if id == self.player_id {
                        Stance { pos: self.pos, yaw: self.yaw, pitch: self.pitch }
                    } else {
                        let Some(c) = self.other_player(id) else { continue };
                        Stance { pos: c.pos, yaw: c.yaw, pitch: c.pitch }
                    };
                    let to = rider_passage(t, at, from);
                    aboard.players.push(PlayerAboard { id, vehicle, vehicle_at: t.pos, to, again: aboard.packed });
                }
                // Packed with its vehicle to another world, and all it carries with it.
                Passenger::Other(id) => {
                    let Some(pos) = self.other_pos(id) else { continue };
                    let e = self.command_entity(id);
                    let [yaw, pitch] = self.ent_rot(e);
                    let from = Stance { pos, yaw, pitch };
                    let to = rider_passage(t, at, from);
                    let above = aboard.packed;
                    if leaves {
                        aboard.packed = Some(self.ent_uuid(e));
                    }
                    let its_riders = self.riders_of(id).to_vec();
                    self.riders_pass(id, &its_riders, from, &to, leaves, aboard);
                    aboard.packed = above;
                    if leaves {
                        let (_, yaw, pitch) = transition_motion(&to, [0.0; 3], yaw, pitch);
                        self.turn_other(id, [yaw, pitch]);
                    } else {
                        // Within a world (gateway) nothing turns.
                        self.put_other_at(id, to.pos);
                        self.tnt_went_through(id);
                    }
                }
            }
        }
    }

    /// Mob `m`, out of its slot, passes by `t` after its riders; it forgets the world it leaves.
    fn mob_passes(&mut self, mut m: Box<Mob>, t: &Transition, leaves: bool, aboard: &mut Aboard) -> Box<Mob> {
        // Whoever teleports stops trading: the flag would follow a trader into a world where nothing
        // clears it, and it would refuse every trade there.
        self.npc_stop_trading(&mut m);
        let riders = m.mount.passengers.clone();
        if leaves && m.kind == crate::mobs::species::Kind::HappyGhast && !riders.is_empty() {
            // It feels its riders get off here, all of them, and get on again where it arrives.
            m.mount.passengers.clear();
            happy_ghast::on_passenger_removed(self, &mut m);
            m.mount.passengers.clone_from(&riders);
            // Those made real again on it over there are felt then.
            if riders.iter().any(|r| !matches!(r, Passenger::Other(_))) {
                aboard.ghasts.push(m.id);
            }
        }
        self.riders_pass(m.id, &riders, Stance::of(&m), t, leaves, aboard);
        if leaves {
            self.pack_riders(&mut m.mount.passengers, &mut m.mount.foreign_passengers);
            self.unpair(&mut m);
            self.leash_leave_world(&mut m);
        }
        m.place(t.pos);
        m.old = m.pos();
        m.inside.clear();
        let (vel, yaw, pitch) = transition_motion(t, m.vel, m.yaw, m.pitch);
        if t.relative & rel::Y_ROT != 0 {
            m.body_yaw += t.yaw;
        }
        (m.vel, m.yaw, m.head_yaw, m.pitch) = (vel, yaw, yaw, pitch);
        for p in aboard.players.iter_mut().filter(|p| p.vehicle == m.id) {
            p.vehicle_at = t.pos;
            if leaves {
                let rank = riders.iter().position(|r| r.id() == p.id).unwrap_or(0);
                p.to.pos = self.seat_of(&m, rank, None);
            }
        }
        if leaves {
            m.made_again();
            // They get on it anew over there; those packed with it do when they are made real again.
            for rider in aboard.mobs.iter_mut().filter(|r| r.mount.vehicle == Some(m.id)) {
                crate::mobs::mounts::riding::mob_faces_like_mount(rider, &m);
            }
        }
        m
    }

    /// The happy ghasts `ids`, arrived in world `dim` with their riders, feel them get on: heard by
    /// those riders too, who are there by now.
    fn ghasts_boarded_again(&mut self, dim: &str, ids: Vec<i32>) {
        for id in ids {
            self.in_world(dim, |s| s.ghast_feels(id, |s, m| happy_ghast::on_passenger_added(s, m, true)));
        }
    }

    /// The players aboard a vehicle that has passed follow it, each in its own state, the installed
    /// one last. True when its passage took the server to another world.
    fn players_pass(&mut self, players: Vec<PlayerAboard>) -> bool {
        let me = self.player_id;
        let from = self.dim.name.clone();
        let (mine, others): (Vec<_>, Vec<_>) = players.into_iter().partition(|p| p.id == me);
        for p in others {
            let _ = self.on_player_by_id(p.id, |s| s.player_passes_aboard(p));
            // The host, moved while a guest ticks its world, took the server along.
            self.go_back_to_world(&from);
        }
        for p in mine {
            self.player_passes_aboard(p);
        }
        self.dim.name != from
    }

    /// The installed player, aboard a vehicle that has passed, follows it as `p` says and stays
    /// seated, or gets on it anew if it was made again.
    fn player_passes_aboard(&mut self, p: PlayerAboard) {
        // Set aside: a player who teleports gets off its vehicle.
        let cart = self.pcart.vehicle.take();
        let mount = self.mobs.mounts.riding.vehicle.take();
        let seat = self.deco.seat.take();
        if let Some(uuid) = p.again {
            self.change_dimension_then(p.to, |s| s.player_boards_again(uuid));
            return;
        }
        self.teleport_player(p.to);
        self.pcart.vehicle = cart;
        self.mobs.mounts.riding.vehicle = mount;
        self.deco.seat = seat;
        self.mobs.mounts.riding.start_from(p.vehicle_at);
    }

    /// End of the passage of a vehicle within one world (gateway), back in its list: its players
    /// follow, and their clients, which would not move the vehicle they ride by themselves, are
    /// told where it is: `pilot`, whose client is the authority, by the passage itself, the others
    /// by its new state `seen`. Everyone else learns it from the ordinary tracking.
    fn vehicle_passed_here(
        &mut self,
        t: &Transition,
        players: Vec<PlayerAboard>,
        seen: TeleportEntity,
        pilot: Option<i32>,
    ) {
        let riders: Vec<i32> = players.iter().map(|p| p.id).collect();
        self.players_pass(players);
        for id in riders {
            let told = if pilot == Some(id) {
                TeleportEntity {
                    pos: t.pos,
                    velocity: [0.0; 3],
                    yaw: t.yaw,
                    pitch: t.pitch,
                    relative: t.relative,
                    ..seen.clone()
                }
            } else {
                seen.clone()
            };
            let _ = self.on_player_by_id(id, |s| s.send_to_current(Event::Entity(EntityEvent::Teleport(told))));
        }
        self.place_transition_ticket(t);
    }

    /// Marks then handles in the same tick (items, mobs, falling block).
    fn entity_portal_step(&mut self, id: i32, touched: &[Touch], cooldown: i32) -> Option<Proc> {
        self.entity_portal_mark(id, touched, cooldown);
        self.entity_portal_process(id, cooldown)
    }

    /// The entity's process was marked during this tick.
    pub(crate) fn entity_inside_portal_now(&self, id: i32) -> bool {
        self.dims.ents.get(&id).and_then(|e| e.proc).is_some_and(|p| p.inside)
    }

    /// Return delay of an entity in progress.
    pub(crate) fn entity_portal_cooling(&self, id: i32) -> bool {
        self.dims.ents.get(&id).is_some_and(|e| e.cooldown > 0)
    }

    /// Destination of an entity; `pearl`: Ender pearl (gateway without velocity kept); `centered`:
    /// see `nether_destination`.
    pub(crate) fn entity_destination(
        &mut self,
        pr: Proc,
        pos: [f64; 3],
        w: f64,
        h: f64,
        pearl: bool,
        centered: bool,
    ) -> Option<Transition> {
        let t = match pr.kind {
            PortalKind::Nether => self.nether_destination(pr.entry, pos, w, h, false, centered),
            PortalKind::End => self.end_destination(false),
            PortalKind::Gateway => self.gateway_destination(pr.entry, pearl),
        }?;
        if t.dim == NETHER
            && self.dim.name != NETHER
            && !self.rule("minecraft:allow_entering_nether_using_portals", true)
        {
            return None;
        }
        Some(t)
    }

    /// Ground items in a portal (after their tick): passage, new dimension. Part of the item's
    /// tick: an item that did not tick this tick (outside the "ticking entities" chunks, born
    /// during the walk) neither counts its portal time nor passes. It takes along all it carries.
    pub(crate) fn drops_portal_tick(&mut self) {
        let mut i = 0;
        while i < self.life.drops.len() {
            if !self.life.drops[i].ticked || self.no_portal_for(self.life.drops[i].id) {
                i += 1;
                continue;
            }
            let (id, pos) = (self.life.drops[i].id, self.life.drops[i].pos);
            let touched = self.portals_touched(&ent_box(pos, 0.25, 0.25));
            if touched.is_empty() && !self.dims.ents.contains_key(&id) {
                i += 1;
                continue;
            }
            let Some(pr) = self.entity_portal_step(id, &touched, self.return_delay(id)) else {
                i += 1;
                continue;
            };
            let passage = self.entity_destination(pr, pos, 0.25, 0.25, false, false);
            let Some(t) = passage.filter(|t| self.vehicle_may_pass(self.rides.riders(id), &t.dim)) else {
                i += 1;
                continue;
            };
            let mut d = self.life.drops.remove(i);
            let at = Stance { pos, yaw: d.yaw, pitch: 0.0 };
            let _ = self.send(Event::Entity(EntityEvent::Remove(vec![d.id])));
            d.pos = t.pos;
            // Item yaw (drawn at random at its creation): the velocity rotates by the difference.
            (d.vel, d.yaw, _) = transition_motion(&t, d.vel, d.yaw, 0.0);
            d.retrack();
            if t.dim == self.dim.name {
                self.reannounce_item(&d);
                let seen = told_at(id, d.pos, d.vel, [d.yaw, 0.0], d.on_ground);
                self.life.drops.insert(i, d);
                self.riders_pass_here(id, at, &t, seen);
                self.seat_riders_of(id);
                i += 1;
            } else {
                let dim = t.dim.clone();
                d.rank = crate::walk::next_rank();
                let (riders, players) = self.riders_leave(id, d.uuid, at, &t);
                self.in_world(&dim, move |s| {
                    s.life.drops.push(d);
                    s.riders_arrive(id, &riders, t.pos);
                });
                self.place_transition_ticket(&t);
                if self.players_pass(players) {
                    return;
                }
            }
        }
    }

    /// Mobs in a portal: passage (same rules as items), with everything they carry, mobs and
    /// players, who stay seated. A mount ridden first by a player returns as soon as that player
    /// could (10 ticks). Frozen (`tick freeze`), only a mob that carries a player passes.
    pub(crate) fn mobs_portal_tick(&mut self) {
        let runs = self.cmd.ticking.runs();
        let mut i = 0;
        while i < self.mobs.list.len() {
            let Some(m) =
                self.mobs.list.get(i).filter(|m| !m.removed && !m.dead && (runs || self.carries_player(m)))
            else {
                i += 1;
                continue;
            };
            // A rider passes only with what it rides, never alone. The portal-use test false:
            // wither, dragon, creaking tied to its heart, sleeping villager. Neither is ever
            // marked in a portal, but a return delay runs out all the same.
            let marked = m.mount.vehicle.is_none() && self.mob_can_use_portal(m);
            let (id, pos) = (m.id, m.pos());
            if !marked && !self.dims.ents.contains_key(&id) {
                i += 1;
                continue;
            }
            let ridden_by_player = m.mount.passengers.first().is_some_and(|p| p.is_player());
            let cooldown = if ridden_by_player { PLAYER_COOLDOWN } else { ENTITY_COOLDOWN };
            // Real box (babies, cube sizes, postures).
            let (w, h) = (f64::from(m.width()), f64::from(m.height()));
            // Part of the mob's tick: frozen outside the "ticking entities" chunks.
            if !self.entity_ticks_at(pos) {
                i += 1;
                continue;
            }
            let touched = if marked { self.portals_touched(&ent_box(pos, w, h)) } else { Vec::new() };
            if touched.is_empty() && !self.dims.ents.contains_key(&id) {
                i += 1;
                continue;
            }
            let Some(pr) = self.entity_portal_step(id, &touched, cooldown).filter(|_| marked) else {
                i += 1;
                continue;
            };
            let Some(t) = self.entity_destination(pr, pos, w, h, false, true) else {
                i += 1;
                continue;
            };
            if !self.mobs.list.get(i).is_some_and(|m| self.vehicle_may_pass(&m.mount.passengers, &t.dim)) {
                i += 1;
                continue;
            }
            let Some(m) = self.mobs.list.take(i) else { continue };
            let leaves = t.dim != self.dim.name;
            let mut aboard = Aboard::default();
            let m = self.mob_passes(m, &t, leaves, &mut aboard);
            if leaves {
                // Its slot and those of its riders go; the walk goes on after them.
                i -= self.mobs.list.slots()[..i].iter().filter(|s| s.is_none()).count();
                self.mobs.drop_empty_slots();
                let Aboard { mobs, players, ghasts, .. } = aboard;
                self.in_world(&t.dim, move |s| {
                    mobs.into_iter().chain([m]).for_each(|m| s.mobs.push(m));
                    s.riders_unpacked(id);
                });
                self.place_transition_ticket(&t);
                let followed = self.players_pass(players);
                self.ghasts_boarded_again(&t.dim, ghasts);
                if followed {
                    return;
                }
                continue;
            }
            let seen = TeleportEntity {
                id,
                pos: m.pos(),
                velocity: m.vel,
                yaw: m.yaw,
                pitch: m.pitch,
                relative: 0,
                on_ground: m.on_ground,
            };
            let pilot = m.mount.passengers.first().filter(|_| Server::player_controls(&m)).map(|p| p.id());
            self.mobs.list.put(i, m);
            self.seat_riders_of(id);
            self.vehicle_passed_here(&t, aboard.players, seen, pilot);
            i += 1;
        }
    }

    /// Falling block (after its movement, portal handling): `None` if it did not change
    /// dimension, otherwise `Some(duplicate)`: to or from the End, the old one keeps its last
    /// tick (duplication of game 26.3).
    pub(crate) fn falling_portal(&mut self, e: &mut crate::blocks::entities::SimEntity) -> Option<bool> {
        self.sim_entity_portal_mark(e);
        if !self.dims.ents.contains_key(&e.id) || self.no_portal_for(e.id) {
            return None;
        }
        let pr = self.entity_portal_process(e.id, self.return_delay(e.id))?;
        self.sim_entity_portal_go(e, pr)
    }

    /// Primed TNT, at the start of the tick (before movement): true if it
    /// went to another dimension (the old one finishes its tick then disappears).
    pub(crate) fn tnt_portal(&mut self, e: &mut crate::blocks::entities::SimEntity) -> bool {
        if !self.dims.ents.contains_key(&e.id) || self.no_portal_for(e.id) {
            return false;
        }
        let Some(pr) = self.entity_portal_process(e.id, self.return_delay(e.id)) else { return false };
        self.sim_entity_portal_go(e, pr).is_some()
    }

    /// Portals touched by the movement of this tick of a falling block or a TNT
    /// (application of block effects). One that rides is not taken: it does not set off a gateway.
    pub(crate) fn sim_entity_portal_mark(&mut self, e: &crate::blocks::entities::SimEntity) {
        if self.rides.carried(e.id) {
            return;
        }
        let touched = self.portals_touched_swept(e.old, e.pos, FALLING_SIZE, FALLING_SIZE, false);
        self.entity_portal_mark(e.id, &touched, self.return_delay(e.id));
    }

    /// Passage of a falling block or a TNT: same dimension (gateway), moved in place
    /// (teleport packet) and `None`; otherwise copy into the arrival dimension (new
    /// identifier, delay and process kept), the old one removed, and `Some(duplicate)`: to or
    /// from the End for the falling block. The passed TNT does not blow up the Nether portal.
    fn sim_entity_portal_go(&mut self, e: &mut crate::blocks::entities::SimEntity, pr: Proc) -> Option<bool> {
        use crate::blocks::entities::EntKind;
        let t = self.entity_destination(pr, e.pos, FALLING_SIZE, FALLING_SIZE, false, false)?;
        if !self.vehicle_may_pass(self.rides.riders(e.id), &t.dim) {
            return None;
        }
        let at = Stance { pos: e.pos, yaw: e.rot[0], pitch: e.rot[1] };
        let from = self.dim.name.clone();
        let tnt = matches!(e.kind, EntKind::Tnt(_));
        let (vel, yaw, pitch) = transition_motion(&t, e.vel, e.rot[0], e.rot[1]);
        if t.dim == from {
            e.pos = t.pos;
            e.old = t.pos;
            e.vel = vel;
            e.rot = [yaw, pitch];
            e.used_portal |= tnt;
            let moved = told_at(e.id, e.pos, e.vel, e.rot, e.on_ground);
            self.tell_holders(e.observers, Event::Entity(EntityEvent::Teleport(moved.clone())));
            self.riders_pass_here(e.id, at, &t, moved);
            return None;
        }
        let dupe = !tnt && (from == END || t.dim == END);
        let mut copy = e.clone();
        copy.pos = t.pos;
        copy.old = t.pos;
        copy.vel = vel;
        copy.rot = [yaw, pitch];
        copy.used_portal |= tnt;
        (copy.track, copy.observers) = Default::default();
        e.removed = true;
        e.went_through_portal = true;
        let cooldown = self.dims.ents.remove(&e.id).unwrap_or_default();
        let dim = t.dim.clone();
        let (riders, players) = self.riders_leave(e.id, e.uuid, at, &t);
        // Arrival in the player's dimension from a parked dimension: announced.
        let to_player = self.dims.home.as_deref() == Some(dim.as_str());
        self.in_world(&dim, |s| {
            copy.id = s.alloc_entity();
            s.dims.ents.insert(copy.id, EntPortal { cooldown: cooldown.cooldown, proc: cooldown.proc });
            if to_player {
                let muted = std::mem::replace(&mut s.muted, false);
                s.sim_show(&mut copy);
                s.muted = muted;
            }
            copy.rank = crate::walk::next_rank();
            let id = copy.id;
            s.bs.entities.list.push(copy);
            s.riders_arrive(id, &riders, t.pos);
        });
        self.place_transition_ticket(&t);
        self.dims.following.extend(players);
        Some(dupe)
    }

    /// The portal-use test of a non-passenger mob: false for the wither, the dragon, the
    /// creaking tied to its heart and a sleeping mob.
    pub(crate) fn mob_can_use_portal(&self, m: &crate::mobs::mob::Mob) -> bool {
        use crate::mobs::species::Kind;
        !matches!(m.kind, Kind::Wither | Kind::EnderDragon)
            && !(m.kind == Kind::Creaking && m.rec.home.is_some())
            && self.npc_sleeping(m).is_none()
    }
}

/// The computation of the absolute position of a teleport for the velocity and rotation of an entity passing
/// a portal (transition position always absolute): rotation added or set, velocity
/// kept and rotated by the rotation difference (tabulated sine/cosine), or reset to zero.
pub(crate) fn transition_motion(t: &Transition, vel: [f64; 3], yaw: f32, pitch: f32) -> ([f64; 3], f32, f32) {
    const ROTATE_DELTA: i32 = 1 << 8;
    let ayaw = if t.relative & rel::Y_ROT != 0 { yaw } else { 0.0 } + t.yaw;
    let apitch = (if t.relative & rel::X_ROT != 0 { pitch } else { 0.0 } + t.pitch).clamp(-90.0, 90.0);
    let mut v = vel;
    if t.relative & ROTATE_DELTA != 0 {
        let rad = |d: f32| (f64::from(d) * 0.017_453_292_519_943_295) as f32;
        let (cx, sx) = (
            crate::commands::args::mcos(f64::from(rad(pitch - apitch))),
            crate::commands::args::msin(f64::from(rad(pitch - apitch))),
        );
        v = [v[0], v[1] * cx + v[2] * sx, v[2] * cx - v[1] * sx];
        let (cy, sy) = (
            crate::commands::args::mcos(f64::from(rad(yaw - ayaw))),
            crate::commands::args::msin(f64::from(rad(yaw - ayaw))),
        );
        v = [v[0] * cy + v[2] * sy, v[1], v[2] * cy - v[0] * sy];
    }
    let keep = |bit: i32, c: f64| if t.relative & (1 << bit) != 0 { c } else { 0.0 };
    ([keep(5, v[0]), keep(6, v[1]), keep(7, v[2])], ayaw, apitch)
}

#[cfg(test)]
mod gateway_tick_tests {
    use std::sync::Arc;

    /// A gateway cooling outside tick range keeps its cooldown, one of another dimension counts
    /// down and is forgotten at 0; the countdown allocates nothing (a list of the frozen gateways
    /// was built every tick while one of them waited outside tick range).
    #[test]
    fn frozen_gateway_keeps_its_cooldown_without_allocating() {
        let data = Arc::new(rc_testdata::version_data().expect("version data missing"));
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-gateway-tick-{}", std::process::id())));
        let mut w = crate::newworld::NewWorld::new("gateways");
        w.preset = crate::newworld::Preset::Flat;
        w.seed = 0;
        w.generate_structures = false;
        crate::newworld::create_world(&dir, &data, &w).expect("world creation");
        let mut p = crate::blocks::probe::Probe::open(&dir, data);
        let here = p.s.dim.name.clone();
        let far = [100_000, 80, 0];
        p.s.dims.gateways.insert((here.clone(), far), 40);
        p.s.dims.gateways.insert(("minecraft:the_end".to_owned(), [0, 80, 0]), 2);
        p.s.gateways_tick();
        let before = crate::test_alloc::allocations();
        p.s.gateways_tick();
        assert_eq!(crate::test_alloc::allocations() - before, 0, "allocations in the gateway countdown");
        assert_eq!(p.s.dims.gateways.get(&(here, far)), Some(&40), "frozen gateway counted down");
        assert_eq!(p.s.dims.gateways.len(), 1, "gateway of another dimension kept at 0");
    }
}
