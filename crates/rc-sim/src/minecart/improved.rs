//! Improved minecarts of game 26.3: how the minecarts of a world created with the
//! `minecart_improvements` experiment move (`Server::minecart_improvements`). A tick follows the
//! track rail by rail as far as the speed goes (rule `max_minecart_speed`), each effect of the track
//! (slope, stop rail, propulsion) once a tick; the cart passes through the block that carries its
//! rail, only pushes what stops it, and tells the clients where it went as a list of steps. What it
//! shares with the old behaviour (collisions, off the rails, kinds, damage) stays in `physics`.

use rc_client::misc::{MinecartStep, Misc};
use rc_client::{EntityEvent, Event};
use rc_data::PropKey;
use rc_physics::Aabb;

use super::physics::{Shape, hdist, l2};
use super::track::unpack;
use super::{CKind, Cart};
use crate::blocks::rules::BlockReader;
use crate::inside_blocks::{Move, Moves};
use crate::mobs::mob::Passenger;
use crate::mobs::mth::{dist2, normalize, pack_degrees};
use crate::server::Server;

/// The game's small length (single precision constant read in double).
const TINY: f64 = 1.0e-5f32 as f64;
/// Height of a cart above the floor of its rail.
const ABOVE_RAIL: f64 = 0.1;

/// What a minecart keeps for its improved behaviour.
#[derive(Debug, Clone, Default)]
pub struct Improved {
    /// Where it went since the last send.
    pub(crate) steps: Vec<MinecartStep>,
    /// Movements made since its last pass over the crossed blocks.
    pub(super) moves: Moves,
    /// Where it stood at the start of its tick ([`Cart::old_pos`] follows it from rail to rail).
    pub(super) tick_start: Option<[f64; 3]>,
}

impl Improved {
    /// Placed elsewhere at once (teleport, portal): nothing is crossed on the way.
    pub(crate) fn placed_elsewhere(&mut self) {
        self.moves.clear();
        self.tick_start = None;
    }
}

/// What a tick on the track has already done, and how far it still goes.
#[derive(Default)]
struct Ride {
    left: f64,
    started: bool,
    sloped: bool,
    braked: bool,
    boosted: bool,
}

/// Collision world of an improved minecart: the cells `through` (the block under its rail, the one a
/// slope leans on) do not stop it.
pub(super) struct PastTrack<'a, W> {
    pub world: W,
    pub through: &'a [[i32; 3]],
}

impl<W: rc_physics::World> rc_physics::World for PastTrack<'_, W> {
    fn state(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.world.state(x, y, z)
    }

    fn collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        !self.through.contains(&[x, y, z]) && self.world.collision(x, y, z, out)
    }

    fn states_in(&self, first: [i32; 3], last: [i32; 3], out: &mut [u32]) -> bool {
        self.world.states_in(first, last, out)
    }

    fn collision_of_state(&self, state: Option<u32>, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        !self.through.contains(&[x, y, z]) && self.world.collision_of_state(state, x, y, z, out)
    }

    fn border(&self) -> Option<&rc_physics::WorldBorder> {
        self.world.border()
    }

    fn asker_position(&self) -> Option<[f64; 2]> {
        self.world.asker_position()
    }

    fn entity_colliders(&self, area: &Aabb, out: &mut Vec<Aabb>) {
        self.world.entity_colliders(area, out);
    }

    fn moving_collision(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) -> bool {
        !self.through.contains(&[x, y, z]) && self.world.moving_collision(x, y, z, out)
    }

    fn open_lid(&self, x: i32, y: i32, z: i32) -> bool {
        self.world.open_lid(x, y, z)
    }

    fn min_y(&self) -> i32 {
        self.world.min_y()
    }

    fn shape_reach(&self, lo: [i32; 3], hi: [i32; 3]) -> Aabb {
        self.world.shape_reach(lo, hi)
    }
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn flat(v: [f64; 3]) -> [f64; 3] {
    [v[0], 0.0, v[2]]
}

/// Middle of the floor of cell `p`.
fn floor_centre(p: [i32; 3]) -> [f64; 3] {
    [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5]
}

