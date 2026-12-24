//! Pistons on the client side (`block-entities.md` § 1.4): the server does not send the moving
//! blocks, the client recreates them by replaying the piston's block event (scheduled by
//! `rc_sim::PistonReplay`, same resolution as the server), then their tick pushes the local
//! player and places the final block if it has not arrived from the server in the meantime.

use std::cell::Cell;

use rc_physics::Aabb;
use rc_physics::piston::{BodyTarget, Moving, PistonTarget, Sweep, carry_stuck, push_collided};
use rc_sim::{MovingBlock, PistonWorld, ReplayOp, ReplayWorld};

use crate::app_meshing::ChangeOrigin;
use crate::block_entities::{BlockEntities, PistonTick};
use crate::{App, GridWorld, entity_motion, environ, world_sounds};

/// The client world as seen by the replay.
struct ClientWorld<'a> {
    view: environ::WorldView<'a>,
    bes: &'a BlockEntities,
    bounds: [f64; 4],
}

impl PistonWorld for ClientWorld<'_> {
    fn state(&self, p: [i32; 3]) -> u32 {
        self.view.state(p[0], p[1], p[2])
    }
    fn min_y(&self) -> i32 {
        self.view.min_y
    }
    fn max_y(&self) -> i32 {
        self.view.min_y + self.view.height - 1
    }
    fn in_border(&self, p: [i32; 3]) -> bool {
        let (x, z) = (f64::from(p[0]), f64::from(p[2]));
        x >= self.bounds[0] && x < self.bounds[1] && z >= self.bounds[2] && z < self.bounds[3]
    }
}

impl ReplayWorld for ClientWorld<'_> {
    fn mover(&self, p: [i32; 3]) -> Option<MovingBlock> {
        let m = self.bes.mover(p)?;
        Some(MovingBlock { moved: m.moved, dir: m.dir, extending: m.extending, source: m.source })
    }
}

thread_local! {
    /// Lists of the pistons' tick, kept from one tick to the next: moving blocks of the tick,
    /// tracked entities touched by one of them.
    static MOVING_BLOCKS: Cell<Vec<PistonTick>> = const { Cell::new(Vec::new()) };
    static TOUCHED: Cell<Vec<i32>> = const { Cell::new(Vec::new()) };
}

/// One tick of a moving block's push: the area it sweeps and the honey drag above it.
#[derive(Clone, Copy)]
struct Push<'a> {
    pos: [i32; 3],
    m: &'a Moving,
    sweep: Option<&'a Sweep>,
    carry: Option<&'a (Aabb, u8, f64)>,
    time: i64,
}

impl Push<'_> {
    /// Quick "is it touched at all" test: `b` meets the swept area or the honey's.
    fn touches(&self, b: &Aabb) -> bool {
        self.sweep.is_some_and(|s| s.area.intersects(b)) || self.carry.is_some_and(|c| c.0.intersects(b))
    }

    /// The sweep's push, then the honey's drag, applied to one entity.
    fn apply(&self, e: &mut dyn PistonTarget) {
        if let Some(sw) = self.sweep {
            push_collided(sw, self.pos, e);
        }
        if let Some(c) = self.carry {
            carry_stuck(c, self.pos, e);
        }
    }
}

/// An entity the client shows without simulating it as a body: it keeps no velocity of its own
/// here (a projectile excepted, which moves itself on this side), and its interpolation follows the
/// push. The vehicle the local player pilots is simulated here: like a
/// projectile, its blocked axes lose their speed and a slime block launches it.
struct TrackedTarget<'a> {
    e: &'a mut crate::entities::Entity,
    dims: &'a [[f32; 4]],
    w: &'a dyn rc_physics::World,
    time: i64,
    piloted_here: bool,
    /// Step height of its movements ([`step_height`]).
    step: f64,
    /// Block it rests on (only looked for when honey may drag it).
    support: Option<[i32; 3]>,
}

impl PistonTarget for TrackedTarget<'_> {
    fn bbox(&self) -> Aabb {
        self.e.cached_box(self.dims, &|_| None, &|_| false)
    }
    fn position(&self) -> [f64; 3] {
        self.e.pos
    }
    fn grounded(&self) -> bool {
        self.e.on_ground
    }
    fn supported_by(&self, p: [i32; 3]) -> bool {
        self.support == Some(p)
    }
    // Only what simulates its own movement on this side bounces off a slime block here.
    fn launch(&mut self, axis: usize, v: f64) {
        if self.moves_itself() {
            self.e.velocity[axis] = v;
        }
    }
    fn piston_push(&mut self, d: [f64; 3]) {
        let through = passes_through(self.e);
        let d = if through { d } else { self.e.piston_deltas.limit(self.time, d) };
        if d != [0.0; 3] {
            self.shove(d);
        }
    }
}