/// Yaw of a cart that goes along `d`, not flipped.
fn yaw_along(d: [f64; 3]) -> f32 {
    180.0 - (d[2].atan2(d[0]) * 180.0 / std::f64::consts::PI) as f32
}

/// A movement along `d` goes down the slope `shape` (never on another rail).
fn descends(d: [f64; 3], shape: Shape) -> bool {
    match shape {
        Shape::AscendingEast => d[0] < 0.0,
        Shape::AscendingWest => d[0] > 0.0,
        Shape::AscendingNorth => d[2] > 0.0,
        Shape::AscendingSouth => d[2] < 0.0,
        _ => false,
    }
}

/// Orientation given to the cart: close to a half turn, it flips instead of turning around.
fn orient(c: &mut Cart, mut yaw: f32, mut pitch: f32) {
    let turn = f64::from((yaw - c.yaw).abs());
    if (175.0..=185.0).contains(&turn) {
        c.flipped = !c.flipped;
        yaw -= 180.0;
        pitch = -pitch;
    }
    c.pitch = pitch.clamp(-45.0, 45.0) % 360.0;
    c.yaw = yaw % 360.0;
}

/// The cart where it stands, reached by a step of weight `weight`.
fn step_here(c: &Cart, weight: f32) -> MinecartStep {
    MinecartStep { pos: c.pos, vel: c.vel, yaw: c.yaw, pitch: c.pitch, weight }
}

impl Server {
    /// `c` is a minecart (not a boat) that follows the improved behaviour.
    pub(crate) fn cart_improved(&self, c: &Cart) -> bool {
        self.minecart_improvements && !c.kind.is_boat()
    }

    /// A minecart just made by its item or a dispenser, not yet in the world: set on its rail.
    pub(crate) fn improved_cart_placed(&self, c: &mut Cart) {
        if self.cart_improved(c)
            && let Some(shape) = self.rail_shape_at(self.cart_rail_pos(c.pos))
        {
            let p = self.cart_rail_pos(c.pos);
            Self::improved_snap(c, p, shape, true);
        }
    }

    /// Another minecart touches the place of `c`: its item does not place it.
    pub(crate) fn improved_place_taken(&self, c: &Cart) -> bool {
        let here = c.bbox();
        self.cart_improved(c)
            && self.carts.list.iter().flatten().any(|o| !o.removed && !o.kind.is_boat() && o.bbox().intersects(&here))
    }

    /// Cells that do not stop a cart standing at `pos`: under its rail, and ahead of it up a slope.
    pub(super) fn cells_past_track(&self, pos: [f64; 3]) -> smallvec::SmallVec<[[i32; 3]; 2]> {
        let p = self.cart_rail_pos(pos);
        let mut cells = smallvec::SmallVec::new();
        let Some(shape) = self.rail_shape_at(p) else { return cells };
        cells.push([p[0], p[1] - 1, p[2]]);
        match shape {
            Shape::AscendingEast => cells.push([p[0] + 1, p[1], p[2]]),
            Shape::AscendingWest => cells.push([p[0] - 1, p[1], p[2]]),
            Shape::AscendingNorth => cells.push([p[0], p[1], p[2] - 1]),
            Shape::AscendingSouth => cells.push([p[0], p[1], p[2] + 1]),
            _ => {}
        }
        cells
    }

    /// The tick of its movement.
    pub(super) fn improved_cart_tick(&mut self, c: &mut Cart) {
        c.improved.tick_start = Some(c.old_pos);
        if c.first_tick {
            let p = self.cart_rail_pos(c.pos);
            let shape = self.rail_shape_at(p);
            c.on_rails = shape.is_some();
            if let Some(shape) = shape {
                Self::improved_snap(c, p, shape, true);
            }
        }
        if !c.no_gravity {
            c.vel[1] -= if c.in_water { 0.005 } else { 0.04 };
        }
        self.improved_ride(c);
    }