impl TrackedTarget<'_> {
    /// A movement by `d` that something else gives it (piston, once capped; the lid of a shulker or
    /// of a shulker box), with its collisions; what has no physics is placed as is.
    fn shove(&mut self, d: [f64; 3]) {
        let start = self.bbox();
        if passes_through(self.e) {
            self.move_by(start, d);
            return;
        }
        let moved = rc_physics::collide::resolve(self.w, &start, d, self.e.on_ground, self.step);
        let length = |v: [f64; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
        // Fully blocked: the game skips only the position change; the ground flag and the blocked
        // axes' speed below still follow the collision.
        let blocked = length(moved) <= 1.0e-7 && length(d) - length(moved) >= 1.0e-7;
        if !blocked {
            self.move_by(start, moved);
        }
        if d[1] != 0.0 {
            self.e.on_ground = d[1] < 0.0 && moved[1] != d[1];
        }
        // What moves itself here loses its speed on a blocked axis, as in the game.
        if self.moves_itself() {
            (0..3).filter(|&i| (moved[i] - d[i]).abs() > 1.0e-5).for_each(|i| self.e.velocity[i] = 0.0);
        }
    }

    /// A projectile or the piloted vehicle: simulated on this side.
    fn moves_itself(&self) -> bool {
        self.piloted_here || moves_itself(self.e)
    }

    /// The entity moved by `moved` from its box `start`; the interpolation target follows where
    /// the entity's box finds room.
    fn move_by(&mut self, start: Aabb, moved: [f64; 3]) {
        let before = self.e.pos;
        (0..3).for_each(|i| self.e.pos[i] += moved[i]);
        let w = self.w;
        let box_at = |p: [f64; 3]| Aabb {
            min: std::array::from_fn(|i| start.min[i] + p[i] - before[i]),
            max: std::array::from_fn(|i| start.max[i] + p[i] - before[i]),
        };
        self.e.add_predicted_movement(moved, |p| rc_physics::is_free(w, &box_at(p)));
    }
}

/// A projectile: it moves itself on this side (`projectile_sim`).
fn moves_itself(e: &crate::entities::Entity) -> bool {
    e.facts.motion != crate::entities::MotionFamily::None
}

/// Without physics: nothing stops it, no cap holds its pushes (dragon, shulker bullet, weightless
/// armor stand).
fn passes_through(e: &crate::entities::Entity) -> bool {
    match e.kind.as_str() {
        "ender_dragon" | "shulker_bullet" => true,
        "armor_stand" => e.meta_bool(5),
        _ => false,
    }
}

/// Height `e` steps up in a movement it is given: its attribute, or its type's own when the server
/// never sent it (`names`: the attribute registry); at least 1 while a player steers it
/// (`piloted`: a mere passenger does not count); none for a sulfur cube carrying a block, nor for what is not alive.
fn step_height(e: &crate::entities::Entity, names: &[String], piloted: bool) -> f64 {
    if e.class == crate::entities::Kind::Other || (e.kind == "sulfur_cube" && e.equipment[6].is_some()) {
        return 0.0;
    }
    let own = e
        .synced_attribute(names, "minecraft:step_height")
        .unwrap_or_else(|| rc_sim::attrs::default_step_height(&format!("minecraft:{}", e.kind)));
    let own = f64::from(own as f32);
    if piloted { own.max(1.0) } else { own }
}

/// Block that `e`, on the ground, rests on in `w` (the moving blocks included, whichever way they
/// go).
fn resting_on(
    e: &crate::entities::Entity,
    dims: &[[f32; 4]],
    w: &dyn rc_physics::World,
) -> Option<[i32; 3]> {
    let b = e.cached_box(dims, &|_| None, &|_| false);
    if e.on_ground { rc_physics::support_of(w, &b, e.pos) } else { None }
}

/// Pushed here without being a simulated body: not riding, not hanging on a block (only the
/// server knocks those off), not ignored by pistons (markers, effect clouds, displays,
/// interactions, item spawners, marker armor stands).
fn pushed_as_tracked(e: &crate::entities::Entity) -> bool {
    let ignored = matches!(
        e.kind.as_str(),
        "painting" | "item_frame" | "glow_item_frame" | "leash_knot" | "marker" | "area_effect_cloud" | "interaction"
            | "ominous_item_spawner" | "block_display" | "item_display" | "text_display"
    );
    // Armor stand flags (data 15): 0x10 is the marker.
    let marker_stand = e.kind == "armor_stand" && e.meta_byte(15) & 0x10 != 0;
    e.motion.is_none() && e.vehicle.is_none() && !entity_motion::simulated(&e.kind) && !ignored && !marker_stand
}

impl App {
    /// World event (sound, particles, effects), received or replayed locally.
    pub(crate) fn on_level_event(&mut self, kind: i32, pos: [i32; 3], data: i32, global: bool) {
        if let Some(a) = self.audio.get() {
            let view =
                environ::WorldView { grid: &self.world.grid, min_y: self.world.min_y, height: self.world.height };
            let here = view.state(pos[0], pos[1], pos[2]);
            let r = &mut self.world_random;
            world_sounds::level_event(a, &self.data, r, kind, pos, data, global, self.eye, here);
        }
        self.act_level_particles(kind, pos, data);
        self.fx_level_event(kind, pos, data);
    }

    /// Block placed locally (replay), without prediction; local relight always.
    fn piston_set_block(&mut self, p: [i32; 3], state: u32, origin: ChangeOrigin) {
        let (cx, cz) = (p[0] >> 4, p[2] >> 4);
        let sy = (p[1] - self.world.min_y) >> 4;
        let idx = rc_world::block_index((p[0] & 15) as usize, (p[1] & 15) as usize, (p[2] & 15) as usize);
        let change = [(idx as u16, state)];
        self.update_section_lit(cx, cz, sy, &change, |s, t| t.is_air(s), origin);
    }

    /// `block_event` of a piston: local replay of the trigger.
    pub(crate) fn piston_event(&mut self, pos: [i32; 3], b0: u8, b1: u8) {
        let view = environ::WorldView { grid: &self.world.grid, min_y: self.world.min_y, height: self.world.height };
        if !self.piston_replay.is_piston(view.state(pos[0], pos[1], pos[2])) {
            return;
        }
        let w = ClientWorld { view, bes: &self.block_entities, bounds: self.weather.border.bounds() };
        let ops = self.piston_replay.replay(&w, pos, b0, b1);
        for op in ops {
            match op {
                ReplayOp::Set(p, s) => self.piston_set_block(p, s, ChangeOrigin::PistonEvent),
                ReplayOp::Mover(p, m) => self.block_entities.set_mover(p, m),
                ReplayOp::Destroyed(p, s) => self.on_level_event(2001, p, s as i32, false),
            }
        }
    }

    /// Step of the moving blocks of this tick (once, after the local player's tick).
    pub(crate) fn tick_pistons(&mut self) {
        if !std::mem::take(&mut self.pistons_due) {
            return;
        }
        self.tick_lids();
        let mut list = MOVING_BLOCKS.take();
        list.clear();
        self.block_entities.tick_pistons(&mut list);
        self.piston_ticks(&list);
        MOVING_BLOCKS.set(list);
    }

    /// Lids of the shulker boxes after this tick's step: an opening one pushes what it sweeps on
    /// this side too, the local player first, then the
    /// bodies simulated here and the tracked entities, by an ordinary movement (no cap).
    fn tick_lids(&mut self) {
        let zones = self.block_entities.tick_lids().into_iter();
        let zones = Vec::from_iter(zones.map(|(area, by)| entity_motion::LidPush { area, by, vehicle: None }));
        if zones.is_empty() {
            return;
        }
        let pushable = self.positioned && self.env.game_mode != 3 && self.moves_freely();
        let mine = entity_motion::colliders(&self.entities, None, Some(self.player.pos[1]));
        let colliders = entity_motion::colliders(&self.entities, None, None);
        let world = GridWorld {
            grid: &self.world.grid,
            min_y: self.world.min_y,
            height: self.world.height,
            t: &self.phys,
            border: &self.weather.border,
            colliders: &colliders,
            movers: Some(&self.block_entities),
            noclip: None,
            palette_prefilter: crate::grid_world::palette_prefilter(),
        };
        let own_world = GridWorld { colliders: &mine, ..world };
        let me = pushable.then_some((&mut self.player, &own_world as &dyn rc_physics::World));
        entity_motion::shulker_push(&mut self.entities, &zones, me, &world, &self.phys);
        for entity_motion::LidPush { area, by, .. } in zones {
            self.push_tracked(None, false, 0, |_, _, b| area.intersects(b), |e| {
                // The server alone has a shulker teleport out of the way.
                if e.e.kind != "shulker" {
                    e.shove(by);
                }
            });
        }
    }