    /// Set on the rail `shape` at `p`, turned along it. `instant`: the clients show it there at once,
    /// otherwise on the way like any distance travelled.
    fn improved_snap(c: &mut Cart, p: [i32; 3], shape: Shape, instant: bool) {
        let (e0, e1) = shape.exits();
        let half = |e: [i32; 3]| e.map(|v| f64::from(v) * 0.5);
        let (first, second) = (half(e0), half(e1));
        let (mut out, mut back) = (flat(first), flat(second));
        let rolls_back = l2(c.vel).sqrt() > TINY && dot(c.vel, out) < dot(c.vel, back);
        if rolls_back || descends(back, shape) {
            std::mem::swap(&mut out, &mut back);
        }
        let from = c.pos;
        let centre = floor_centre(p);
        let along = sub(second, first);
        let (target, heading) = if along[0] != 0.0 && along[2] != 0.0 {
            // A corner: the closest point of the segment between its two exits.
            let share = dot(along, sub(sub(from, centre), first)) / dot(along, along);
            let travelled = along.map(|v| v * share);
            (add(add(centre, first), travelled), travelled)
        } else {
            let x = if along[2] != 0.0 { centre[0] } else { from[0] };
            let z = if along[0] != 0.0 { centre[2] } else { from[2] };
            ([x, centre[1], z], out)
        };
        let yaw = yaw_along(heading) + if c.flipped { 180.0 } else { 0.0 };
        c.pos = add(from, sub(target, from));
        let mut pitch = 0.0;
        if e0[1] != e1[1] {
            let climbed = dist2(add(centre, back), c.pos).sqrt();
            c.pos[1] += climbed + ABOVE_RAIL;
            pitch = if c.flipped { 45.0 } else { -45.0 };
        } else {
            c.pos[1] += ABOVE_RAIL;
        }
        orient(c, yaw, pitch);
        let moved = dist2(from, c.pos).sqrt();
        if moved > 0.0 {
            c.improved.steps.push(step_here(c, if instant { 0.0 } else { moved as f32 }));
        }
    }

    /// The way of the tick, a rail at a time while some distance is left; off the rails, one move.
    fn improved_ride(&mut self, c: &mut Cart) {
        let mut ride = Ride::default();
        while !c.removed && (!ride.started || ride.left > TINY) {
            let before = c.vel;
            let p = self.cart_rail_pos(c.pos);
            let shape = self.rail_shape_at(p);
            if c.on_rails != shape.is_some() {
                c.on_rails = shape.is_some();
                if let Some(shape) = shape {
                    Self::improved_snap(c, p, shape, false);
                }
            }
            if let Some(shape) = shape {
                c.fall_distance = 0.0;
                (c.old_pos, c.yaw_o) = (c.pos, c.yaw);
                if self.bname(p) == "minecraft:activator_rail" {
                    let powered = self.view().get(self.st(p), PropKey::Powered) == Some("true");
                    self.cart_activate(c, powered);
                }
                let speed = self.improved_speed(c, flat(before), &mut ride, p, shape);
                if ride.started {
                    ride.left += hdist(speed) - hdist(before);
                } else {
                    ride.left = hdist(speed);
                }
                c.vel = speed;
                ride.left = self.improved_step(c, p, shape, ride.left);
            } else {
                self.cart_come_off_track(c);
                ride.left = 0.0;
            }
            if c.removed {
                return;
            }
            let moved = sub(c.pos, c.old_pos);
            let length = l2(moved).sqrt();
            if length > TINY {
                if moved[0] * moved[0] + moved[2] * moved[2] > TINY {
                    let level = c.on_ground && !c.on_rails;
                    let rise = (hdist(moved).atan2(moved[1]) * 180.0 / std::f64::consts::PI) as f32;
                    let pitch = if level { 0.0 } else { 90.0 - rise };
                    let (turn, tilt) = if c.flipped { (180.0, -1.0) } else { (0.0, 1.0) };
                    orient(c, yaw_along(moved) + turn, pitch * tilt);
                } else if !c.on_rails {
                    c.pitch = if c.on_ground { 0.0 } else { c.pitch + 0.2 * crate::mobs::mth::wrap(-c.pitch) };
                }
                // The kind's own limit (furnace) does not count in the weight.
                let weight = length.min(self.cart_base_max_speed(c)) as f32;
                c.improved.steps.push(step_here(c, weight));
            } else if before[0] * before[0] + before[2] * before[2] > 0.0 {
                c.improved.steps.push(step_here(c, 1.0));
            }
            if length > TINY || !ride.started {
                // Twice, like the game: the second pass goes over the whole step again.
                self.improved_block_effects(c);
                self.improved_block_effects(c);
            }
            ride.started = true;
        }
    }