    /// Entities pushed by the block at `pos` on this side: the bodies simulated here, then the
    /// tracked ones (mobs, other players, boats, minecarts, armor stands, projectiles).
    fn push_entities(&mut self, pos: [i32; 3], m: &Moving, next: f32, time: i64) {
        let sweep = self.phys.piston_sweep(pos, m, next);
        let carry = self.phys.honey_carry(pos, m, next);
        if sweep.is_none() && carry.is_none() {
            return;
        }
        let push = Push { pos, m, sweep: sweep.as_ref(), carry: carry.as_ref(), time };
        self.push_bodies(&push);
        let dragged = push.carry.is_some();
        self.push_tracked(Some(m.movement()), dragged, time, |_, _, b| push.touches(b), |e| push.apply(e));
    }

    /// Items, orbs, TNT and falling blocks simulated here, pushed by the block at `push.pos`.
    fn push_bodies(&mut self, push: &Push) {
        let hit = |e: &crate::entities::Entity| {
            e.vehicle.is_none()
                && e.motion.as_ref().is_some_and(|b| push.touches(&b.bounding_box()))
        };
        if !self.entities.map.values().any(hit) {
            return;
        }
        let colliders = entity_motion::colliders(&self.entities, None, None);
        let world = GridWorld {
            grid: &self.world.grid,
            min_y: self.world.min_y,
            height: self.world.height,
            t: &self.phys,
            border: &self.weather.border,
            colliders: &colliders,
            movers: Some(&self.block_entities),
            noclip: Some(push.m.movement()),
            palette_prefilter: crate::grid_world::palette_prefilter(),
        };
        for e in self.entities.map.values_mut().filter(|e| e.vehicle.is_none()) {
            let k = entity_motion::heft(&e.kind);
            let Some(b) = e.motion.as_deref_mut() else { continue };
            (b.pos, b.vel, b.on_ground) = (e.pos, e.velocity, e.on_ground);
            let mut target = BodyTarget { b, w: &world, t: &self.phys, time: push.time, k };
            push.apply(&mut target);
            (e.pos, e.velocity, e.on_ground) = (target.b.pos, target.b.vel, target.b.on_ground);
        }
    }

    /// The tracked entities moved by the lid of a shulker opening on this side, as the game does
    /// before the server's position comes: not another shulker, not what carries it in the end (what
    /// rides is never moved here), nor what has no physics (`lid_touches`) or a spectator.
    pub(crate) fn push_tracked_by_lid(&mut self, lid: &entity_motion::LidPush) {
        let carrier = lid.vehicle.map(|v| self.root_vehicle(v));
        let spectators: Vec<u128> =
            self.players.map.iter().filter(|(_, p)| p.game_mode == 3).map(|(&uuid, _)| uuid).collect();
        let touches = |id: i32, e: &crate::entities::Entity, b: &Aabb| {
            lid_touches(lid, carrier, id, e, b) && !spectators.contains(&e.uuid)
        };
        self.push_tracked(None, false, 0, touches, |target| target.shove(lid.by));
    }

    /// Entities the client does not simulate as bodies, whose box `touches` what pushes them, moved
    /// by `push` like the game moves them on its side too: with collisions, the push added to their
    /// interpolation. The list is gathered first: each one collides with the solid entities but
    /// itself. `noclip`: direction in which the moving blocks do not stop them; `dragged`: honey is
    /// there, which looks at the block each one rests on; `time`: game tick of a piston's push.
    fn push_tracked(
        &mut self,
        noclip: Option<u8>,
        dragged: bool,
        time: i64,
        touches: impl Fn(i32, &crate::entities::Entity, &Aabb) -> bool,
        push: impl Fn(&mut TrackedTarget),
    ) {
        let dims = &self.entities.dims;
        // Cheap flags first, then the area test (the entity's cached box; never for an item frame,
        // whose box depends on its map and which is not pushed here anyway), the kind rules only
        // for the few inside.
        let inside = (self.entities.map.iter())
            .filter(|(_, e)| e.motion.is_none() && e.vehicle.is_none() && !e.facts.item_frame)
            .filter(|&(&id, e)| touches(id, e, &e.cached_box(dims, &|_| None, &|_| false)))
            .filter(|(_, e)| pushed_as_tracked(e))
            .map(|(&id, _)| id);
        let mut touched = TOUCHED.take();
        touched.clear();
        touched.extend(inside);
        for &id in &touched {
            let piloted_here = self.riding.simulated_root() == Some(id);
            let colliders = self.mount_colliders(id);
            let world = GridWorld {
                grid: &self.world.grid,
                min_y: self.world.min_y,
                height: self.world.height,
                t: &self.phys,
                border: &self.weather.border,
                colliders: &colliders,
                movers: Some(&self.block_entities),
                noclip,
                palette_prefilter: crate::grid_world::palette_prefilter(),
            };
            let piloted = self.local_authority(id)
                || (self.entities.map.get(&id))
                    .is_some_and(|e| crate::riding::steered_by_other_player(&self.entities, e, &self.item_names));
            let Some(e) = self.entities.map.get_mut(&id) else { continue };
            let step = step_height(e, &self.attr_names, piloted);
            let support = if dragged {
                resting_on(e, &self.entities.dims, &GridWorld { noclip: None, ..world })
            } else {
                None
            };
            // The piloted vehicle's position is read back from the entity at its next tick (the
            // push is kept and sent with it); its physics also takes the speed and ground flag.
            push(&mut TrackedTarget { e, dims: &self.entities.dims, w: &world, time, piloted_here, step, support });
            if piloted_here {
                self.riding.pushed_here(id, e.velocity, e.on_ground);
            }
        }
        TOUCHED.set(touched);
    }

    /// Pushes and ends of the moving blocks of the tick.
    pub(crate) fn piston_ticks(&mut self, list: &[PistonTick]) {
        if list.is_empty() {
            return;
        }
        let time = self.env.env.clocks.game_time;
        for &t in list {
            match t {
                PistonTick::Push(pos, m, next) => {
                    self.push_entities(pos, &m, next, time);
                    // Area touched by the block this tick: within 1.5 blocks of its cell (push
                    // of at most 0.5, honey up to 1.5 above).
                    let p = pos.map(f64::from);
                    let near = rc_physics::Aabb { min: p.map(|v| v - 1.5), max: p.map(|v| v + 2.5) };
                    if !self.positioned || !self.player.bounding_box().intersects(&near) {
                        continue;
                    }
                    let colliders = entity_motion::colliders(&self.entities, None, Some(self.player.pos[1]));
                    let world = GridWorld {
                        grid: &self.world.grid,
                        min_y: self.world.min_y,
                        height: self.world.height,
                        t: &self.phys,
                        border: &self.weather.border,
                        colliders: &colliders,
                        movers: Some(&self.block_entities),
                        noclip: Some(m.movement()),
                        palette_prefilter: crate::grid_world::palette_prefilter(),
                    };
                    let before = self.player.pos;
                    self.player.piston_tick(pos, &m, next, time, &world, &self.phys);
                    // The push is a movement of the player's own: its footsteps count it.
                    let moved: [f64; 3] = std::array::from_fn(|i| self.player.pos[i] - before[i]);
                    if moved != [0.0; 3]
                        && let Some(a) = self.audio.get()
                    {
                        self.world_sounds.movement_steps(a, &self.data, &self.phys, &world, &self.player, moved);
                    }
                }
                PistonTick::Finish(pos, moved) => {
                    let view = environ::WorldView {
                        grid: &self.world.grid,
                        min_y: self.world.min_y,
                        height: self.world.height,
                    };
                    if self.phys.is_moving_piston(view.state(pos[0], pos[1], pos[2])) {
                        self.piston_set_block(pos, moved, ChangeOrigin::PistonFinish);
                    }
                }
            }
        }
    }
}