    /// Effects of the blocks crossed since the last pass (from `old_pos` if it did not move since).
    fn improved_block_effects(&mut self, c: &mut Cart) {
        let mut path = Vec::new();
        let (old, pos) = (c.old_pos, c.pos);
        c.improved.moves.finish(old, pos, &mut path);
        self.cart_block_effects_along(c, &path);
    }

    /// Speed on the rail `shape` at `p` for a cart that arrives on it at `v`: slope, rider, stop rail,
    /// natural slowdown and limit, propulsion.
    fn improved_speed(
        &mut self,
        c: &mut Cart,
        mut v: [f64; 3],
        ride: &mut Ride,
        p: [i32; 3],
        shape: Shape,
    ) -> [f64; 3] {
        let hd2 = |v: [f64; 3]| v[0] * v[0] + v[2] * v[2];
        if !ride.sloped && shape.is_slope() {
            let slide = (hdist(v) * 0.02).max(0.007_812_5) * if c.in_water { 0.2 } else { 1.0 };
            let mut down = v;
            match shape {
                Shape::AscendingEast => down[0] -= slide,
                Shape::AscendingWest => down[0] += slide,
                Shape::AscendingNorth => down[2] += slide,
                _ => down[2] -= slide,
            }
            if hd2(down) != hd2(v) {
                (ride.sloped, v) = (true, down);
            }
        }
        if !ride.started
            && let Some(&Passenger::Player(id)) = c.passengers.first()
            && hd2(v) < 0.01
        {
            let intent = normalize(self.on_player_by_id(id, |sv| sv.player_move_intent()).unwrap_or_default());
            let pushed = add(v, normalize(flat(intent)).map(|k| k * 0.001));
            if hd2(pushed) != hd2(v) {
                (ride.braked, v) = (true, pushed);
            }
        }
        let powered = (self.bname(p) == "minecraft:powered_rail")
            .then(|| self.view().get(self.st(p), PropKey::Powered) == Some("true"));
        if !ride.braked && powered == Some(false) {
            let slower = if l2(v).sqrt() < 0.03 { [0.0; 3] } else { v.map(|k| k * 0.5) };
            if hd2(slower) != hd2(v) {
                (ride.braked, v) = (true, slower);
            }
        }
        if !ride.started {
            v = self.cart_natural_slowdown(c, v);
            if l2(v) > 0.0 {
                let speed = l2(v).sqrt().min(self.cart_max_speed(c));
                v = normalize(v).map(|k| k * speed);
            }
        }
        if !ride.boosted && powered == Some(true) {
            let speed = l2(v).sqrt();
            let faster = if speed > 0.01 {
                normalize(v).map(|k| k * (speed + 0.06))
            } else {
                match self.start_direction(p, shape) {
                    Some(d) => d.map(|k| k * (speed + 0.2)),
                    None => v,
                }
            };
            if hd2(faster) != hd2(v) {
                (ride.boosted, v) = (true, faster);
            }
        }
        v
    }

    /// Where a powered rail sends a cart at rest: away from the conductive block at one of its ends.
    fn start_direction(&self, p: [i32; 3], shape: Shape) -> Option<[f64; 3]> {
        let axis = match shape {
            Shape::EastWest => 0,
            Shape::NorthSouth => 2,
            _ => return None,
        };
        [1i32, -1].into_iter().find_map(|away| {
            let (mut wall, mut d) = (p, [0.0; 3]);
            wall[axis] -= away;
            d[axis] = f64::from(away);
            self.conducts(wall).then_some(d)
        })
    }

    /// Moves along the rail `shape` at `p`, at most to its exit; what is left of the distance `left`.
    fn improved_step(&mut self, c: &mut Cart, p: [i32; 3], shape: Shape, left: f64) -> f64 {
        if left < TINY {
            return 0.0;
        }
        let from = c.pos;
        let flat_speed = flat(c.vel);
        let speed = l2(flat_speed).sqrt();
        if speed < TINY {
            c.vel = [0.0; 3];
            return 0.0;
        }
        let (e0, e1) = shape.exits();
        let side = |e: [i32; 3]| [f64::from(e[0]) * 0.5, 0.0, f64::from(e[2]) * 0.5];
        let (mut out, other) = (side(e0), side(e1));
        if dot(flat_speed, out) < dot(flat_speed, other) {
            out = other;
        }
        // Just past the edge: the next rail is found under the cart.
        let mut exit = add(add(floor_centre(p), out), [0.0, ABOVE_RAIL, 0.0]);
        exit = add(exit, normalize(out).map(|k| k * TINY));
        let slope = shape.is_slope();
        if slope && !descends(flat_speed, shape) {
            exit[1] += 1.0;
        }
        let toward = normalize(sub(exit, from));
        if hdist(toward) == 0.0 {
            // Exactly on the exit, where the game divides by zero: the way of this tick ends here.
            return 0.0;
        }
        let v = toward.map(|k| k * (speed / hdist(toward)));
        let reach = left * if slope { f64::from(std::f32::consts::SQRT_2) } else { 1.0 };
        let mut goal = add(from, normalize(v).map(|k| k * reach));
        let mut rest = 0.0;
        if dist2(from, exit) <= dist2(from, goal) {
            rest = hdist(sub(exit, goal));
            goal = exit;
        }
        self.cart_move(c, sub(goal, from));
        if c.removed {
            return 0.0;
        }
        if slope {
            let next = self.rail_shape_at(goal.map(|k| k.floor() as i32));
            let dip = next.is_some_and(|n| n.is_slope() && descends(c.vel, shape) && !descends(c.vel, n));
            if dip && l2(c.vel) < 0.005 {
                c.vel = [0.0; 3];
                return 0.0;
            }
            let short = hdist(sub(exit, c.pos));
            let height = exit[1] + if descends(v, shape) { short } else { -short };
            c.pos[1] = c.pos[1].max(height);
        }
        if dist2(c.pos, from).sqrt() < TINY && dist2(goal, from).sqrt() > TINY {
            c.vel = [0.0; 3];
            return 0.0;
        }
        c.vel = v;
        rest
    }

    /// A movement of the cart, by itself, a shulker or a piston (`by_piston`: its own cap): it takes a
    /// mob aboard, pushes what stopped it, and goes on when it only took a mob.
    pub(super) fn improved_move(&mut self, c: &mut Cart, delta: [f64; 3], by_piston: bool) {
        let goal = add(c.pos, delta);
        self.improved_move_once(c, delta, by_piston);
        if !c.removed && self.improved_contacts(c) {
            self.improved_move_once(c, sub(goal, c.pos), by_piston);
        }
        if by_piston {
            c.on_rails = false;
        }
    }

    fn improved_move_once(&mut self, c: &mut Cart, delta: [f64; 3], by_piston: bool) {
        if by_piston {
            self.cart_move_by_piston(c, delta);
        } else {
            self.cart_move_without_effects(c, delta);
        }
    }

    /// Piston push: the blocks crossed act once, in a straight line, and not again in its next tick.
    pub(super) fn improved_piston_move(&mut self, c: &mut Cart, delta: [f64; 3]) {
        let from = c.pos;
        self.improved_move(c, delta, true);
        self.cart_block_effects_along(c, &[Move::straight(from, c.pos)]);
        c.improved.moves.forget_last();
    }

    /// The mobs, players and vehicles around after a movement; true if one got in while nothing was
    /// pushed after a collision.
    fn improved_contacts(&mut self, c: &mut Cart) -> bool {
        let around = c.bbox();
        let grown = |x: f64, y: f64| Aabb {
            min: [around.min[0] - x, around.min[1] - y, around.min[2] - x],
            max: [around.max[0] + x, around.max[1] + y, around.max[2] + x],
        };
        let boarded = self.improved_board(c, &grown(0.2, 0.0));
        if !c.horizontal_collision && !c.vertical_collision {
            return false;
        }
        let hit = grown(1.0e-7, 1.0e-7);
        // The one that just got in counts where it stood.
        let pushed = self.improved_push(c, &hit) || boarded.is_some_and(|stood| stood.intersects(&hit));
        boarded.is_some() && !pushed
    }