/// Whether the push of `lid`, the lid of a shulker carried in the end by `carrier`, moves entity
/// `e` (`id`) of box `b`: neither another shulker nor what has no physics (a bullet, the dragon, a
/// trident on its way back).
fn lid_touches(
    lid: &entity_motion::LidPush,
    carrier: Option<i32>,
    id: i32,
    e: &crate::entities::Entity,
    b: &Aabb,
) -> bool {
    let spared = match e.kind.as_str() {
        "shulker" | "shulker_bullet" | "ender_dragon" => true,
        "trident" => e.meta_byte(8) & 2 != 0,
        _ => false,
    };
    lid.area.intersects(b) && carrier != Some(id) && !spared
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::{Entities, Entity};
    use rc_client::EntityEvent;
    use rc_proto_v777::entity::{AddEntity, Meta};

    /// Full blocks from x = 2 eastwards, air elsewhere.
    struct WallFromX2;

    impl rc_physics::World for WallFromX2 {
        fn state(&self, _: i32, _: i32, _: i32) -> Option<u32> {
            Some(0)
        }
        fn collision(&self, x: i32, _: i32, _: i32, out: &mut Vec<Aabb>) -> bool {
            if x >= 2 {
                out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
            }
            false
        }
    }

    /// Entity `kind` spawned at `pos`, of width 0.9 and height 0.9.
    fn spawn(kind: &str, pos: [f64; 3]) -> Entity {
        let mut all = Entities { type_names: vec![format!("minecraft:{kind}")], ..Default::default() };
        let add = AddEntity { id: 1, uuid: 1, kind: 0, pos, velocity: [0.0; 3], pitch: 0.0, yaw: 0.0, head_yaw: 0.0, data: 0 };
        all.apply(EntityEvent::Add(Box::new(add)));
        all.map.remove(&1).expect("spawned")
    }

    const PIG_SIZE: [[f32; 4]; 1] = [[0.9, 0.9, 0.8, 0.9]];

    /// A pig shown here, pushed twice in one tick, moves by its cap of 0.51; over the next ticks
    /// it moves on until the wall stops it, its box against x = 2. Before: the client never
    /// moved it.
    #[test]
    fn tracked_entity_push_is_capped_and_collides() {
        let mut pig = spawn("pig", [0.0, 64.0, 0.5]);
        for _ in 0..2 {
            TrackedTarget { e: &mut pig, dims: &PIG_SIZE, w: &WallFromX2, time: 1, piloted_here: false, step: 0.6, support: None }.piston_push([0.4, 0.0, 0.0]);
        }
        assert!((pig.pos[0] - 0.51).abs() < 1e-9, "capped within the tick: {}", pig.pos[0]);
        for time in 2..=5 {
            TrackedTarget { e: &mut pig, dims: &PIG_SIZE, w: &WallFromX2, time, piloted_here: false, step: 0.6, support: None }.piston_push([0.4, 0.0, 0.0]);
        }
        assert!((pig.pos[0] - 1.55).abs() < 1e-6, "stopped by the wall: {}", pig.pos[0]);
    }

    /// A lid spares what carries its shulker, another shulker and what has no physics (its bullet,
    /// the dragon, a trident on its way back); it moves the rest of what it meets.
    #[test]
    fn a_lid_spares_its_carrier_and_what_has_no_physics() {
        let area = Aabb { min: [0.0; 3], max: [1.0; 3] };
        let lid = entity_motion::LidPush { area, by: [0.0, 0.1, 0.0], vehicle: Some(5) };
        let touched = |id: i32, kind: &str| lid_touches(&lid, Some(9), id, &spawn(kind, [0.0; 3]), &area);
        assert!(touched(5, "pig") && touched(1, "arrow"));
        assert!(!touched(9, "oak_boat") && !touched(1, "shulker") && !touched(1, "shulker_bullet"));
        let mut trident = spawn("trident", [0.0; 3]);
        assert!(!touched(1, "ender_dragon") && lid_touches(&lid, None, 1, &trident, &area));
        trident.meta.insert(8, Meta::Byte(2));
        assert!(!lid_touches(&lid, None, 1, &trident, &area), "coming back to its owner");
        let aside = Aabb { min: [3.0; 3], max: [4.0; 3] };
        assert!(!lid_touches(&lid, None, 1, &spawn("pig", [0.0; 3]), &aside));
    }

    /// The lid of a shulker moves an entity shown here by the whole push, without a piston's cap,
    /// up to the wall.
    #[test]
    fn a_lid_push_has_no_cap_but_collides() {
        let mut pig = spawn("pig", [0.0, 64.0, 0.5]);
        for (push, at) in [([0.8, 0.0, 0.0], 0.8), ([0.9, 0.0, 0.0], 1.55)] {
            TrackedTarget { e: &mut pig, dims: &PIG_SIZE, w: &WallFromX2, time: 1, piloted_here: false, step: 0.6, support: None }.shove(push);
            assert!((pig.pos[0] - at).abs() < 1e-6, "{} instead of {at}", pig.pos[0]);
        }
    }

    /// A push the wall stops entirely still stops what moves itself on its blocked axis (a
    /// projectile, the piloted vehicle), as the game's movement does; a mob shown here keeps its
    /// speed. Before: a fully blocked push changed nothing at all.
    #[test]
    fn fully_blocked_push_stops_what_moves_itself() {
        let blocked_push = |kind: &str, piloted_here: bool| {
            let mut e = spawn(kind, [1.55, 64.0, 0.5]);
            e.velocity = [0.3, 0.0, 0.0];
            TrackedTarget { e: &mut e, dims: &PIG_SIZE, w: &WallFromX2, time: 1, piloted_here, step: 0.6, support: None }.piston_push([0.4, 0.0, 0.0]);
            assert_eq!(e.pos[0], 1.55, "{kind}: blocked, not moved");
            e.velocity[0]
        };
        assert_eq!(blocked_push("snowball", false), 0.0, "projectile");
        assert_eq!(blocked_push("pig", true), 0.0, "piloted vehicle");
        assert_eq!(blocked_push("pig", false), 0.3, "mob shown here");
    }

    /// A slab one block and more high from x = 1 on, over a floor at 64.
    struct Ledge(f64);

    impl rc_physics::World for Ledge {
        fn state(&self, _: i32, _: i32, _: i32) -> Option<u32> {
            Some(0)
        }
        fn collision(&self, x: i32, y: i32, _: i32, out: &mut Vec<Aabb>) -> bool {
            if y == 63 {
                out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
            } else if y == 64 && x >= 1 {
                out.push(Aabb { min: [0.0; 3], max: [1.0, self.0, 1.0] });
            }
            false
        }
    }

    /// Where an entity of kind `kind`, on the ground at x = 0.5, is after a push of 0.3 towards a
    /// ledge `ledge` high right in front of it.
    fn pushed_to_a_ledge(kind: &str, ledge: f64, piloted: bool) -> [f64; 3] {
        let mut e = spawn(kind, [0.55, 64.0, 0.5]);
        e.on_ground = true;
        let step = step_height(&e, &[], piloted);
        let world = Ledge(ledge);
        TrackedTarget { e: &mut e, dims: &PIG_SIZE, w: &world, time: 1, piloted_here: false, step, support: None }
            .piston_push([0.3, 0.0, 0.0]);
        e.pos
    }

    /// A pushed entity steps up as high as its own kind does, at least one block with a player at
    /// the reins. Before: 0.6 for all.
    #[test]
    fn a_pushed_horse_steps_one_block_a_pig_does_not() {
        for (kind, ledge, piloted, climbs) in [
            ("horse", 1.0, false, true),
            ("enderman", 1.0, false, true),
            ("pig", 1.0, false, false),
            ("pig", 1.0, true, true),
            ("pig", 0.5, false, true),
            ("armor_stand", 0.5, false, false),
        ] {
            let pos = pushed_to_a_ledge(kind, ledge, piloted);
            let want = if climbs { [0.85, 64.0 + ledge] } else { [0.55, 64.0] };
            assert!((pos[0] - want[0]).abs() < 1e-6 && (pos[1] - want[1]).abs() < 1e-6, "{kind} at {ledge}: {pos:?}");
        }
    }

    /// Another player on a mount only counts for its step when they steer it: a saddled pig pushed
    /// against a full block stays below it unless its rider holds a carrot on a stick. Before: any
    /// player sitting on it made it climb here, while the server stopped it.
    #[test]
    fn a_mere_passenger_does_not_raise_the_step() {
        let names = ["saddle", "carrot_on_a_stick", "warped_fungus_on_a_stick", "white_harness", "stone"]
            .map(|n| format!("minecraft:{n}"));
        let stack = |name: &str| {
            let item = names.iter().position(|n| n.ends_with(name)).expect("item") as i32;
            Some(rc_proto_v777::item::ItemStack { item, count: 1, added: vec![], removed: vec![] })
        };
        // Kind, worn piece and its slot, what the rider holds (hand, item), step height.
        type Case = (&'static str, Option<(usize, &'static str)>, Option<(usize, &'static str)>, f64);
        let saddle = Some((7, "saddle"));
        let cases: [Case; 9] = [
            ("pig", saddle, None, 0.6),
            ("pig", saddle, Some((0, "stone")), 0.6),
            ("pig", None, Some((0, "carrot_on_a_stick")), 0.6),
            ("pig", saddle, Some((0, "carrot_on_a_stick")), 1.0),
            ("pig", saddle, Some((1, "carrot_on_a_stick")), 1.0),
            ("strider", saddle, Some((0, "carrot_on_a_stick")), 0.6),
            ("strider", saddle, Some((0, "warped_fungus_on_a_stick")), 1.0),
            ("happy_ghast", None, None, 0.6),
            ("happy_ghast", Some((6, "white_harness")), None, 1.0),
        ];
        for (kind, worn, held, want) in cases {
            let mut all = Entities::default();
            let mut mount = spawn(kind, [0.0; 3]);
            let mut rider = spawn("player", [0.0; 3]);
            mount.passengers = vec![2];
            mount.set_synced_attribute(0, 0.6);
            if let Some((slot, name)) = worn {
                mount.equipment[slot] = stack(name);
            }
            if let Some((hand, name)) = held {
                rider.equipment[hand] = stack(name);
            }
            all.map.insert(1, mount);
            all.map.insert(2, rider);
            let mount = &all.map[&1];
            let piloted = crate::riding::steered_by_other_player(&all, mount, &names);
            let step = step_height(mount, &["minecraft:step_height".to_owned()], piloted);
            assert!((step - want).abs() < 1e-6, "{kind} wearing {worn:?}, rider holding {held:?}: {step}");
        }
    }

    /// The lid of a shulker box moves what is shown here without the pistons' cap.
    #[test]
    fn a_lid_moves_a_tracked_entity_without_a_cap() {
        let mut pig = spawn("pig", [0.0, 64.0, 0.5]);
        for _ in 0..6 {
            TrackedTarget { e: &mut pig, dims: &PIG_SIZE, w: &WallFromX2, time: 1, piloted_here: false, step: 0.6, support: None }
                .shove([0.0, 0.11, 0.0]);
        }
        assert!((pig.pos[1] - 64.66).abs() < 1e-9, "lifted by each step: {}", pig.pos[1]);
    }

    /// The attribute the server sent goes before the kind's own height.
    #[test]
    fn the_sent_step_height_wins() {
        let mut pig = spawn("pig", [0.0; 3]);
        pig.set_synced_attribute(0, 2.0);
        let names = ["minecraft:step_height".to_owned()];
        assert_eq!(step_height(&pig, &names, false), 2.0);
        assert_eq!(step_height(&spawn("snowball", [0.0; 3]), &names, false), 0.0);
    }

    /// Honey drags what rests on it even off its centre, and only that.
    #[test]
    fn honey_drags_an_entity_resting_off_center() {
        /// One block at (0, 63, 0), nothing else.
        struct OneBlock;
        impl rc_physics::World for OneBlock {
            fn state(&self, _: i32, _: i32, _: i32) -> Option<u32> {
                Some(0)
            }
            fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
                if [x, y, z] == [0, 63, 0] {
                    out.push(Aabb { min: [0.0; 3], max: [1.0; 3] });
                }
                false
            }
        }
        let carry = (Aabb { min: [0.0, 64.0, 0.0], max: [1.0, 64.5, 1.0] }, 5, 0.5);
        for (on_ground, want) in [(true, 1.7), (false, 1.2)] {
            let mut pig = spawn("pig", [1.2, 64.0, 0.5]);
            pig.on_ground = on_ground;
            let support = resting_on(&pig, &PIG_SIZE, &OneBlock);
            let mut target =
                TrackedTarget { e: &mut pig, dims: &PIG_SIZE, w: &OneBlock, time: 1, piloted_here: false, step: 0.6, support };
            carry_stuck(&carry, [0, 63, 0], &mut target);
            assert!((pig.pos[0] - want).abs() < 1e-6, "on the ground {on_ground}: {}", pig.pos[0]);
        }
    }

    /// What the client pushes besides its simulated bodies: mobs and projectiles, not a painting
    /// (only the server knocks it off), nor a marker armor stand, nor an item (a body).
    #[test]
    fn entities_pushed_as_tracked() {
        assert!(pushed_as_tracked(&spawn("pig", [0.0; 3])));
        assert!(pushed_as_tracked(&spawn("snowball", [0.0; 3])));
        assert!(pushed_as_tracked(&spawn("armor_stand", [0.0; 3])));
        assert!(!pushed_as_tracked(&spawn("painting", [0.0; 3])));
        assert!(!pushed_as_tracked(&spawn("item", [0.0; 3])));
        let mut marker = spawn("armor_stand", [0.0; 3]);
        marker.meta.insert(15, Meta::Byte(0x10));
        assert!(!pushed_as_tracked(&marker));
    }
}