    /// The first mob, mannequin or boat touched that can gets in an empty simple minecart; its box
    /// before.
    fn improved_board(&mut self, c: &mut Cart, hit: &Aabb) -> Option<Aabb> {
        if c.kind != CKind::Rideable || c.is_vehicle() {
            return None;
        }
        let touched = self.cart_touched_mobs(c, hit);
        let mut boarded = None;
        for &id in &touched {
            let Some(i) = self.mob_index(id) else { continue };
            let Some(mut m) = self.mobs.list.take(i) else { continue };
            let stood = m.bbox();
            let rides = m.kind != crate::mobs::species::Kind::IronGolem
                && m.mount.vehicle.is_none()
                && self.cart_mob_start_riding(c, &mut m);
            self.mobs.list.put(i, m);
            if rides {
                boarded = Some(stood);
                break;
            }
        }
        self.carts.touched = touched;
        if boarded.is_some() {
            return boarded;
        }
        let mut others: Vec<(i32, Aabb)> = self.mannequins_met(c, hit).into_iter().map(|m| (m.id, m.bbox)).collect();
        let boats = self.carts.list.iter().flatten().filter(|o| o.kind.is_boat() && !o.removed);
        let met = boats.filter(|o| o.bbox().intersects(hit) && self.teams_allow_push(Some(c.uuid), Some(o.uuid)));
        others.extend(met.map(|o| (o.id, o.bbox())));
        let gets_on = |(id, _): &(i32, Aabb)| !self.rides.carried(*id) && self.other_boards_cart(c, *id);
        others.into_iter().find(gets_on).map(|(_, stood)| stood)
    }

    /// Pushes what the cart touches: a simple minecart the golems, the players, the seated mobs and,
    /// once occupied, everything; the other kinds the minecarts only. True if there was something.
    fn improved_push(&mut self, c: &mut Cart, hit: &Aabb) -> bool {
        let mut pushed = false;
        let simple = c.kind == CKind::Rideable;
        let occupied = c.is_vehicle();
        if simple {
            let touched = self.cart_touched_mobs(c, hit);
            for &id in &touched {
                let Some(i) = self.mob_index(id) else { continue };
                let Some(mut m) = self.mobs.list.take(i) else { continue };
                if occupied || m.kind == crate::mobs::species::Kind::IronGolem || m.mount.vehicle.is_some() {
                    self.cart_push_mob(c, &mut m);
                    pushed = true;
                }
                self.mobs.list.put(i, m);
            }
            self.carts.touched = touched;
            pushed |= self.cart_pushed_back_by_players(c, hit);
            for m in self.mannequins_met(c, hit) {
                if occupied || self.rides.carried(m.id) {
                    self.vehicle_pushes_mannequin(c, &m);
                    pushed = true;
                }
            }
        }
        self.cart_meets_vehicles(c, hit, simple, false) || pushed
    }

    /// Its movement for the clients holding it: the steps since the last send or, if there were none
    /// and something changed (`turned`: its packed angles, `yaw` and `pitch`), where it stands.
    pub(super) fn improved_send_steps(&self, c: &mut Cart, yaw: i8, pitch: i8, turned: bool) {
        let values = c.take_dirty();
        if !values.is_empty() {
            let _ = self.send(Event::Entity(EntityEvent::Data { id: c.id, values }));
        }
        let mut steps = std::mem::take(&mut c.improved.steps);
        if steps.is_empty() {
            let moved = dist2(c.pos, c.track.base) >= f64::from(7.629_394_5e-6f32) || c.track.tick % 60 == 0;
            // Against the velocity it was first shown with: like the game, these sends do not update it.
            if moved || turned || dist2(c.vel, c.track.last_vel) > 1.0e-7 {
                steps.push(step_here(c, 1.0));
            }
        }
        if !steps.is_empty() {
            for s in &mut steps {
                // Angles as they travel: a byte each.
                (s.yaw, s.pitch) = (unpack(pack_degrees(s.yaw)), unpack(pack_degrees(s.pitch)));
            }
            let _ = self.send(Event::Misc(Misc::MinecartSteps { id: c.id, steps }));
        }
        (c.track.last_yaw, c.track.last_pitch) = (yaw, pitch);
        c.track.base = c.pos;
    }
}
